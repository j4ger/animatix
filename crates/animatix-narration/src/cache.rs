//! Content-addressed take cache and atomic chapter publishing.
//!
//! Takes are keyed by `(text, provider_id, voice, rate, revision)` and verified
//! against SHA-256 digests of both the PCM audio and the word timing metadata
//! before reuse.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{NarrationError, Result};
use crate::pcm::{pcm_digest, read_wav_pcm, sha256_hex, write_wav_pcm};
use crate::timeline::{TimedWord, validate_words};

/// On-disk cache format version.
pub const CACHE_VERSION: u32 = 1;

/// Canonical JSON serialization with sorted keys and trailing newline (deterministic for hashing).
pub fn canonical_json_bytes<T: Serialize>(value: &T) -> Result<Vec<u8>> {
    let val = serde_json::to_value(value)?;
    let sorted = sort_json_value(val);
    let mut s = serde_json::to_string_pretty(&sorted)?;
    s.push('\n');
    Ok(s.into_bytes())
}

fn sort_json_value(value: serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(map) => {
            let mut entries: Vec<(String, serde_json::Value)> =
                map.into_iter().map(|(k, v)| (k, sort_json_value(v))).collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            let mut sorted = serde_json::Map::with_capacity(entries.len());
            for (k, v) in entries {
                sorted.insert(k, v);
            }
            serde_json::Value::Object(sorted)
        },
        serde_json::Value::Array(arr) => {
            serde_json::Value::Array(arr.into_iter().map(sort_json_value).collect())
        },
        other => other,
    }
}

/// Content-addressed key inputs for a synthesized take.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TakeCacheKey<'a> {
    pub text: &'a str,
    pub provider_id: &'a str,
    pub voice: &'a str,
    pub rate: &'a str,
    pub revision: &'a str,
}

impl<'a> TakeCacheKey<'a> {
    /// Compute the SHA-256 hex input identifier for this cache key.
    pub fn input_id(&self) -> Result<String> {
        let bytes = canonical_json_bytes(self)?;
        Ok(sha256_hex(&bytes))
    }
}

/// A verified in-memory take with its content-addressed input ID, 24 kHz mono PCM, and words.
#[derive(Debug, Clone, PartialEq)]
pub struct VerifiedTake {
    pub input_id: String,
    pub pcm: Vec<i16>,
    pub words: Vec<TimedWord>,
}

/// Serialized take receipt stored in `receipt.json`, checkpoints, and candidate `take.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TakeRecord {
    pub input: String,
    pub pcm: String,
    pub words: Vec<TimedWord>,
    pub take: String,
}

#[derive(Serialize)]
struct TakeRecordPayload<'a> {
    input: &'a str,
    pcm: &'a str,
    words: &'a [TimedWord],
}

impl VerifiedTake {
    /// Build a self-verifying `TakeRecord` containing SHA-256 digests of PCM and metadata.
    pub fn record(&self) -> Result<TakeRecord> {
        let pcm_hash = pcm_digest(&self.pcm);
        let payload = TakeRecordPayload {
            input: &self.input_id,
            pcm: &pcm_hash,
            words: &self.words,
        };
        let take_hash = sha256_hex(&canonical_json_bytes(&payload)?);
        Ok(TakeRecord {
            input: self.input_id.clone(),
            pcm: pcm_hash,
            words: self.words.clone(),
            take: take_hash,
        })
    }
}

/// Chapter build receipt stored in `<cache_root>/receipt.json`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ChapterReceipt {
    pub version: u32,
    pub order: Vec<String>,
    pub markers: BTreeMap<String, f64>,
    pub takes: BTreeMap<String, TakeRecord>,
}

/// Content-addressed take cache stored under Animatix's cache directory.
#[derive(Debug, Clone)]
pub struct TakeCache {
    root: PathBuf,
}

impl TakeCache {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn for_prefix(prefix: &Path) -> Result<Self> {
        let name = prefix
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.is_empty())
            .ok_or_else(|| {
                NarrationError::InvalidInput("chapter output prefix must include a filename".into())
            })?;
        let abs = std::path::absolute(prefix).unwrap_or_else(|_| prefix.to_path_buf());
        let hash = sha256_hex(abs.as_os_str().as_encoded_bytes());
        let hash16 = &hash[..16];
        let root = animatix_core::paths::cache_dir()
            .join("narration-takes")
            .join(format!("{name}-{hash16}"));
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn ensure_dir(&self) -> Result<()> {
        fs::create_dir_all(&self.root)?;
        Ok(())
    }

    /// Acquire a non-blocking advisory lock on `<root>/write.lock`.
    pub fn lock(&self) -> Result<CacheLock> {
        self.ensure_dir()?;
        let lock_path = self.root.join("write.lock");
        let file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock_path)?;
        file.try_lock().map_err(|err| {
            NarrationError::InvalidInput(format!(
                "could not lock {} for a chapter write: {err}",
                lock_path.display()
            ))
        })?;
        Ok(CacheLock { _file: file })
    }

    pub fn pcm_path(&self, pcm_hash: &str) -> PathBuf {
        self.root.join(format!("{pcm_hash}.wav"))
    }

    pub fn receipt_path(&self) -> PathBuf {
        self.root.join("receipt.json")
    }

    fn checkpoint_path(&self, sentence_id: &str, input_id: &str) -> Result<PathBuf> {
        let key = sha256_hex(&canonical_json_bytes(&(CACHE_VERSION, sentence_id, input_id))?);
        Ok(self.root.join(format!("request-{key}.json")))
    }

    /// Verify and load a cached take from a `TakeRecord` and WAV path.
    pub fn verify_take_from_path(
        record: &TakeRecord,
        wav_path: &Path,
        expected_input_id: &str,
    ) -> Option<VerifiedTake> {
        if record.input != expected_input_id || !is_sha256_hex(&record.pcm) {
            return None;
        }
        let pcm = read_wav_pcm(wav_path).ok()?;
        let words = validate_words(&record.words, pcm.len()).ok()?;
        let candidate = VerifiedTake {
            input_id: expected_input_id.to_owned(),
            pcm,
            words,
        };
        let verified = candidate.record().ok()?;
        if &verified == record {
            Some(candidate)
        } else {
            None
        }
    }

    /// Load a verified take from this cache by `TakeRecord`.
    pub fn load_take(&self, record: &TakeRecord, expected_input_id: &str) -> Option<VerifiedTake> {
        Self::verify_take_from_path(record, &self.pcm_path(&record.pcm), expected_input_id)
    }

    /// Load a verified checkpoint take for `(sentence_id, input_id)` if present.
    pub fn load_checkpoint(&self, sentence_id: &str, input_id: &str) -> Option<VerifiedTake> {
        let path = self.checkpoint_path(sentence_id, input_id).ok()?;
        let data = fs::read(path).ok()?;
        let record: TakeRecord = serde_json::from_slice(&data).ok()?;
        self.load_take(&record, input_id)
    }

    /// Atomically store a take WAV (and optional checkpoint record) in the cache.
    pub fn store_take(
        &self,
        scratch: &Path,
        sentence_id: &str,
        take: &VerifiedTake,
        checkpoint: bool,
    ) -> Result<TakeRecord> {
        let record = take.record()?;
        let staged_wav = scratch.join(format!("take-{}.wav", uuid::Uuid::new_v4().simple()));
        write_wav_pcm(&staged_wav, &take.pcm)?;
        atomic_replace(&staged_wav, &self.pcm_path(&record.pcm))?;
        if checkpoint {
            let staged_req = scratch.join(format!("req-{}.json", uuid::Uuid::new_v4().simple()));
            fs::write(&staged_req, canonical_json_bytes(&record)?)?;
            atomic_replace(&staged_req, &self.checkpoint_path(sentence_id, &take.input_id)?)?;
        }
        Ok(record)
    }

    /// Read the previous chapter receipt, returning an empty default if missing or invalid.
    pub fn read_receipt(&self) -> ChapterReceipt {
        let Ok(bytes) = fs::read(self.receipt_path()) else {
            return ChapterReceipt::default();
        };
        let Ok(receipt) = serde_json::from_slice::<ChapterReceipt>(&bytes) else {
            return ChapterReceipt::default();
        };
        if receipt.version != CACHE_VERSION {
            return ChapterReceipt::default();
        }
        if receipt.markers.values().any(|v| !v.is_finite() || *v < 0.0) {
            return ChapterReceipt::default();
        }
        receipt
    }
}

/// RAII file lock guard for chapter writes.
pub struct CacheLock {
    _file: File,
}

fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Atomically replace `target` with `staged` (falling back to copy+remove across mount points).
pub fn atomic_replace(staged: &Path, target: &Path) -> Result<()> {
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    match fs::rename(staged, target) {
        Ok(()) => Ok(()),
        Err(_) => {
            let sibling_tmp = parent.join(format!(".atomic-tmp-{}", uuid::Uuid::new_v4().simple()));
            if let Err(err) = fs::copy(staged, &sibling_tmp) {
                let _ = fs::remove_file(&sibling_tmp);
                return Err(err.into());
            }
            if let Err(err) = fs::rename(&sibling_tmp, target) {
                let _ = fs::remove_file(&sibling_tmp);
                return Err(err.into());
            }
            let _ = fs::remove_file(staged);
            Ok(())
        },
    }
}

/// Publish a batch of `(staged, target)` files with rollback on error.
pub fn publish_batch(scratch: &Path, outputs: &[(&Path, &Path)]) -> Result<()> {
    let mut backups: Vec<Option<PathBuf>> = Vec::with_capacity(outputs.len());
    for (idx, (_, target)) in outputs.iter().enumerate() {
        if target.exists() {
            let backup = scratch.join(format!("backup-{idx}"));
            fs::copy(target, &backup)?;
            backups.push(Some(backup));
        } else {
            backups.push(None);
        }
    }

    for (published, (staged, target)) in outputs.iter().enumerate() {
        if let Err(err) = atomic_replace(staged, target) {
            for ((_, prev_target), backup) in outputs[..=published].iter().zip(backups.iter()) {
                if let Some(backup_path) = backup {
                    let _ = atomic_replace(backup_path, prev_target);
                } else {
                    let _ = fs::remove_file(prev_target);
                }
            }
            return Err(err);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_replace_handles_bare_filename_target() {
        let dir = tempfile::tempdir().unwrap();
        let staged = dir.path().join("staged.txt");
        let target_name = Path::new("atomic_replace_bare_target.tmp");
        let target_abs = dir.path().join(target_name);
        fs::write(&staged, b"ok").unwrap();

        let prev = std::env::current_dir().unwrap();
        std::env::set_current_dir(dir.path()).unwrap();
        let res = atomic_replace(&staged, target_name);
        std::env::set_current_dir(prev).unwrap();

        res.expect("bare filename target should not fail on empty parent dir");
        assert_eq!(fs::read(&target_abs).unwrap(), b"ok");
    }
}
