use animatix_core::error::RenderError;

use crate::code_highlight::HighlightPalette;
use crate::fast_layout::{
    HardwareTextLayout, compile_code_fast, compile_text_fast, compile_text_fast_wrapped,
};
use crate::font_context::FontContext;
use crate::geometry::measure_text_paths;
use crate::math::{compile_math, compile_math_grouped};
use crate::request::{TextCacheKey, TextCompileRequest};
use crate::{CompiledText, TextPath};

/// Identifies the kind of text being compiled.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextKind {
    /// Plain literal text.
    Text,
    /// AsciiMath formula.
    Math,
    /// Syntax-highlighted code block.
    Code,
}

/// Default font size used when a text primitive has no `font_size` property.
pub fn default_font_size(kind: TextKind) -> f32 {
    match kind {
        TextKind::Code => 24.0,
        TextKind::Text | TextKind::Math => 48.0,
    }
}

/// Memoized output of one text compilation: centered glyph paths plus metrics.
#[derive(Clone)]
pub struct CachedText {
    pub layout_metrics: Option<crate::TextLayoutMetrics>,
    /// Glyph paths, centered around the origin.
    pub paths: std::sync::Arc<[TextPath]>,
    /// Font ascent in scene units.
    pub ascent: f32,
    /// Font descent in scene units.
    pub descent: f32,
    /// Baseline offset from center.
    pub baseline_offset: f32,
    /// Half size `[w/2, h/2]` as returned by [`measure_text_paths`].
    pub half_size: [f32; 2],
    /// Optional hardware glyph layout for direct Vello `draw_glyphs` execution.
    pub hardware_layout: Option<std::sync::Arc<HardwareTextLayout>>,
    /// Characters in the request that lacked glyphs in the resolved face chain,
    /// populated lazily on the first diagnostic query.
    missing_glyphs: std::sync::OnceLock<std::sync::Arc<[char]>>,
}

impl CachedText {
    /// Characters in `request` lacking glyphs in the resolved face chain,
    /// computed lazily on first diagnostic query and memoized across rebuilds.
    pub fn missing_glyphs(
        &self,
        request: &TextCompileRequest<'_>,
        font_ctx: &FontContext,
    ) -> &[char] {
        self.missing_glyphs
            .get_or_init(|| {
                crate::plain_text::missing_text_glyphs(
                    request.kind,
                    request.content,
                    request.style.font_family,
                    request.style.font_weight,
                    request.style.font_style,
                    request.allow_fast_path,
                    font_ctx,
                )
                .into()
            })
            .as_ref()
    }
}

/// Memoized grouped AsciiMath output: centered glyph paths plus one range per
/// authored `@name{...}` term and layout metrics.
#[derive(Clone)]
pub struct CachedGroupedText {
    /// Glyph paths in draw order.
    pub glyphs: std::sync::Arc<[TextPath]>,
    /// One range per authored `@name{...}` term, indexing into [`Self::glyphs`].
    pub ranges: std::sync::Arc<[std::ops::Range<usize>]>,
    /// Explicit term names, index-aligned with [`Self::ranges`].
    pub names: std::sync::Arc<[String]>,
    /// Font ascent in scene units.
    pub ascent: f32,
    /// Font descent in scene units.
    pub descent: f32,
    /// Baseline offset from center.
    pub baseline_offset: f32,
    /// Half size `[w/2, h/2]` as returned by [`measure_text_paths`].
    pub half_size: [f32; 2],
}

/// Cache across `Timeline` rebuilds: unchanged GUI text costs a lookup.
type TextCompileCache = std::collections::HashMap<TextCacheKey, std::sync::Arc<CachedText>>;

#[cfg(not(test))]
fn compile_cache() -> &'static std::sync::Mutex<TextCompileCache> {
    use std::sync::OnceLock;
    static CACHE: OnceLock<std::sync::Mutex<TextCompileCache>> = OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(TextCompileCache::new()))
}

/// Access the shared memo, recovering after lock poisoning.
#[cfg(not(test))]
fn with_compile_cache<R>(f: impl FnOnce(&mut TextCompileCache) -> R) -> R {
    let mut cache = compile_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    f(&mut cache)
}

#[cfg(test)]
thread_local! {
    static TEST_COMPILE_CACHE: std::cell::RefCell<TextCompileCache> =
        std::cell::RefCell::new(TextCompileCache::new());
}

#[cfg(test)]
fn with_compile_cache<R>(f: impl FnOnce(&mut TextCompileCache) -> R) -> R {
    TEST_COMPILE_CACHE.with(|cache| f(&mut cache.borrow_mut()))
}

type GroupedTextCache = std::collections::HashMap<TextCacheKey, std::sync::Arc<CachedGroupedText>>;

#[cfg(not(test))]
fn grouped_compile_cache() -> &'static std::sync::Mutex<GroupedTextCache> {
    use std::sync::OnceLock;
    static CACHE: OnceLock<std::sync::Mutex<GroupedTextCache>> = OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(GroupedTextCache::new()))
}

#[cfg(not(test))]
fn with_grouped_cache<R>(f: impl FnOnce(&mut GroupedTextCache) -> R) -> R {
    let mut cache = grouped_compile_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    f(&mut cache)
}

#[cfg(test)]
thread_local! {
    static TEST_GROUPED_CACHE: std::cell::RefCell<GroupedTextCache> =
        std::cell::RefCell::new(GroupedTextCache::new());
}

#[cfg(test)]
fn with_grouped_cache<R>(f: impl FnOnce(&mut GroupedTextCache) -> R) -> R {
    TEST_GROUPED_CACHE.with(|cache| f(&mut cache.borrow_mut()))
}

const TEXT_COMPILE_CACHE_CAP: usize = 1000;

fn evict_text_compile_cache<K, V>(cache: &mut std::collections::HashMap<K, V>)
where
    K: Clone + Eq + std::hash::Hash,
{
    if cache.len() > TEXT_COMPILE_CACHE_CAP {
        let to_remove: Vec<_> = cache.keys().take(cache.len() / 2).cloned().collect();
        for k in to_remove {
            cache.remove(&k);
        }
    }
}

/// Drop memoized text and grouped math compilations.
pub fn clear_text_compile_cache() {
    with_compile_cache(|cache| cache.clear());
    with_grouped_cache(|cache| cache.clear());
}

/// Number of memoized text compilations (for tests and diagnostics).
pub fn text_compile_cache_len() -> usize {
    with_compile_cache(|cache| cache.len())
}

/// Number of memoized grouped math compilations (for tests and diagnostics).
pub fn grouped_text_compile_cache_len() -> usize {
    with_grouped_cache(|cache| cache.len())
}

fn lookup_cached_text(key: &TextCacheKey) -> Option<std::sync::Arc<CachedText>> {
    with_compile_cache(|cache| cache.get(key).cloned())
}

fn compile_uncached(
    request: &TextCompileRequest<'_>,
    font_ctx: &FontContext,
) -> Result<CompiledText, RenderError> {
    match request.kind {
        TextKind::Code => compile_code_fast(request, font_ctx),
        TextKind::Math => compile_math(request, font_ctx),
        TextKind::Text => {
            let style = &request.style;
            let color = [1.0, 1.0, 1.0, 1.0];
            if request.max_width > 0.0
                || request.max_lines.is_some()
                || request.content.contains('\n')
            {
                compile_text_fast_wrapped(
                    request.content,
                    style.font_family,
                    style.font_weight,
                    style.font_style,
                    style.font_size,
                    style.line_height,
                    color,
                    style.letter_spacing,
                    style.word_spacing,
                    font_ctx,
                    request.max_width,
                    request.max_lines,
                    request.text_align,
                    request.overflow,
                )
            } else {
                compile_text_fast(
                    request.content,
                    style.font_family,
                    style.font_weight,
                    style.font_style,
                    style.font_size,
                    color,
                    style.letter_spacing,
                    style.word_spacing,
                    font_ctx,
                )
            }
        },
    }
}

fn store_cached_text(key: TextCacheKey, compiled: CompiledText) -> std::sync::Arc<CachedText> {
    let half_size = measure_text_paths(&compiled.glyphs);
    let entry = std::sync::Arc::new(CachedText {
        layout_metrics: compiled.layout_metrics,
        paths: compiled.glyphs.into(),
        ascent: compiled.ascent,
        descent: compiled.descent,
        baseline_offset: compiled.baseline_offset,
        half_size,
        hardware_layout: compiled.hardware_layout.map(std::sync::Arc::new),
        missing_glyphs: std::sync::OnceLock::new(),
    });

    with_compile_cache(|cache| {
        cache.insert(key, std::sync::Arc::clone(&entry));
        evict_text_compile_cache(cache);
    });
    entry
}

/// Memoize glyph paths and metrics for all text kinds (`Text`, `Code`, `Math`).
pub fn compile_text_cached(
    request: &TextCompileRequest<'_>,
    font_ctx: &FontContext,
) -> Result<std::sync::Arc<CachedText>, RenderError> {
    let key = request.cache_key(font_ctx);

    if let Some(hit) = lookup_cached_text(&key) {
        return Ok(hit);
    }

    let compiled = compile_uncached(request, font_ctx)?;
    Ok(store_cached_text(key, compiled))
}

/// Memoize AsciiMath compilations with `@name{...}` term ranges and metrics.
pub fn compile_math_grouped_cached(
    request: &TextCompileRequest<'_>,
    font_ctx: &FontContext,
) -> Result<std::sync::Arc<CachedGroupedText>, RenderError> {
    let key = request.cache_key(font_ctx);

    if let Some(hit) = with_grouped_cache(|cache| cache.get(&key).cloned()) {
        return Ok(hit);
    }

    let entry = std::sync::Arc::new(compile_math_grouped(request, font_ctx)?);
    with_grouped_cache(|cache| {
        cache.insert(key, std::sync::Arc::clone(&entry));
        evict_text_compile_cache(cache);
    });
    Ok(entry)
}

/// Runtime text compiler backed by the process-wide compile cache, so identical
/// inputs survive `Timeline` rebuilds.
#[derive(Clone)]
pub struct TextCompiler {
    /// Legacy switch retained for `config { text_fast_path }` compatibility.
    pub text_fast_path: bool,
    /// Role→RGBA palette for `Code` syntax highlighting, derived from the active
    /// colorscheme.
    pub highlight_palette: Option<HighlightPalette>,
}

impl Default for TextCompiler {
    fn default() -> Self {
        Self {
            text_fast_path: true,
            highlight_palette: None,
        }
    }
}

impl TextCompiler {
    /// Create a new text compiler.
    pub fn new() -> Self {
        Self::default()
    }

    /// Compile shared glyph paths through the cache.
    pub fn compile_request(
        &self,
        request: &TextCompileRequest<'_>,
        font_ctx: &FontContext,
    ) -> Result<std::sync::Arc<[TextPath]>, RenderError> {
        let cached = compile_text_cached(request, font_ctx)?;
        Ok(std::sync::Arc::clone(&cached.paths))
    }
}
