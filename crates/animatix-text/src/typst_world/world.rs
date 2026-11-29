#[cfg(feature = "rich-text")]
use crate::font_context::{
    BUNDLED_FONT_FACES, BUNDLED_FONTS, DEFAULT_CODE_FONT_FAMILY, FontContext, VARIABLE_FONT_FACES,
};
#[cfg(feature = "rich-text")]
use animatix_core::error::RenderError;
#[cfg(feature = "rich-text")]
use typst::foundations::{Bytes, Datetime};
#[cfg(feature = "rich-text")]
use typst::syntax::{FileId, Source};
#[cfg(feature = "rich-text")]
use typst::text::{Font, FontBook};
#[cfg(feature = "rich-text")]
use typst::utils::LazyHash;
#[cfg(feature = "rich-text")]
use typst::{Library, LibraryExt, World};

#[cfg(feature = "rich-text")]
/// A Typst world implementation for compiling text and math.
pub struct TypstWorld {
    /// The source document.
    source: Source,
    modules: std::collections::HashMap<FileId, Source>,
    /// Loaded fonts.
    fonts: Vec<Font>,
    /// Font book mapping indices to font info.
    book: LazyHash<FontBook>,
    /// Typst standard library.
    library: LazyHash<Library>,
}

#[cfg(feature = "rich-text")]
/// Build a TypstWorld with bundled fonts + any requested system fonts loaded.
fn build_world(
    source: Source,
    extra_fonts: &[&str],
    fallback_fonts: &[Font],
    font_ctx: &FontContext,
) -> Result<TypstWorld, RenderError> {
    let mut fonts = Vec::with_capacity(BUNDLED_FONTS.len() + extra_fonts.len());
    let mut book = FontBook::new();
    let overlay_families = font_ctx.registered_family_names();
    let is_overlay_family =
        |family: &str| overlay_families.iter().any(|overlay| overlay.eq_ignore_ascii_case(family));
    let wants_code_font = extra_fonts
        .iter()
        .any(|font| font.eq_ignore_ascii_case(DEFAULT_CODE_FONT_FAMILY));

    // Clone shared parsed handles. Explicit families replace bundled ones.
    for (bf, cached) in BUNDLED_FONTS.iter().zip(BUNDLED_FONT_FACES.iter()).filter(|(bf, _)| {
        font_ctx.include_bundled
            && !is_overlay_family(bf.family)
            && (bf.family != DEFAULT_CODE_FONT_FAMILY || wants_code_font)
    }) {
        let font = cached.clone().ok_or_else(|| {
            RenderError::TextCompilation(format!("Failed to load bundled font: {}", bf.family))
        })?;
        book.push(font.info().clone());
        fonts.push(font);
    }

    // Always register the variable pair: `FontBook::distance` ranks in-range
    // axis faces at zero. Static swaps made ink non-monotone (450/500:
    // 516.3/508.8 px; 599/600/601: 533.2/553.8/533.5 px). Keep the statics
    // for fallback.
    for font in VARIABLE_FONT_FACES
        .iter()
        .filter(|font| font_ctx.include_bundled && !is_overlay_family(&font.info().family))
    {
        book.push(font.info().clone());
        fonts.push(font.clone());
    }

    // Include all explicit faces: str.from-unicode can hide glyphs from a
    // source scan. Reverse registration so the latest face wins ties.
    for font in font_ctx.registered_typst_fonts() {
        book.push(font.info().clone());
        fonts.push(font);
    }

    // Preserve bundled metrics unless an overlay replaces them. Load all
    // overlay faces or query four system emphasis variants.
    let mut handled_families: Vec<String> = Vec::new();
    for family in extra_fonts {
        if handled_families.iter().any(|loaded| loaded.eq_ignore_ascii_case(family)) {
            continue;
        }
        handled_families.push((*family).to_string());
        let is_overlay = is_overlay_family(family);
        if is_overlay {
            continue;
        }
        if !is_overlay && fonts.iter().any(|f| f.info().family.eq_ignore_ascii_case(family)) {
            continue;
        }
        for font in font_ctx.load_font_emphasis_faces(family) {
            if !is_overlay
                && fonts.iter().any(|f| {
                    f.info().family == font.info().family
                        && f.info().variant.weight == font.info().variant.weight
                        && f.info().variant.style == font.info().variant.style
                })
            {
                continue;
            }
            book.push(font.info().clone());
            fonts.push(font);
        }
    }

    // Add one fallback face per family for uncovered glyphs (CJK, Cyrillic, …).
    for font in fallback_fonts {
        if fonts.iter().any(|f| f.info().family.eq_ignore_ascii_case(&font.info().family)) {
            continue;
        }
        book.push(font.info().clone());
        fonts.push(font.clone());
    }

    let library = typst::Library::builder().build();
    Ok(TypstWorld {
        source,
        modules: Default::default(),
        fonts,
        book: LazyHash::new(book),
        library: LazyHash::new(library),
    })
}

#[cfg(feature = "rich-text")]
impl TypstWorld {
    pub(super) fn add_sources(&mut self, sources: &crate::TypstSources) -> Result<(), RenderError> {
        use typst::syntax::{RootedPath, VirtualPath, VirtualRoot};
        for (name, text) in &sources.0 {
            let path = VirtualPath::new(name).map_err(|error| {
                RenderError::TextCompilation(format!("invalid Typst module path {name:?}: {error}"))
            })?;
            let id = RootedPath::new(VirtualRoot::Project, path).intern();
            if id == self.source.id()
                || self.modules.insert(id, Source::new(id, text.clone())).is_some()
            {
                return Err(RenderError::TextCompilation(format!(
                    "duplicate Typst source {name:?}"
                )));
            }
        }
        Ok(())
    }

    /// Create a new Typst world with additional font families plus
    /// pre-collected glyph-fallback fonts (see `collect_fallback_fonts`).
    pub fn with_fonts_and_fallback(
        source: Source,
        fonts: &[&str],
        fallback_fonts: &[Font],
        font_ctx: &FontContext,
    ) -> Result<Self, RenderError> {
        build_world(source, fonts, fallback_fonts, font_ctx)
    }
}

#[cfg(feature = "rich-text")]
impl World for TypstWorld {
    fn library(&self) -> &LazyHash<Library> {
        &self.library
    }

    fn book(&self) -> &LazyHash<FontBook> {
        &self.book
    }

    fn main(&self) -> FileId {
        self.source.id()
    }

    fn source(&self, id: FileId) -> typst::diag::FileResult<Source> {
        if id == self.source.id() {
            Ok(self.source.clone())
        } else if let Some(source) = self.modules.get(&id) {
            Ok(source.clone())
        } else {
            Err(typst::diag::FileError::NotFound(id.vpath().get_without_slash().into()))
        }
    }

    fn file(&self, id: FileId) -> typst::diag::FileResult<Bytes> {
        Err(typst::diag::FileError::NotFound(id.vpath().get_without_slash().into()))
    }

    fn font(&self, index: usize) -> Option<Font> {
        self.fonts.get(index).cloned()
    }

    fn today(&self, _offset: Option<typst::foundations::Duration>) -> Option<Datetime> {
        None
    }
}
