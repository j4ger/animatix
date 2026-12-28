//! Managed FFmpeg sidecar downloader with pinned SHA-256 verification and
//! pure-Rust ZIP extraction.
//!
//! Shared by both `animatix-cli` (`animatix doctor --install` / interactive render
//! prompt) and GUI export flows so there is a single source of truth for
//! managed sidecar binaries, download sources, integrity checks, and atomic
//! installation.

use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use flate2::read::DeflateDecoder;
use sha2::{Digest, Sha256};

/// Pinned FFmpeg distribution specification for a single `(os, arch)` target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FfmpegDownloadSpec {
    pub version: &'static str,
    pub provider: &'static str,
    pub license: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
    pub size_bytes: u64,
    pub binary_name: &'static str,
}

/// Current stage of a managed FFmpeg installation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadPhase {
    Downloading,
    Verifying,
    Extracting,
    Installing,
}

/// Progress snapshot emitted to CLI or GUI callers during installation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DownloadProgress {
    pub phase: DownloadPhase,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
}

/// Structured failure modes for managed FFmpeg installation.
#[derive(Debug)]
pub enum DownloadError {
    UnsupportedPlatform {
        os: &'static str,
        arch: &'static str,
    },
    Cancelled,
    MissingDownloader(String),
    Network(String),
    ChecksumMismatch {
        expected: String,
        actual: String,
    },
    Extract(String),
    Io(io::Error),
}

impl fmt::Display for DownloadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedPlatform { os, arch } => write!(
                f,
                "no managed FFmpeg build is configured for {os}/{arch}; install ffmpeg with your system package manager or set ANIMATIX_FFMPEG"
            ),
            Self::Cancelled => f.write_str("FFmpeg download cancelled"),
            Self::MissingDownloader(msg) => write!(f, "cannot download FFmpeg: {msg}"),
            Self::Network(msg) => write!(f, "FFmpeg download failed: {msg}"),
            Self::ChecksumMismatch { expected, actual } => write!(
                f,
                "FFmpeg archive SHA-256 mismatch (expected {expected}, got {actual}); aborting installation"
            ),
            Self::Extract(msg) => write!(f, "failed to extract FFmpeg binary: {msg}"),
            Self::Io(err) => write!(f, "I/O error while installing FFmpeg: {err}"),
        }
    }
}

impl std::error::Error for DownloadError {}

impl From<io::Error> for DownloadError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

/// Pinned FFmpeg 9.1 static builds with verified SHA-256 digests.
///
/// - Linux & macOS use signed/static single-binary `.zip` archives from
///   `ffmpeg.martin-riedl.de` (~28-34 MB, GPL-3.0 with `libx264`).
/// - Windows uses the permanent versioned `GyanD/codexffmpeg` GitHub Release
///   essentials `.zip` (~114 MB, GPL-3.0 with `libx264` and `ffprobe.exe`).
pub const PINNED_SPECS: &[(&str, &str, FfmpegDownloadSpec)] = &[
    (
        "linux",
        "x86_64",
        FfmpegDownloadSpec {
            version: "9.1",
            provider: "ffmpeg.martin-riedl.de",
            license: "GPL-3.0",
            url: "https://ffmpeg.martin-riedl.de/download/linux/amd64/1795205506_9.1/ffmpeg.zip",
            sha256: "707d4fa675932cc310e39e1506ac9224049786119689e345fed1c453a8a0896e",
            size_bytes: 33_573_944,
            binary_name: "ffmpeg",
        },
    ),
    (
        "linux",
        "aarch64",
        FfmpegDownloadSpec {
            version: "9.1",
            provider: "ffmpeg.martin-riedl.de",
            license: "GPL-3.0",
            url: "https://ffmpeg.martin-riedl.de/download/linux/arm64/1795204341_9.1/ffmpeg.zip",
            sha256: "e42242dd20b01cf9fe6cff1902b6e5e72be07c2b551d95abc8f332cdb0ff7d86",
            size_bytes: 29_002_466,
            binary_name: "ffmpeg",
        },
    ),
    (
        "macos",
        "aarch64",
        FfmpegDownloadSpec {
            version: "9.1",
            provider: "ffmpeg.martin-riedl.de",
            license: "GPL-3.0",
            url: "https://ffmpeg.martin-riedl.de/download/macos/arm64/1795207104_9.1/ffmpeg.zip",
            sha256: "1f66e9a690a7f1c9e60b012379f8869c11818d1797f45b21dbb2f2564ba61ae1",
            size_bytes: 28_623_086,
            binary_name: "ffmpeg",
        },
    ),
    (
        "macos",
        "x86_64",
        FfmpegDownloadSpec {
            version: "9.1",
            provider: "ffmpeg.martin-riedl.de",
            license: "GPL-3.0",
            url: "https://ffmpeg.martin-riedl.de/download/macos/amd64/1795212433_9.1/ffmpeg.zip",
            sha256: "35b3d82cccc2c1d644d49d15f5e57eb913a08ef68f798042c90eecec62c51f1e",
            size_bytes: 34_064_287,
            binary_name: "ffmpeg",
        },
    ),
    (
        "windows",
        "x86_64",
        FfmpegDownloadSpec {
            version: "9.1",
            provider: "GyanD/codexffmpeg (GitHub Releases)",
            license: "GPL-3.0",
            url: "https://github.com/GyanD/codexffmpeg/releases/download/9.1/ffmpeg-9.1-essentials_build.zip",
            sha256: "b9bbbb3acece000cbeec994f856649354e52c773807841e78908374b24d658fd",
            size_bytes: 119_467_219,
            binary_name: "ffmpeg.exe",
        },
    ),
];

/// Look up the pinned download spec for an explicit `(os, arch)` pair.
pub fn pinned_spec_for(os: &str, arch: &str) -> Option<FfmpegDownloadSpec> {
    PINNED_SPECS
        .iter()
        .find(|(spec_os, spec_arch, _)| *spec_os == os && *spec_arch == arch)
        .map(|(_, _, spec)| spec.clone())
}

/// Return the pinned download spec for the current compile target.
pub fn current_platform_spec() -> Result<FfmpegDownloadSpec, DownloadError> {
    pinned_spec_for(std::env::consts::OS, std::env::consts::ARCH).ok_or(
        DownloadError::UnsupportedPlatform {
            os: std::env::consts::OS,
            arch: std::env::consts::ARCH,
        },
    )
}

fn sibling_ffprobe_name(ffmpeg_binary_name: &str) -> &'static str {
    if ffmpeg_binary_name.ends_with(".exe") {
        "ffprobe.exe"
    } else {
        "ffprobe"
    }
}

/// Download, verify, extract, and atomically install FFmpeg (plus an optional
/// sibling `ffprobe` when bundled in the same ZIP archive, such as on Windows)
/// to `dest_path`.
pub fn install_managed_ffmpeg<F>(
    spec: &FfmpegDownloadSpec,
    dest_path: &Path,
    cancel: Option<&AtomicBool>,
    mut on_progress: F,
) -> Result<PathBuf, DownloadError>
where
    F: FnMut(DownloadProgress),
{
    if is_cancelled(cancel) {
        return Err(DownloadError::Cancelled);
    }

    let parent = dest_path.parent().ok_or_else(|| {
        DownloadError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "managed FFmpeg path has no parent directory",
        ))
    })?;
    fs::create_dir_all(parent)?;

    let nonce = unique_nonce();
    let archive_path = parent.join(format!(".ffmpeg-{nonce}.zip.part"));
    let staged_path = parent.join(format!(".ffmpeg-{nonce}.bin.part"));
    let staged_probe_path = parent.join(format!(".ffprobe-{nonce}.bin.part"));
    let _archive_guard = TempFileGuard(archive_path.clone());
    let _staged_guard = TempFileGuard(staged_path.clone());
    let _staged_probe_guard = TempFileGuard(staged_probe_path.clone());

    let total = (spec.size_bytes > 0).then_some(spec.size_bytes);
    on_progress(DownloadProgress {
        phase: DownloadPhase::Downloading,
        downloaded_bytes: 0,
        total_bytes: total,
    });

    download_via_curl(spec.url, &archive_path, total, cancel, &mut on_progress)?;

    if is_cancelled(cancel) {
        return Err(DownloadError::Cancelled);
    }

    on_progress(DownloadProgress {
        phase: DownloadPhase::Verifying,
        downloaded_bytes: fs::metadata(&archive_path).map(|m| m.len()).unwrap_or(0),
        total_bytes: total,
    });
    verify_sha256(&archive_path, spec.sha256)?;

    if is_cancelled(cancel) {
        return Err(DownloadError::Cancelled);
    }

    on_progress(DownloadProgress {
        phase: DownloadPhase::Extracting,
        downloaded_bytes: fs::metadata(&archive_path).map(|m| m.len()).unwrap_or(0),
        total_bytes: total,
    });
    extract_binary_from_zip(&archive_path, spec.binary_name, &staged_path)?;

    let probe_name = sibling_ffprobe_name(spec.binary_name);
    let extracted_probe =
        extract_binary_from_zip(&archive_path, probe_name, &staged_probe_path).is_ok();

    if is_cancelled(cancel) {
        return Err(DownloadError::Cancelled);
    }

    on_progress(DownloadProgress {
        phase: DownloadPhase::Installing,
        downloaded_bytes: fs::metadata(&staged_path).map(|m| m.len()).unwrap_or(0),
        total_bytes: total,
    });

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&staged_path, fs::Permissions::from_mode(0o755))?;
        if extracted_probe {
            let _ = fs::set_permissions(&staged_probe_path, fs::Permissions::from_mode(0o755));
        }
    }

    atomic_replace(&staged_path, dest_path)?;
    if extracted_probe {
        let probe_dest = parent.join(probe_name);
        if let Err(err) = atomic_replace(&staged_probe_path, &probe_dest) {
            tracing::debug!("optional sibling {probe_name} install skipped: {err}");
        }
    }
    Ok(dest_path.to_path_buf())
}

/// Remove a previously installed managed FFmpeg binary (and any sibling
/// `ffprobe` extracted beside it). Returns `Ok(true)` if at least one file was
/// removed, or `Ok(false)` if already absent.
pub fn remove_managed_ffmpeg(dest_path: &Path) -> Result<bool, io::Error> {
    let removed_ffmpeg = match fs::remove_file(dest_path) {
        Ok(()) => true,
        Err(err) if err.kind() == io::ErrorKind::NotFound => false,
        Err(err) => return Err(err),
    };
    let mut removed_probe = false;
    if let Some(parent) = dest_path.parent() {
        let ffmpeg_name = dest_path.file_name().and_then(|n| n.to_str()).unwrap_or("ffmpeg");
        let probe_path = parent.join(sibling_ffprobe_name(ffmpeg_name));
        match fs::remove_file(probe_path) {
            Ok(()) => removed_probe = true,
            Err(err) if err.kind() == io::ErrorKind::NotFound => {},
            Err(err) => return Err(err),
        }
    }
    Ok(removed_ffmpeg || removed_probe)
}

/// Compute lowercase hex SHA-256 digest of a file on disk.
pub fn sha256_file(path: &Path) -> Result<String, io::Error> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buf)?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    Ok(hex)
}

fn verify_sha256(path: &Path, expected: &str) -> Result<(), DownloadError> {
    let actual = sha256_file(path)?;
    if !actual.eq_ignore_ascii_case(expected) {
        return Err(DownloadError::ChecksumMismatch {
            expected: expected.to_ascii_lowercase(),
            actual,
        });
    }
    Ok(())
}

fn download_via_curl<F>(
    url: &str,
    dest: &Path,
    total_bytes: Option<u64>,
    cancel: Option<&AtomicBool>,
    on_progress: &mut F,
) -> Result<(), DownloadError>
where
    F: FnMut(DownloadProgress),
{
    let curl_bin = if cfg!(windows) { "curl.exe" } else { "curl" };
    let mut child = Command::new(curl_bin)
        .args([
            "-fLsS",
            "--retry",
            "2",
            "--connect-timeout",
            "15",
            "--output",
        ])
        .arg(dest)
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| {
            if err.kind() == io::ErrorKind::NotFound {
                DownloadError::MissingDownloader(format!("`{curl_bin}` is not available on PATH"))
            } else {
                DownloadError::Network(format!("failed to spawn `{curl_bin}`: {err}"))
            }
        })?;

    let mut last_reported = 0u64;
    loop {
        if is_cancelled(cancel) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(DownloadError::Cancelled);
        }

        if let Some(status) = child.try_wait()? {
            let mut stderr_buf = String::new();
            if let Some(mut stderr) = child.stderr.take() {
                let _ = stderr.read_to_string(&mut stderr_buf);
            }
            if !status.success() {
                let detail = stderr_buf.trim();
                let message = if detail.is_empty() {
                    format!("`{curl_bin}` exited with {status}")
                } else {
                    detail.to_owned()
                };
                return Err(DownloadError::Network(message));
            }
            let final_size = fs::metadata(dest).map(|m| m.len()).unwrap_or(last_reported);
            on_progress(DownloadProgress {
                phase: DownloadPhase::Downloading,
                downloaded_bytes: final_size,
                total_bytes: total_bytes.or(Some(final_size)),
            });
            return Ok(());
        }

        if let Ok(meta) = fs::metadata(dest) {
            let len = meta.len();
            if len != last_reported {
                last_reported = len;
                on_progress(DownloadProgress {
                    phase: DownloadPhase::Downloading,
                    downloaded_bytes: len,
                    total_bytes,
                });
            }
        }
        thread::sleep(Duration::from_millis(80));
    }
}

/// Minimal pure-Rust ZIP extractor that locates `binary_name` (either at the
/// archive root or nested under `*/bin/<binary_name>`) via the Central
/// Directory and extracts Stored (0) or Deflate (8) entries.
fn extract_binary_from_zip(
    zip_path: &Path,
    binary_name: &str,
    dest_path: &Path,
) -> Result<(), DownloadError> {
    let mut file = File::open(zip_path)?;
    let file_len = file.metadata()?.len();
    if file_len < 22 {
        return Err(DownloadError::Extract("archive is too small to be a valid ZIP".into()));
    }

    // Search the trailing window (max 65535-byte comment + 22-byte EOCD) for
    // the End of Central Directory signature `PK\x05\x06`.
    let tail_len = file_len.min(65_557) as usize;
    let tail_start = file_len - tail_len as u64;
    file.seek(SeekFrom::Start(tail_start))?;
    let mut tail = vec![0u8; tail_len];
    file.read_exact(&mut tail)?;

    let eocd_pos = tail
        .windows(4)
        .rposition(|w| w == b"PK\x05\x06")
        .ok_or_else(|| DownloadError::Extract("ZIP end-of-central-directory not found".into()))?;
    if eocd_pos + 22 > tail.len() {
        return Err(DownloadError::Extract("truncated ZIP EOCD record".into()));
    }

    let cd_size = read_u32_le(&tail, eocd_pos + 12) as u64;
    let cd_offset = read_u32_le(&tail, eocd_pos + 16) as u64;
    if cd_offset + cd_size > file_len {
        return Err(DownloadError::Extract("ZIP central directory out of bounds".into()));
    }

    file.seek(SeekFrom::Start(cd_offset))?;
    let mut cd = vec![0u8; cd_size as usize];
    file.read_exact(&mut cd)?;

    let mut pos = 0usize;
    let mut matched: Option<(u16, u64, u64)> = None;
    while pos + 46 <= cd.len() {
        if &cd[pos..pos + 4] != b"PK\x01\x02" {
            return Err(DownloadError::Extract("invalid ZIP central directory entry".into()));
        }
        let method = read_u16_le(&cd, pos + 10);
        let compressed_size = read_u32_le(&cd, pos + 20) as u64;
        let name_len = read_u16_le(&cd, pos + 28) as usize;
        let extra_len = read_u16_le(&cd, pos + 30) as usize;
        let comment_len = read_u16_le(&cd, pos + 32) as usize;
        let local_header_offset = read_u32_le(&cd, pos + 42) as u64;

        let name_start = pos + 46;
        let name_end = name_start + name_len;
        if name_end > cd.len() {
            return Err(DownloadError::Extract("truncated ZIP entry name".into()));
        }
        let name = String::from_utf8_lossy(&cd[name_start..name_end]);
        if zip_entry_matches_binary(&name, binary_name) {
            matched = Some((method, compressed_size, local_header_offset));
            break;
        }
        pos = name_end + extra_len + comment_len;
    }

    let (method, compressed_size, local_offset) = matched.ok_or_else(|| {
        DownloadError::Extract(format!("`{binary_name}` was not found inside the ZIP archive"))
    })?;

    // Parse Local File Header to locate the payload offset.
    file.seek(SeekFrom::Start(local_offset))?;
    let mut lfh = [0u8; 30];
    file.read_exact(&mut lfh)?;
    if &lfh[0..4] != b"PK\x03\x04" {
        return Err(DownloadError::Extract("invalid ZIP local file header".into()));
    }
    let lfh_name_len = read_u16_le(&lfh, 26) as u64;
    let lfh_extra_len = read_u16_le(&lfh, 28) as u64;
    let data_offset = local_offset + 30 + lfh_name_len + lfh_extra_len;
    file.seek(SeekFrom::Start(data_offset))?;

    let limited = file.take(compressed_size);
    let mut out = File::create(dest_path)?;
    match method {
        0 => {
            let mut reader = limited;
            io::copy(&mut reader, &mut out)?;
        },
        8 => {
            let mut decoder = DeflateDecoder::new(limited);
            io::copy(&mut decoder, &mut out)?;
        },
        other => {
            return Err(DownloadError::Extract(format!(
                "unsupported ZIP compression method {other} for `{binary_name}`"
            )));
        },
    }
    out.flush()?;
    Ok(())
}

fn zip_entry_matches_binary(entry_name: &str, binary_name: &str) -> bool {
    let normalized = entry_name.replace('\\', "/");
    if normalized.ends_with('/') {
        return false;
    }
    normalized == binary_name || normalized.ends_with(&format!("/{binary_name}"))
}

fn atomic_replace(staged: &Path, dest: &Path) -> Result<(), io::Error> {
    match fs::rename(staged, dest) {
        Ok(()) => Ok(()),
        Err(err) => {
            if cfg!(windows) && dest.exists() {
                fs::remove_file(dest)?;
                fs::rename(staged, dest)
            } else {
                Err(err)
            }
        },
    }
}

fn is_cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|flag| flag.load(Ordering::Relaxed))
}

fn unique_nonce() -> String {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    format!("{}-{nanos}", std::process::id())
}

fn read_u16_le(buf: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([buf[offset], buf[offset + 1]])
}

fn read_u32_le(buf: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        buf[offset],
        buf[offset + 1],
        buf[offset + 2],
        buf[offset + 3],
    ])
}

struct TempFileGuard(PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::Arc;

    use flate2::Compression;
    use flate2::write::DeflateEncoder;

    use super::*;
    use crate::encode::ffmpeg_sidecar::{FfmpegSource, ResolveContext, resolve_ffmpeg_with};

    /// Build a minimal valid multi-file ZIP archive (Deflate method 8) in memory.
    fn build_multi_test_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut cd_records = Vec::new();

        for &(entry_name, payload) in entries {
            let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
            encoder.write_all(payload).unwrap();
            let compressed = encoder.finish().unwrap();

            let name_bytes = entry_name.as_bytes();
            let lfh_offset = out.len() as u32;
            out.extend_from_slice(b"PK\x03\x04");
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&8u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
            out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name_bytes);
            out.extend_from_slice(&compressed);

            cd_records.push((
                name_bytes,
                compressed.len() as u32,
                payload.len() as u32,
                lfh_offset,
            ));
        }

        let cd_offset = out.len() as u32;
        for (name_bytes, comp_len, raw_len, lfh_offset) in &cd_records {
            out.extend_from_slice(b"PK\x01\x02");
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&8u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&comp_len.to_le_bytes());
            out.extend_from_slice(&raw_len.to_le_bytes());
            out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&lfh_offset.to_le_bytes());
            out.extend_from_slice(name_bytes);
        }
        let cd_size = (out.len() as u32) - cd_offset;
        let count = cd_records.len() as u16;

        out.extend_from_slice(b"PK\x05\x06");
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    fn build_test_zip(entry_name: &str, payload: &[u8]) -> Vec<u8> {
        build_multi_test_zip(&[(entry_name, payload)])
    }

    fn spawn_one_shot_http_server(body: Vec<u8>) -> (String, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut req_buf = [0u8; 1024];
                let _ = stream.read(&mut req_buf);
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(&body);
                let _ = stream.flush();
            }
        });
        (format!("http://{addr}/ffmpeg.zip"), handle)
    }

    #[test]
    fn pinned_specs_are_well_formed() {
        assert_eq!(PINNED_SPECS.len(), 5);
        for (os, arch, spec) in PINNED_SPECS {
            assert!(spec.url.starts_with("https://"), "{os}/{arch} URL must be HTTPS");
            assert_eq!(spec.sha256.len(), 64, "{os}/{arch} SHA-256 must be 64 hex chars");
            assert!(
                spec.sha256.chars().all(|c| c.is_ascii_hexdigit()),
                "{os}/{arch} SHA-256 must be hex"
            );
            assert!(spec.size_bytes > 10_000_000);
        }
    }

    #[test]
    fn install_managed_ffmpeg_downloads_verifies_extracts_and_resolves() {
        let payload = b"#!/bin/sh\necho ffmpeg version 9.1-test\n";
        let zip_bytes = build_test_zip("ffmpeg-9.1/bin/ffmpeg", payload);

        let mut hasher = Sha256::new();
        hasher.update(&zip_bytes);
        let expected_sha = format!("{:x}", hasher.finalize());

        let (url, server) = spawn_one_shot_http_server(zip_bytes.clone());
        let leaked_url: &'static str = Box::leak(url.into_boxed_str());
        let leaked_sha: &'static str = Box::leak(expected_sha.into_boxed_str());

        let spec = FfmpegDownloadSpec {
            version: "9.1-test",
            provider: "localhost",
            license: "GPL-3.0",
            url: leaked_url,
            sha256: leaked_sha,
            size_bytes: zip_bytes.len() as u64,
            binary_name: "ffmpeg",
        };

        let tmp = tempfile::tempdir().unwrap();
        let xdg_dir = tmp.path().join("xdg-data");
        let dest = xdg_dir.join("animatix/bin/ffmpeg");

        let mut phases = Vec::new();
        let installed = install_managed_ffmpeg(&spec, &dest, None, |progress| {
            if phases.last() != Some(&progress.phase) {
                phases.push(progress.phase);
            }
        })
        .expect("managed install should succeed");
        let _ = server.join();

        assert_eq!(installed, dest);
        assert_eq!(fs::read(&dest).unwrap(), payload);
        assert_eq!(
            phases,
            vec![
                DownloadPhase::Downloading,
                DownloadPhase::Verifying,
                DownloadPhase::Extracting,
                DownloadPhase::Installing,
            ]
        );

        let ctx = ResolveContext {
            xdg_data_home: Some(xdg_dir),
            ..Default::default()
        };
        let resolved = resolve_ffmpeg_with(&ctx, |p| p.is_file()).unwrap();
        assert_eq!(resolved.source, FfmpegSource::ManagedCache);
        assert_eq!(resolved.path, dest);

        assert!(remove_managed_ffmpeg(&dest).unwrap());
        assert!(!remove_managed_ffmpeg(&dest).unwrap());
    }

    #[test]
    fn install_managed_ffmpeg_extracts_optional_sibling_ffprobe_and_removes_it() {
        let ffmpeg_payload = b"MZ-fake-ffmpeg";
        let ffprobe_payload = b"MZ-fake-ffprobe";
        let zip_bytes = build_multi_test_zip(&[
            ("ffmpeg-9.1-essentials_build/bin/ffmpeg.exe", ffmpeg_payload),
            ("ffmpeg-9.1-essentials_build/bin/ffprobe.exe", ffprobe_payload),
        ]);

        let mut hasher = Sha256::new();
        hasher.update(&zip_bytes);
        let expected_sha = format!("{:x}", hasher.finalize());

        let (url, server) = spawn_one_shot_http_server(zip_bytes.clone());
        let leaked_url: &'static str = Box::leak(url.into_boxed_str());
        let leaked_sha: &'static str = Box::leak(expected_sha.into_boxed_str());

        let spec = FfmpegDownloadSpec {
            version: "9.1-test",
            provider: "localhost",
            license: "GPL-3.0",
            url: leaked_url,
            sha256: leaked_sha,
            size_bytes: zip_bytes.len() as u64,
            binary_name: "ffmpeg.exe",
        };

        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("bin/ffmpeg.exe");
        let probe_dest = tmp.path().join("bin/ffprobe.exe");

        install_managed_ffmpeg(&spec, &dest, None, |_| {}).expect("install should succeed");
        let _ = server.join();

        assert_eq!(fs::read(&dest).unwrap(), ffmpeg_payload);
        assert_eq!(fs::read(&probe_dest).unwrap(), ffprobe_payload);

        assert!(remove_managed_ffmpeg(&dest).unwrap());
        assert!(!dest.exists());
        assert!(!probe_dest.exists());
        assert!(!remove_managed_ffmpeg(&dest).unwrap());
    }

    #[test]
    fn install_rejects_tampered_checksum_without_leaving_destination() {
        let zip_bytes = build_test_zip("ffmpeg", b"fake-binary");
        let (url, server) = spawn_one_shot_http_server(zip_bytes.clone());
        let leaked_url: &'static str = Box::leak(url.into_boxed_str());

        let spec = FfmpegDownloadSpec {
            version: "9.1-test",
            provider: "localhost",
            license: "GPL-3.0",
            url: leaked_url,
            sha256: "0000000000000000000000000000000000000000000000000000000000000000",
            size_bytes: zip_bytes.len() as u64,
            binary_name: "ffmpeg",
        };

        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("bin/ffmpeg");
        let err = install_managed_ffmpeg(&spec, &dest, None, |_| {}).unwrap_err();
        let _ = server.join();

        assert!(matches!(err, DownloadError::ChecksumMismatch { .. }));
        assert!(!dest.exists());
    }

    #[test]
    fn install_honors_pre_set_cancel_token() {
        let spec = pinned_spec_for("linux", "x86_64").unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("bin/ffmpeg");
        let cancel = Arc::new(AtomicBool::new(true));

        let err = install_managed_ffmpeg(&spec, &dest, Some(&cancel), |_| {}).unwrap_err();
        assert!(matches!(err, DownloadError::Cancelled));
        assert!(!dest.exists());
    }
}
