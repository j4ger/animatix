#[cfg(not(target_arch = "wasm32"))]
mod cache;

// The browser has no filesystem or system-font directory to scan. Keep the
// same in-memory cache surface, but compile out the native source identity and
// fontdb filesystem features from the wasm graph.
#[cfg(target_arch = "wasm32")]
mod cache {
    use super::{FontContext, FontSetId};
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, OnceLock};

    type Bookkeeping = OnceLock<Mutex<HashMap<(FontSetId, String), Option<Arc<[u8]>>>>>;

    const FACE_DATA_CACHE_CAP: usize = 512;
    const FACE_DATA_BYTE_CAP: usize = 128 * 1024 * 1024;
    const CHAR_FACE_CACHE_CAP: usize = 8192;
    const CLUSTER_FACE_CACHE_CAP: usize = 2048;

    fn evict_font_cache<K, V>(cache: &mut HashMap<K, V>, cap: usize)
    where
        K: Clone + Eq + std::hash::Hash + Ord,
    {
        if cache.len() > cap {
            let mut remove: Vec<_> = cache.keys().cloned().collect();
            remove.sort();
            remove.truncate(cache.len() / 2);
            for key in remove {
                cache.remove(&key);
            }
        }
    }

    fn face_cache() -> &'static Mutex<HashMap<(FontSetId, String), Option<Arc<[u8]>>>> {
        static CACHE: Bookkeeping = OnceLock::new();
        CACHE.get_or_init(|| Mutex::new(HashMap::new()))
    }

    pub(super) fn cached_face_data(font_ctx: &FontContext, id: fontdb::ID) -> Option<Arc<[u8]>> {
        let db = font_ctx.db();
        let (source, _) = db.face_source(id)?;
        let fontdb::Source::Binary(data) = source;
        let key = (font_ctx.font_set_id, super::binary_source_key(&data));
        if let Some(bytes) =
            face_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&key)
        {
            return bytes.clone();
        }
        let bytes = FontContext::face_data(db, id).map(Arc::from);
        let mut cache = face_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        cache.insert(key, bytes.clone());
        evict_font_cache(&mut cache, FACE_DATA_CACHE_CAP);
        let mut retained: usize =
            cache.values().filter_map(|entry| entry.as_ref()).map(|entry| entry.len()).sum();
        if retained > FACE_DATA_BYTE_CAP {
            let mut keys: Vec<_> = cache.keys().cloned().collect();
            keys.sort();
            for key in keys {
                if retained <= FACE_DATA_BYTE_CAP {
                    break;
                }
                if let Some(Some(evicted)) = cache.remove(&key) {
                    retained = retained.saturating_sub(evicted.len());
                }
            }
        }
        bytes
    }

    fn covers(font_ctx: &FontContext, face: &fontdb::FaceInfo, ch: char) -> bool {
        cached_face_data(font_ctx, face.id).is_some_and(|data| {
            ttf_parser::Face::parse(&data, face.index)
                .is_ok_and(|parsed| parsed.glyph_index(ch).is_some())
        })
    }

    pub(super) fn probe_char_face(font_ctx: &FontContext, ch: char) -> Option<fontdb::ID> {
        static CACHE: OnceLock<Mutex<HashMap<(FontSetId, char), Option<usize>>>> = OnceLock::new();
        let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
        let key = (font_ctx.font_set_id, ch);
        let sorted_face_ids = font_ctx.sorted_face_ids();
        if let Some(position) =
            cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&key)
        {
            return position.and_then(|position| sorted_face_ids.get(position).copied());
        }
        let db = font_ctx.db();
        let mut found = None;
        'passes: for prefer_plain in [true, false] {
            for (position, &face_id) in sorted_face_ids.iter().enumerate() {
                let Some(face) = db.face(face_id) else {
                    continue;
                };
                if prefer_plain
                    && (face.style != fontdb::Style::Normal
                        || face.weight != fontdb::Weight::NORMAL
                        || face.monospaced)
                {
                    continue;
                }
                if covers(font_ctx, face, ch) {
                    found = Some(position);
                    break 'passes;
                }
            }
        }
        {
            let mut guard = cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.insert(key, found);
            evict_font_cache(&mut guard, CHAR_FACE_CACHE_CAP);
        }
        found.and_then(|position| sorted_face_ids.get(position).copied())
    }

    pub(super) fn probe_cluster_face(font_ctx: &FontContext, chars: &[char]) -> Option<fontdb::ID> {
        static CACHE: OnceLock<Mutex<HashMap<(FontSetId, String), Option<usize>>>> =
            OnceLock::new();
        let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
        let key = (font_ctx.font_set_id, chars.iter().collect());
        let sorted_face_ids = font_ctx.sorted_face_ids();
        if let Some(position) =
            cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&key)
        {
            return position.and_then(|position| sorted_face_ids.get(position).copied());
        }
        let db = font_ctx.db();
        let mut found = None;
        'passes: for prefer_plain in [true, false] {
            for (position, &face_id) in sorted_face_ids.iter().enumerate() {
                let Some(face) = db.face(face_id) else {
                    continue;
                };
                if prefer_plain && (face.style != fontdb::Style::Normal || face.monospaced) {
                    continue;
                }
                let Some(data) = cached_face_data(font_ctx, face.id) else {
                    continue;
                };
                let Ok(parsed) = ttf_parser::Face::parse(&data, face.index) else {
                    continue;
                };
                if chars.iter().all(|ch| parsed.glyph_index(*ch).is_some()) {
                    found = Some(position);
                    break 'passes;
                }
            }
        }
        {
            let mut guard = cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.insert(key, found);
            evict_font_cache(&mut guard, CLUSTER_FACE_CACHE_CAP);
        }
        found.and_then(|position| sorted_face_ids.get(position).copied())
    }
}

use cache::{cached_face_data, probe_char_face};

use std::collections::HashMap;
use std::sync::Arc;

fn binary_source_key<T: ?Sized>(data: &Arc<T>) -> String {
    format!("binary:{:p}", Arc::as_ptr(data))
}

fn style_order_rank(style: fontdb::Style) -> u8 {
    match style {
        fontdb::Style::Normal => 0,
        fontdb::Style::Italic => 1,
        fontdb::Style::Oblique => 2,
    }
}

/// Produce a canonical, OS `readdir`-independent face ordering over `db`.
///
/// File-backed faces sort by path without touching disk; in-memory binary faces
/// tie-break by SHA-256 of their bytes (never pointer address) so separate
/// processes or differently ordered `load_font_data` calls agree identically.
pub(crate) fn canonical_face_ids(db: &fontdb::Database) -> Arc<[fontdb::ID]> {
    canonical_face_ids_with_digests(db).0
}

fn canonical_face_ids_with_digests(
    db: &fontdb::Database,
) -> (Arc<[fontdb::ID]>, HashMap<usize, [u8; 32]>) {
    use sha2::{Digest, Sha256};

    let mut binary_digests: HashMap<usize, [u8; 32]> = HashMap::new();
    let mut keyed: Vec<_> = db
        .faces()
        .map(|face| {
            let primary_family = face.families.first().map(|(name, _)| name.as_str()).unwrap_or("");
            let primary_lower = primary_family.to_ascii_lowercase();
            let (source_kind, source_path, source_digest) = match db.face_source(face.id) {
                #[cfg(not(target_arch = "wasm32"))]
                Some((fontdb::Source::File(path) | fontdb::Source::SharedFile(path, _), _)) => {
                    (0u8, path.to_string_lossy().into_owned(), [0u8; 32])
                },
                Some((fontdb::Source::Binary(data), _)) => {
                    let ptr_key = Arc::as_ptr(&data) as *const () as usize;
                    let digest = *binary_digests
                        .entry(ptr_key)
                        .or_insert_with(|| Sha256::digest(data.as_ref().as_ref()).into());
                    (1u8, String::new(), digest)
                },
                None => (2u8, String::new(), [0u8; 32]),
            };
            (
                (
                    primary_lower,
                    primary_family.to_string(),
                    face.post_script_name.clone(),
                    style_order_rank(face.style),
                    face.weight.0,
                    face.stretch.to_number(),
                    face.monospaced,
                    face.index,
                    source_kind,
                    source_path,
                    source_digest,
                ),
                face.id,
            )
        })
        .collect();
    keyed.sort_by(|(left, _), (right, _)| left.cmp(right));
    let ids = keyed.into_iter().map(|(_, id)| id).collect::<Vec<_>>().into();
    (ids, binary_digests)
}

fn css_style_distance(want: fontdb::Style, have: fontdb::Style) -> u8 {
    match (want, have) {
        (a, b) if a == b => 0,
        (fontdb::Style::Normal, fontdb::Style::Oblique) => 1,
        (fontdb::Style::Normal, fontdb::Style::Italic) => 2,
        (fontdb::Style::Italic, fontdb::Style::Oblique) => 1,
        (fontdb::Style::Italic, fontdb::Style::Normal) => 2,
        (fontdb::Style::Oblique, fontdb::Style::Italic) => 1,
        (fontdb::Style::Oblique, fontdb::Style::Normal) => 2,
        _ => 3,
    }
}

fn css_weight_distance(want: i32, have: i32) -> (u8, i32) {
    if have == want {
        return (0, 0);
    }
    if (400..=500).contains(&want) {
        if (want..=500).contains(&have) {
            (1, have - want)
        } else if have < want {
            (2, want - have)
        } else {
            (3, have - want)
        }
    } else if want < 400 {
        if have <= want {
            (1, want - have)
        } else {
            (2, have - want)
        }
    } else if have >= want {
        (1, have - want)
    } else {
        (2, want - have)
    }
}

// Persistent font database (FontContext)

#[derive(Clone, Debug)]
enum FontDbSource {
    /// Defers `fontdb::Database::load_system_fonts()` until a lookup actually
    /// misses bundled/registered faces or enumerates system families.
    LazySystem,
    /// Explicitly materialized database (empty, custom test DB, or cloned with
    /// registered font overlays).
    Materialized {
        db: std::sync::Arc<fontdb::Database>,
        sorted_face_ids: Arc<[fontdb::ID]>,
    },
}

/// Share one system `fontdb::Database` per process to avoid rescans (~45–60 ms).
#[derive(Clone, Debug)]
pub struct FontContext {
    source: FontDbSource,
    /// [`Self::load_fonts`] faces stay separate so fast fallback can use the
    /// host font pack without scanning system faces.
    pub(crate) registered_faces: Vec<fontdb::ID>,
    pub(crate) include_bundled: bool,
    /// Base font fingerprint; overlays feed `font_set_id` separately.
    base_font_digest: [u8; 32],
    /// Content identity for the ordered font set visible to this context.
    pub(crate) font_set_id: FontSetId,
}

/// Ordered font content identity. Local fontdb IDs may collide across overlays.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FontSetId(pub [u8; 32]);

/// Owned font bytes and the index of a face inside a font collection.
#[derive(Clone, Debug)]
pub struct FontFaceData {
    pub family: String,
    pub bytes: std::sync::Arc<[u8]>,
    pub face_index: u32,
    pub id: Option<fontdb::ID>,
}

/// Validate at least one loadable face in a temporary database, without
/// affecting any registered font set.
pub fn validate_supported_font_data(bytes: &[u8]) -> Result<(), &'static str> {
    let mut database = fontdb::Database::new();
    database.load_font_data(bytes.to_vec());
    if database.faces().next().is_some() {
        Ok(())
    } else {
        Err("font data contains no supported faces")
    }
}

impl FontSetId {
    fn for_context(
        db: &fontdb::Database,
        registered_faces: &[fontdb::ID],
        base_font_digest: [u8; 32],
        include_bundled: bool,
        binary_digests: &mut HashMap<usize, [u8; 32]>,
    ) -> Self {
        use sha2::{Digest, Sha256};

        let mut hash = Sha256::new();
        hash.update(
            b"animatix-font-set-v3\0fallback:registered-overlay-then-bundled\0variation:wght-ital-slnt\0",
        );
        hash.update([u8::from(include_bundled)]);
        if include_bundled {
            hash.update(bundle_font_fingerprint());
        }
        hash.update(base_font_digest);

        for id in registered_faces {
            let Some(face) = db.face(*id) else { continue };
            hash_fontdb_face(&mut hash, face);
            match db.face_source(*id) {
                Some((fontdb::Source::Binary(data), _)) => {
                    let bytes = data.as_ref().as_ref();
                    let ptr_key = Arc::as_ptr(&data) as *const () as usize;
                    let digest = *binary_digests
                        .entry(ptr_key)
                        .or_insert_with(|| Sha256::digest(bytes).into());
                    hash.update((bytes.len() as u64).to_le_bytes());
                    hash.update(digest);
                },
                _ => {
                    FontContext::with_face_bytes(db, *id, |bytes| {
                        hash.update((bytes.len() as u64).to_le_bytes());
                        hash.update(Sha256::digest(bytes));
                    });
                },
            }
        }
        Self(hash.finalize().into())
    }

    fn database_fingerprint(db: &fontdb::Database, sorted_ids: &[fontdb::ID]) -> [u8; 32] {
        use sha2::{Digest, Sha256};
        let mut hash = Sha256::new();
        let mut source_digests = HashMap::new();
        hash.update(b"animatix-font-database-content-v1\0");
        for &face_id in sorted_ids {
            let Some(face) = db.face(face_id) else {
                continue;
            };
            hash_fontdb_face(&mut hash, face);
            let (source, _) = db.face_source(face.id).expect("enumerated face has a source");
            #[cfg(target_arch = "wasm32")]
            let key = match source {
                fontdb::Source::Binary(data) => binary_source_key(&data),
            };
            #[cfg(not(target_arch = "wasm32"))]
            let key = match source {
                fontdb::Source::Binary(data) => binary_source_key(&data),
                fontdb::Source::File(path) | fontdb::Source::SharedFile(path, _) => {
                    format!("file:{}", path.display())
                },
            };
            // Hash shared collection bytes once; retain each face in canonical sorted order.
            let digest = source_digests.entry(key).or_insert_with(|| {
                FontContext::with_face_bytes(db, face.id, |bytes| {
                    (bytes.len() as u64, <[u8; 32]>::from(Sha256::digest(bytes)))
                })
            });
            if let Some((length, digest)) = digest {
                hash.update(length.to_le_bytes());
                hash.update(digest);
            }
        }
        hash.finalize().into()
    }
}

fn hash_fontdb_face(hash: &mut sha2::Sha256, face: &fontdb::FaceInfo) {
    use sha2::Digest;
    let family = face.families.first().map(|(name, _)| name.as_bytes()).unwrap_or_default();
    hash.update((family.len() as u64).to_le_bytes());
    hash.update(family);
    hash.update(face.index.to_le_bytes());
    hash.update(face.weight.0.to_le_bytes());
    hash.update([style_order_rank(face.style)]);
}

fn bundle_font_fingerprint() -> [u8; 32] {
    static FINGERPRINT: std::sync::OnceLock<[u8; 32]> = std::sync::OnceLock::new();
    *FINGERPRINT.get_or_init(|| {
        use sha2::{Digest, Sha256};
        let mut hash = Sha256::new();
        // Bundle order is fallback order; identify each face by its content,
        // metadata and collection index rather than fontdb's local id.
        for face in BUNDLED_FONTS {
            hash.update((face.family.len() as u64).to_le_bytes());
            hash.update(face.family.as_bytes());
            hash.update(face.weight.to_bits().to_le_bytes());
            hash.update(face.style.as_bytes());
            hash.update(0u32.to_le_bytes());
            hash.update(Sha256::digest(face.data));
        }
        for face in VARIABLE_FONTS {
            hash.update((face.family.len() as u64).to_le_bytes());
            hash.update(face.family.as_bytes());
            hash.update(face.weight.to_bits().to_le_bytes());
            hash.update(face.style.as_bytes());
            hash.update(0u32.to_le_bytes());
            hash.update(Sha256::digest(face.data));
        }
        hash.finalize().into()
    })
}

/// Copy bundled bytes into shared Arcs once, not per hardware layout.
pub(crate) static SHARED_BUNDLED_FONT_DATA: std::sync::LazyLock<Vec<Arc<[u8]>>> =
    std::sync::LazyLock::new(|| BUNDLED_FONTS.iter().map(|face| Arc::from(face.data)).collect());

pub(crate) static SHARED_VARIABLE_FONT_DATA: std::sync::LazyLock<Vec<Arc<[u8]>>> =
    std::sync::LazyLock::new(|| VARIABLE_FONTS.iter().map(|face| Arc::from(face.data)).collect());

pub(crate) fn bundled_face_data(face: &'static BundledFont) -> FontFaceData {
    let index = BUNDLED_FONTS
        .iter()
        .position(|candidate| std::ptr::eq(candidate, face))
        .expect("bundled face is a member of BUNDLED_FONTS");
    FontFaceData {
        family: face.family.to_string(),
        bytes: Arc::clone(&SHARED_BUNDLED_FONT_DATA[index]),
        face_index: 0,
        // Bundled face ids are local to this ordered bundle. The text cache
        // additionally includes the bundle content in FontSetId.
        id: None,
    }
}

pub(crate) fn bundled_variable_face_data(
    family: &str,
    style: &str,
    _weight: f32,
) -> Option<FontFaceData> {
    let want_italic = matches!(style, "italic" | "oblique");
    for (index, face) in VARIABLE_FONTS.iter().enumerate() {
        let face_italic = matches!(face.style, "italic" | "oblique");
        if !face.family.eq_ignore_ascii_case(family) || face_italic != want_italic {
            continue;
        }
        return Some(FontFaceData {
            family: face.family.to_string(),
            bytes: Arc::clone(&SHARED_VARIABLE_FONT_DATA[index]),
            face_index: 0,
            id: None,
        });
    }
    None
}

/// Load (once) and cache the system font database for the whole process. The
/// database is only read after construction, so sharing it is safe.
pub(crate) fn system_fonts_db() -> &'static std::sync::Arc<fontdb::Database> {
    use std::sync::OnceLock;
    static DB: OnceLock<std::sync::Arc<fontdb::Database>> = OnceLock::new();
    DB.get_or_init(|| {
        #[cfg(target_arch = "wasm32")]
        return std::sync::Arc::new(fontdb::Database::new());
        #[cfg(not(target_arch = "wasm32"))]
        {
            let mut db = fontdb::Database::new();
            db.load_system_fonts();
            std::sync::Arc::new(db)
        }
    })
}

fn system_sorted_face_ids() -> &'static Arc<[fontdb::ID]> {
    static SORTED: std::sync::OnceLock<Arc<[fontdb::ID]>> = std::sync::OnceLock::new();
    SORTED.get_or_init(|| canonical_face_ids(system_fonts_db()))
}

fn system_font_base_digest() -> [u8; 32] {
    static DIGEST: std::sync::OnceLock<[u8; 32]> = std::sync::OnceLock::new();
    *DIGEST.get_or_init(|| {
        use sha2::{Digest, Sha256};
        Sha256::digest(b"animatix-system-font-base-v1\0").into()
    })
}

fn default_system_font_set_id() -> FontSetId {
    static ID: std::sync::OnceLock<FontSetId> = std::sync::OnceLock::new();
    *ID.get_or_init(|| {
        let empty = fontdb::Database::new();
        let mut binary_digests = HashMap::new();
        FontSetId::for_context(
            &empty,
            &[],
            system_font_base_digest(),
            cfg!(feature = "bundled-fonts"),
            &mut binary_digests,
        )
    })
}

impl Default for FontContext {
    fn default() -> Self {
        Self::new()
    }
}

impl FontContext {
    /// Number of faces explicitly registered by the host or project.
    pub fn registered_face_count(&self) -> usize {
        self.registered_faces.len()
    }

    pub(crate) fn db(&self) -> &std::sync::Arc<fontdb::Database> {
        match &self.source {
            FontDbSource::LazySystem => system_fonts_db(),
            FontDbSource::Materialized { db, .. } => db,
        }
    }

    pub(crate) fn sorted_face_ids(&self) -> &Arc<[fontdb::ID]> {
        match &self.source {
            FontDbSource::LazySystem => system_sorted_face_ids(),
            FontDbSource::Materialized {
                sorted_face_ids, ..
            } => sorted_face_ids,
        }
    }

    /// Empty system/bundled context for deterministic callers that supply
    /// every face explicitly, e.g. cross-target parity probes.
    pub fn empty() -> Self {
        let db = std::sync::Arc::new(fontdb::Database::new());
        let sorted_face_ids: Arc<[fontdb::ID]> = Arc::from([]);
        let base_font_digest = FontSetId::database_fingerprint(&db, &sorted_face_ids);
        let mut binary_digests = HashMap::new();
        let font_set_id =
            FontSetId::for_context(&db, &[], base_font_digest, false, &mut binary_digests);
        Self {
            source: FontDbSource::Materialized {
                db,
                sorted_face_ids,
            },
            registered_faces: Vec::new(),
            include_bundled: false,
            base_font_digest,
            font_set_id,
        }
    }

    /// Create a new font context backed by process-wide system fonts (loaded
    /// lazily on the first lookup that misses bundled and registered faces).
    pub fn new() -> Self {
        Self {
            source: FontDbSource::LazySystem,
            registered_faces: Vec::new(),
            include_bundled: cfg!(feature = "bundled-fonts"),
            base_font_digest: system_font_base_digest(),
            font_set_id: default_system_font_set_id(),
        }
    }

    /// Identity of this context's fonts and fallback ordering.
    pub fn font_set_id(&self) -> FontSetId {
        self.font_set_id
    }

    #[cfg(test)]
    pub(crate) fn with_database(db: std::sync::Arc<fontdb::Database>) -> Self {
        let (sorted_face_ids, mut binary_digests) = canonical_face_ids_with_digests(&db);
        let base_font_digest = FontSetId::database_fingerprint(&db, &sorted_face_ids);
        let font_set_id = FontSetId::for_context(
            &db,
            &[],
            base_font_digest,
            cfg!(feature = "bundled-fonts"),
            &mut binary_digests,
        );
        Self {
            source: FontDbSource::Materialized {
                db,
                sorted_face_ids,
            },
            registered_faces: Vec::new(),
            include_bundled: cfg!(feature = "bundled-fonts"),
            base_font_digest,
            font_set_id,
        }
    }

    fn query_sorted_face(
        &self,
        family: &str,
        weight: f32,
        style: fontdb::Style,
    ) -> Option<fontdb::ID> {
        let want_weight = weight.round().clamp(1.0, 1000.0) as i32;
        let normal_stretch = fontdb::Stretch::Normal.to_number() as i32;
        let db = self.db();
        self.sorted_face_ids()
            .iter()
            .copied()
            .filter_map(|id| {
                let face = db.face(id)?;
                if !face.families.iter().any(|(name, _)| name.eq_ignore_ascii_case(family)) {
                    return None;
                }
                let stretch_dist = (face.stretch.to_number() as i32 - normal_stretch).abs();
                let style_dist = css_style_distance(style, face.style);
                let weight_dist = css_weight_distance(want_weight, face.weight.0 as i32);
                Some(((stretch_dist, style_dist, weight_dist), id))
            })
            .min_by_key(|(cost, _)| *cost)
            .map(|(_, id)| id)
    }

    pub(crate) fn has_family(&self, family: &str) -> bool {
        (self.include_bundled
            && BUNDLED_FONTS.iter().any(|font| font.family.eq_ignore_ascii_case(family)))
            || self.query_sorted_face(family, 400.0, fontdb::Style::Normal).is_some()
            || self
                .db()
                .query(&fontdb::Query {
                    families: &[fontdb::Family::Name(family)],
                    ..Default::default()
                })
                .is_some()
    }

    /// Return at most one regular system face per probe character. Startup-only;
    /// callers should cache the result for the application lifetime.
    pub fn font_for_glyphs(&self, probes: &[char]) -> Vec<(Vec<u8>, u32)> {
        let db = self.db();
        let sorted_face_ids = self.sorted_face_ids();
        let mut covered = vec![false; probes.len()];
        let mut fonts = Vec::new();

        // First pass prefers the generic UI face shape; second fills remaining probes.
        for pass in 0..2 {
            if covered.iter().all(|covered| *covered) {
                break;
            }
            for &face_id in sorted_face_ids.iter() {
                let Some(face) = db.face(face_id) else {
                    continue;
                };
                let pass_matches = if pass == 0 {
                    face.style == fontdb::Style::Normal
                        && face.weight == fontdb::Weight::NORMAL
                        && !face.monospaced
                } else {
                    face.style == fontdb::Style::Normal && !face.monospaced
                };
                if !pass_matches {
                    continue;
                }

                let Some(data) = Self::probe_face_data(db, face, probes, &mut covered) else {
                    continue;
                };
                fonts.push((data, face.index));
                if covered.iter().all(|covered| *covered) {
                    return fonts;
                }
            }
        }

        // Fallback scan for probes only covered by a mono/bold face.
        for &face_id in sorted_face_ids.iter() {
            if covered.iter().all(|covered| *covered) {
                break;
            }
            let Some(face) = db.face(face_id) else {
                continue;
            };
            let Some(data) = Self::probe_face_data(db, face, probes, &mut covered) else {
                continue;
            };
            fonts.push((data, face.index));
        }

        fonts
    }

    fn probe_face_data(
        db: &fontdb::Database,
        face: &fontdb::FaceInfo,
        probes: &[char],
        covered: &mut [bool],
    ) -> Option<Vec<u8>> {
        db.with_face_data(face.id, |data, face_index| {
            let parsed = ttf_parser::Face::parse(data, face_index).ok()?;
            let mut covers_any = false;
            for (index, probe) in probes.iter().enumerate() {
                if !covered[index] && parsed.glyph_index(*probe).is_some() {
                    covered[index] = true;
                    covers_any = true;
                }
            }
            covers_any.then(|| data.to_vec())
        })
        .flatten()
    }

    /// Return a sorted list of all available font family names from the system.
    pub fn families(&self) -> Vec<String> {
        let db = self.db();
        let mut names: Vec<String> = self
            .sorted_face_ids()
            .iter()
            .filter_map(|&id| db.face(id)?.families.first().map(|(name, _)| name.clone()))
            .collect();
        if self.include_bundled {
            names.extend(BUNDLED_FONTS.iter().map(|font| font.family.to_string()));
        }
        names.sort();
        names.dedup();
        names
    }

    pub(crate) fn with_face_bytes<R>(
        db: &fontdb::Database,
        id: fontdb::ID,
        f: impl FnOnce(&[u8]) -> R,
    ) -> Option<R> {
        let (source, _index) = db.face_source(id)?;
        match source {
            fontdb::Source::Binary(data) => Some(f(data.as_ref().as_ref())),
            #[cfg(not(target_arch = "wasm32"))]
            fontdb::Source::File(path) => std::fs::read(path).ok().map(|bytes| f(&bytes)),
            #[cfg(not(target_arch = "wasm32"))]
            fontdb::Source::SharedFile(_path, data) => Some(f(data.as_ref().as_ref())),
        }
    }

    pub(crate) fn face_data(db: &fontdb::Database, id: fontdb::ID) -> Option<Vec<u8>> {
        let (source, _index) = db.face_source(id)?;
        match source {
            fontdb::Source::Binary(data) => Some(data.as_ref().as_ref().to_vec()),
            #[cfg(not(target_arch = "wasm32"))]
            fontdb::Source::File(path) => std::fs::read(path).ok(),
            #[cfg(not(target_arch = "wasm32"))]
            fontdb::Source::SharedFile(_path, data) => Some(data.as_ref().as_ref().to_vec()),
        }
    }

    /// Register fonts for `font_family` with one database clone and content
    /// hash per batch. Empty batches leave the compilation cache unchanged.
    pub fn load_fonts<I>(&mut self, fonts: I)
    where
        I: IntoIterator<Item = Vec<u8>>,
    {
        self.load_font_sources(
            fonts
                .into_iter()
                .map(|bytes| Arc::new(bytes) as Arc<dyn AsRef<[u8]> + Send + Sync>),
        );
    }

    /// Keep shared font bytes alive without copying; build face records normally.
    pub fn load_font_data<I>(&mut self, fonts: I)
    where
        I: IntoIterator<Item = Arc<[u8]>>,
    {
        self.load_font_sources(
            fonts
                .into_iter()
                .map(|bytes| Arc::new(bytes) as Arc<dyn AsRef<[u8]> + Send + Sync>),
        );
    }

    fn load_font_sources<I>(&mut self, fonts: I)
    where
        I: IntoIterator<Item = Arc<dyn AsRef<[u8]> + Send + Sync>>,
    {
        let sources: Vec<_> =
            fonts.into_iter().filter(|bytes| !bytes.as_ref().as_ref().is_empty()).collect();
        if sources.is_empty() {
            return;
        }
        let mut db = (**self.db()).clone();
        let mut loaded = Vec::new();
        for source in sources {
            let ids = db.load_font_source(fontdb::Source::Binary(source));
            loaded.extend(ids);
        }
        if !loaded.is_empty() {
            self.registered_faces.extend(loaded);
            let (sorted_face_ids, mut binary_digests) = canonical_face_ids_with_digests(&db);
            let db = std::sync::Arc::new(db);
            self.font_set_id = FontSetId::for_context(
                &db,
                &self.registered_faces,
                self.base_font_digest,
                self.include_bundled,
                &mut binary_digests,
            );
            self.source = FontDbSource::Materialized {
                db,
                sorted_face_ids,
            };
        }
    }

    /// Register one in-memory font. See [`Self::load_fonts`].
    pub fn load_font_bytes(&mut self, bytes: Vec<u8>) {
        self.load_fonts(std::iter::once(bytes));
    }

    /// Load owned data for a queried face; callers parse it only while the
    /// returned Arc is alive, so font bytes never need to be leaked.
    pub fn load_face(&self, family: &str, weight: f32, style: &str) -> Option<FontFaceData> {
        self.load_face_data(family, weight, style)
    }

    /// Load the raw face bytes and face index for a queried font.
    pub fn load_face_data(&self, family: &str, weight: f32, style: &str) -> Option<FontFaceData> {
        let fontdb_style = match style {
            "italic" | "oblique" => fontdb::Style::Italic,
            _ => fontdb::Style::Normal,
        };
        let db = self.db();
        let id = self.query_sorted_face(family, weight, fontdb_style).or_else(|| {
            db.query(&fontdb::Query {
                families: &[fontdb::Family::Name(family)],
                weight: fontdb::Weight(weight.round() as u16),
                style: fontdb_style,
                ..Default::default()
            })
        })?;
        let face = db.face(id)?;
        Some(FontFaceData {
            family: family.to_string(),
            bytes: cached_face_data(self, id)?,
            face_index: face.index,
            id: Some(id),
        })
    }

    /// Prefer an explicitly registered family over the process defaults.
    /// Variable faces keep the same continuous weight behavior on native/web.
    pub(crate) fn registered_face_data(
        &self,
        family: &str,
        weight: f32,
        style: &str,
    ) -> Option<FontFaceData> {
        if self.registered_faces.is_empty() {
            return None;
        }
        let db = self.db();
        let italic = matches!(style, "italic" | "oblique");
        self.registered_faces
            .iter()
            .rev()
            .filter_map(|id| {
                let info = db.face(*id)?;
                if !info.families.iter().any(|(name, _)| name.eq_ignore_ascii_case(family)) {
                    return None;
                }
                let data = FontFaceData {
                    family: family.into(),
                    bytes: cached_face_data(self, *id)?,
                    face_index: info.index,
                    id: Some(*id),
                };
                let face = ttf_parser::Face::parse(&data.bytes, data.face_index).ok()?;
                let wrong_style = face.is_italic() != italic;
                let axis = face
                    .variation_axes()
                    .into_iter()
                    .find(|axis| axis.tag == ttf_parser::Tag::from_bytes(b"wght"));
                let distance = if let Some(axis) = axis {
                    (weight - weight.clamp(axis.min_value, axis.max_value)).abs()
                } else {
                    (face.weight().to_number() as f32 - weight).abs()
                };
                Some(((wrong_style, distance), data))
            })
            .min_by(|(left, _), (right, _)| {
                left.0.cmp(&right.0).then_with(|| left.1.total_cmp(&right.1))
            })
            .map(|(_, data)| data)
    }

    /// Find a system fallback only for characters absent from prepared faces.
    /// The probe and face bytes are bounded, font-environment-specific caches.
    pub(crate) fn fallback_face_for_char(&self, ch: char) -> Option<FontFaceData> {
        let id = probe_char_face(self, ch)?;
        let info = self.db().face(id)?;
        Some(FontFaceData {
            family: info.families.first()?.0.clone(),
            bytes: cached_face_data(self, id)?,
            face_index: info.index,
            id: Some(id),
        })
    }

    pub(crate) fn fallback_face_for_cluster(&self, chars: &[char]) -> Option<FontFaceData> {
        let id = cache::probe_cluster_face(self, chars)?;
        let info = self.db().face(id)?;
        Some(FontFaceData {
            family: info.families.first()?.0.clone(),
            bytes: cached_face_data(self, id)?,
            face_index: info.index,
            id: Some(id),
        })
    }

    /// Faces registered through [`Self::load_fonts`], in registration order.
    /// The fast path uses these as fallback when no bundled static faces are
    /// compiled in (the web font-pack build).
    pub(crate) fn loaded_faces(&self) -> Vec<FontFaceData> {
        if self.registered_faces.is_empty() {
            return Vec::new();
        }
        let db = self.db();
        self.registered_faces
            .iter()
            .filter_map(|id| {
                let face = db.face(*id)?;
                let family = face.families.first()?.0.clone();
                let data = cached_face_data(self, *id)?;
                Some(FontFaceData {
                    family,
                    bytes: data,
                    face_index: face.index,
                    id: Some(*id),
                })
            })
            .collect()
    }
}

/// Keep each bundled face's CSS weight/style so fast layout can rank faces
/// as fontdb does.
pub(crate) struct BundledFont {
    pub(crate) family: &'static str,
    pub(crate) data: &'static [u8],
    pub(crate) weight: f32,
    pub(crate) style: &'static str,
}

/// The bundled face of `family` answering a weight/style query: style decides
/// first, then the nearest available weight.
pub(crate) fn bundled_face(family: &str, weight: f32, style: &str) -> Option<&'static BundledFont> {
    let want_italic = style == "italic" || style == "oblique";
    BUNDLED_FONTS.iter().filter(|bf| bf.family == family).min_by_key(|bf| {
        let has_italic = bf.style == "italic" || bf.style == "oblique";
        let style_cost = u32::from(has_italic != want_italic);
        let weight_cost = (bf.weight - weight).abs().round() as u32;
        (style_cost, weight_cost)
    })
}

/// Fonts embedded at compile time. Add new fonts here.
pub(crate) static BUNDLED_FONTS: &[BundledFont] = &[
    // Open Sans static faces (Apache-2.0; provenance/SHA-256 in
    // assets/fonts/README.md). Static faces remain available to the rich
    // compiler; ordinary text instances VARIABLE_FONTS consistently.
    #[cfg(feature = "bundled-fonts")]
    BundledFont {
        family: "Open Sans",
        data: include_bytes!("../assets/fonts/OpenSans-Regular.ttf"),
        weight: 400.0,
        style: "normal",
    },
    // Slim builds need this face for CJK coverage without system fonts.
    #[cfg(feature = "bundled-fonts")]
    BundledFont {
        family: "Noto Sans SC",
        data: include_bytes!("../assets/fonts/NotoSansSC-Common.ttf"),
        weight: 400.0,
        style: "normal",
    },
    // Not rich-text-gated: plain-Latin titles on the slim embed ask for bold
    // (~220 KB). Ordinary text also supports italic in every build.
    #[cfg(feature = "bundled-fonts")]
    BundledFont {
        family: "Open Sans",
        data: include_bytes!("../assets/fonts/OpenSans-Bold.ttf"),
        weight: 700.0,
        style: "normal",
    },
    #[cfg(feature = "bundled-fonts")]
    BundledFont {
        family: "Open Sans",
        data: include_bytes!("../assets/fonts/OpenSans-Italic.ttf"),
        weight: 400.0,
        style: "italic",
    },
    #[cfg(feature = "bundled-fonts")]
    BundledFont {
        family: "Open Sans",
        data: include_bytes!("../assets/fonts/OpenSans-BoldItalic.ttf"),
        weight: 700.0,
        style: "italic",
    },
    #[cfg(feature = "bundled-fonts")]
    BundledFont {
        family: DEFAULT_MATH_FONT_FAMILY,
        data: include_bytes!("../assets/fonts/FiraMath-Regular.otf"),
        weight: 400.0,
        style: "normal",
    },
    #[cfg(feature = "bundled-fonts")]
    BundledFont {
        family: DEFAULT_CODE_FONT_FAMILY,
        data: include_bytes!("../assets/fonts/DejaVuSansMono.ttf"),
        weight: 400.0,
        style: "normal",
    },
    #[cfg(feature = "bundled-fonts")]
    BundledFont {
        family: DEFAULT_CODE_FONT_FAMILY,
        data: include_bytes!("../assets/fonts/DejaVuSansMono-Bold.ttf"),
        weight: 700.0,
        style: "normal",
    },
    #[cfg(feature = "bundled-fonts")]
    BundledFont {
        family: DEFAULT_CODE_FONT_FAMILY,
        data: include_bytes!("../assets/fonts/DejaVuSansMono-Oblique.ttf"),
        weight: 400.0,
        style: "italic",
    },
    #[cfg(feature = "bundled-fonts")]
    BundledFont {
        family: DEFAULT_CODE_FONT_FAMILY,
        data: include_bytes!("../assets/fonts/DejaVuSansMono-BoldOblique.ttf"),
        weight: 700.0,
        style: "italic",
    },
];

/// Default font family used when the requested one is not available.
pub const DEFAULT_FONT_FAMILY: &str = "Open Sans";
/// Default monospace family used by Code.
pub const DEFAULT_CODE_FONT_FAMILY: &str = "DejaVu Sans Mono";
/// Default math font family used for math rendering.
pub const DEFAULT_MATH_FONT_FAMILY: &str = "Fira Math";
/// The weight a caller that never says otherwise compiles at.
pub const DEFAULT_FONT_WEIGHT: f32 = 400.0;

/// Parse a font weight value (numeric or string alias) to f32.
pub fn parse_font_weight(value: &str) -> f32 {
    match value {
        "thin" => 100.0,
        "extralight" => 200.0,
        "light" => 300.0,
        "normal" | "regular" => 400.0,
        "medium" => 500.0,
        "semibold" => 600.0,
        "bold" => 700.0,
        "extrabold" => 800.0,
        "black" => 900.0,
        _ => value.parse::<f32>().unwrap_or(400.0),
    }
}

pub(crate) static VARIABLE_FONTS: &[BundledFont] = &[
    #[cfg(feature = "bundled-fonts")]
    BundledFont {
        family: "Open Sans",
        data: include_bytes!("../assets/fonts/OpenSans-Variable.ttf"),
        weight: 400.0,
        style: "normal",
    },
    #[cfg(feature = "bundled-fonts")]
    BundledFont {
        family: "Open Sans",
        data: include_bytes!("../assets/fonts/OpenSans-Italic-Variable.ttf"),
        weight: 400.0,
        style: "italic",
    },
];

/// Resolve a font family to the string used in Typst markup: bundled first,
/// then system fonts, then [`DEFAULT_FONT_FAMILY`].
pub fn resolve_font_family(requested: &str, font_ctx: &FontContext) -> String {
    if requested.is_empty() {
        return DEFAULT_FONT_FAMILY.to_string();
    }

    for bf in BUNDLED_FONTS.iter().filter(|_| font_ctx.include_bundled) {
        if bf.family.eq_ignore_ascii_case(requested) {
            return bf.family.to_string();
        }
    }

    if font_ctx.has_family(requested) {
        return requested.to_string();
    }

    DEFAULT_FONT_FAMILY.to_string()
}

/// Return a sorted list of all available font family names (bundled + system).
pub fn available_font_families(font_ctx: &FontContext) -> Vec<String> {
    let mut families: Vec<String> = if font_ctx.include_bundled {
        BUNDLED_FONTS.iter().map(|bf| bf.family.to_string()).collect()
    } else {
        Vec::new()
    };
    families.extend(font_ctx.families());
    families.sort();
    families.dedup();
    families
}

#[cfg(test)]
mod supported_font_data_tests {
    use super::validate_supported_font_data;

    #[test]
    fn validates_supported_faces_without_accepting_empty_or_corrupt_data() {
        let valid = include_bytes!("../assets/fonts/OpenSans-Regular.ttf");
        assert!(validate_supported_font_data(valid).is_ok());
        assert!(validate_supported_font_data(&[]).is_err());
        assert!(validate_supported_font_data(b"<!doctype html><html>not a font</html>").is_err());
        assert!(validate_supported_font_data(&valid[..valid.len() / 2]).is_err());
    }
}
