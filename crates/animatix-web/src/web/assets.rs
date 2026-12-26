//! Scene loading: source → built document, imported modules, fonts, and asset
//! resolution.

use std::sync::Arc;

use animatix::composition::BuildTarget;
use animatix::renderer::text::FontContext;
use animatix::timeline::assets::AssetCache;
use animatix::timeline::{BuildQuality, RuntimeInputs, SceneDimensions};
use wasm_bindgen::prelude::*;

use crate::host;
use crate::host::BuiltDocument;

use super::AmxPlayer;

#[wasm_bindgen]
impl AmxPlayer {
    /// Parse + build `source`, replacing the loaded document on success.
    ///
    /// Applies the variable overrides registered with [`AmxPlayer::set_vars`],
    /// the modules registered with [`AmxPlayer::add_module`], and the quality
    /// set with [`AmxPlayer::set_quality`].
    ///
    /// Returns a [`LoadResultDto`] as a JS object; on parse/build failure the
    /// previous document stays loaded for last-known-good rendering.
    pub fn load_source(&mut self, source: &str) -> Result<JsValue, JsError> {
        self.load_source_with_cache(source, None)
    }

    /// Replace the build-time overrides applied by later `load_source` calls.
    /// This is the Web equivalent of `--set NAME=VALUE`, used by the embed's
    /// `data-vars` and `setVars()`. Pass a plain JS object of scalars, e.g.
    /// `{ amp: 320, label: "Q3", mirrored: true }`, or null/undefined to clear.
    /// The caller sends the whole set (the embed merges edits).
    ///
    /// [`crate::host::vars`] renders the values as expressions; strings stay
    /// string literals. Invalid identifiers or expressions are diagnosed on
    /// the next load. Unrepresentable values (e.g. an array or NaN) are logged
    /// and skipped; the return value counts the accepted entries.
    /// Overrides persist across loads; reload the document to apply changes.
    pub fn set_vars(&mut self, vars: &JsValue) -> Result<u32, JsError> {
        let (defines, input_values) = js_var_overrides(vars)?;
        let count = defines.len() + input_values.len();
        self.vars = defines;
        self.input_values = input_values;
        Ok(u32::try_from(count).unwrap_or(u32::MAX))
    }

    /// Replace the current single scene's live scalar inputs. All entries
    /// must match `config.runtime_inputs`; failure keeps the previous snapshot.
    /// The next render resolves them through the normal frame environment.
    pub fn set_inputs(&mut self, inputs: &JsValue) -> Result<(), JsError> {
        let target = self
            .target
            .as_ref()
            .ok_or_else(|| JsError::new("set_inputs requires a loaded scene"))?;
        let timeline = match target {
            BuildTarget::SingleScene(timeline) => timeline,
            BuildTarget::MultiScene(_) => {
                return Err(JsError::new(
                    "runtime inputs are unsupported for multi-scene documents",
                ));
            },
        };
        let values = js_runtime_input_values(inputs)?;
        let validated = timeline
            .validate_runtime_inputs(&values)
            .map_err(|error| JsError::new(&error.to_string()))?;
        self.runtime_inputs = validated;
        self.render_generation = self.render_generation.wrapping_add(1);
        Ok(())
    }

    /// Remove all live scalar-input overrides for the current single scene.
    /// The next frame then sees `always` assignments and variable tracks again.
    pub fn clear_inputs(&mut self) -> Result<(), JsError> {
        let target = self
            .target
            .as_ref()
            .ok_or_else(|| JsError::new("clear_inputs requires a loaded scene"))?;
        if matches!(target, BuildTarget::MultiScene(_)) {
            return Err(JsError::new("runtime inputs are unsupported for multi-scene documents"));
        }
        self.runtime_inputs = RuntimeInputs::default();
        self.render_generation = self.render_generation.wrapping_add(1);
        Ok(())
    }

    /// Read the expression text stored by [`AmxPlayer::set_vars`] as an array
    /// of `{ name, value }` ([`crate::dto::VarOverrideDto`]). Like
    /// [`AmxPlayer::render_scale`], this reads player state without changing it.
    pub fn vars(&self) -> Result<JsValue, JsError> {
        let rendered: Vec<crate::dto::VarOverrideDto> = self
            .vars
            .iter()
            .map(|(name, value)| crate::dto::VarOverrideDto {
                name: name.clone(),
                value: value.clone(),
            })
            .collect();
        serde_wasm_bindgen::to_value(&rendered)
            .map_err(|e| JsError::new(&format!("failed to serialize var overrides: {e}")))
    }

    /// Register a TTF/OTF for later `load_source` calls. Its name table
    /// supplies `font_family`; reload after changing fonts because scene text
    /// is compiled at build time. Bundled Open Sans remains the default.
    pub fn add_font(&mut self, bytes: &[u8]) {
        self.fonts.push(bytes.to_vec());
        self.font_context = None;
    }

    /// Register module source for later `load_source` calls. Use the resolved
    /// path reported in `missing_imports` (relative to the importing file and
    /// normalized). Modules persist across loads; registering a path again
    /// replaces its text.
    pub fn add_module(&mut self, path: String, source: String) {
        if let Some(existing) = self.modules.iter_mut().find(|(p, _)| *p == path) {
            existing.1 = source;
        } else {
            self.modules.push((path, source));
        }
    }

    /// Set build quality for later `load_source` calls: "draft" (default GUI
    /// edit preview), "preview" (scrubbing), or "production" (desktop export).
    /// The plot sampling tolerance changes at build time; reload to apply it.
    pub fn set_quality(&mut self, quality: &str) -> Result<(), JsError> {
        self.quality = match quality.to_ascii_lowercase().as_str() {
            "draft" => BuildQuality::Draft,
            "preview" => BuildQuality::Preview,
            "production" => BuildQuality::Production,
            other => {
                return Err(JsError::new(&format!(
                    "unknown quality '{other}': expected draft, preview, or production"
                )));
            },
        };
        Ok(())
    }

    /// Asset URLs referenced by `Image`/`Svg` actors through a literal `url`
    /// property, at any statement or container depth, in declaration order and
    /// deduplicated. Dynamic assignments (`icon.url = expr`) are not listed.
    pub fn list_asset_urls(&mut self, source: &str) -> Result<JsValue, JsError> {
        let urls = crate::asset_urls::collect_asset_urls_from_source(source);
        serde_wasm_bindgen::to_value(&urls)
            .map_err(|e| JsError::new(&format!("failed to serialize asset urls: {e}")))
    }

    /// Parse + build `source` with pre-fetched asset bytes, replacing the
    /// loaded document on success. `urls`/`payloads` are parallel arrays: an
    /// `.svg` payload is the file's text, anything else its encoded bytes.
    ///
    /// A missing or undecodable asset is reported when the scene is built —
    /// the same `MediaLoadFailure` a desktop build produces.
    pub fn load_source_with_assets(
        &mut self,
        source: &str,
        urls: Vec<JsValue>,
        payloads: Vec<JsValue>,
    ) -> Result<JsValue, JsError> {
        if urls.len() != payloads.len() {
            return Err(JsError::new(
                "load_source_with_assets: urls and payloads must have the same length",
            ));
        }
        let mut cache = AssetCache::new();
        for (url, payload) in urls.into_iter().zip(payloads) {
            let Some(url) = url.as_string() else {
                return Err(JsError::new("load_source_with_assets: asset URLs must be strings"));
            };
            if payload.is_string() {
                super::prepared::insert_svg(&mut cache, &url, &payload)?;
            } else if payload.dyn_ref::<js_sys::Uint8Array>().is_some() {
                super::prepared::insert_image(&mut cache, &url, &payload)?;
            } else {
                return Err(JsError::new(&format!(
                    "load_source_with_assets: payload for '{url}' must be a string or Uint8Array"
                )));
            }
        }
        self.load_source_with_cache(source, Some(Arc::new(cache)))
    }

    fn load_source_with_cache(
        &mut self,
        source: &str,
        assets: Option<Arc<AssetCache>>,
    ) -> Result<JsValue, JsError> {
        let font_context = if let Some(context) = &self.font_context {
            context.clone()
        } else {
            let mut context = FontContext::new();
            context.load_fonts(self.fonts.iter().cloned());
            self.font_context = Some(context.clone());
            context
        };
        let modules: Vec<(std::path::PathBuf, String)> = self
            .modules
            .iter()
            .map(|(path, text)| (std::path::PathBuf::from(path), text.clone()))
            .collect();
        let built = host::build_document_with_inputs_and_cache(
            source,
            &modules,
            Arc::new(font_context),
            self.quality,
            assets,
            &self.vars,
            &self.input_values,
            Some(Arc::clone(&self.evolve_bake_cache)),
        );
        self.install_built(built, Default::default())
    }

    pub(super) fn install_built(
        &mut self,
        built: BuiltDocument,
        videos: super::video::VideoFrames,
    ) -> Result<JsValue, JsError> {
        let BuiltDocument { target, result } = built;

        if let Some(target) = target {
            self.dims = SceneDimensions {
                width: result.width,
                height: result.height,
            };
            self.duration_s = result.duration_s;
            // A rebuild can reset the timeline epoch and keep the playhead;
            // invalidate dedup because the document content may have changed.
            self.runtime_inputs = RuntimeInputs::default();
            self.render_generation = self.render_generation.wrapping_add(1);
            self.dedup.invalidate();
            crate::presentation::recycle_on_reload(&target, &mut self.presented_scene);
            self.frame_diagnostics.clear();
            self.target = Some(target);
            self.videos = videos;
            self.prepared_video_time = None;
        }

        serde_wasm_bindgen::to_value(&result)
            .map_err(|e| JsError::new(&format!("failed to serialize build result: {e}")))
    }
}

/// Render a JS object of `name -> number|string|boolean` into the engine's
/// `(name, expression text)` pairs. `null`/`undefined` is the empty set; any
/// other non-object is a caller error rather than a value to drop.
pub(super) type JsVarOverrides = (
    Vec<(String, String)>,
    std::collections::BTreeMap<String, animatix::timeline::Value>,
);

pub(super) fn js_var_overrides(vars: &JsValue) -> Result<JsVarOverrides, JsError> {
    if vars.is_null() || vars.is_undefined() || js_sys::Array::is_array(vars) {
        if js_sys::Array::is_array(vars) {
            return Err(JsError::new(
                "set_vars expects an object of name -> value (or null to clear)",
            ));
        }
        return Ok((Vec::new(), std::collections::BTreeMap::new()));
    }
    let Some(object) = vars.dyn_ref::<js_sys::Object>() else {
        return Err(JsError::new("set_vars expects an object of name -> value (or null to clear)"));
    };
    let mut defines = Vec::new();
    let mut input_values = std::collections::BTreeMap::new();
    for entry in js_sys::Object::entries(object).iter() {
        let Some(pair) = entry.dyn_ref::<js_sys::Array>() else {
            return Err(JsError::new("set_vars: expected key/value entries from Object.entries"));
        };
        let value = pair.get(1);
        let Some(name) = pair.get(0).as_string() else {
            return Err(JsError::new("set_vars: variable names must be strings"));
        };
        if value.is_function()
            || value.is_symbol()
            || value.is_bigint()
            || value.is_undefined()
            || value.is_null()
        {
            return Err(JsError::new(&format!(
                "var '{name}': {} cannot override a build-time variable",
                js_kind(&value)
            )));
        }
        if let Some(text) = value.as_string()
            && host::vars::string_expr(&text).is_none()
        {
            input_values.insert(name, animatix::timeline::Value::Str(text));
            continue;
        }
        if value.is_object() {
            let parsed = js_structured_to_amx_value(&name, &value, 0)?;
            input_values.insert(name, parsed);
            continue;
        }
        defines.push(var_define(&name, &value)?);
    }
    Ok((defines, input_values))
}

/// Parse the page's full runtime input snapshot without dropping entries.
/// Numeric finiteness and the document whitelist are checked by the engine's
/// `Timeline::validate_runtime_inputs` method after this conversion.
fn js_runtime_input_values(
    inputs: &JsValue,
) -> Result<std::collections::BTreeMap<String, f64>, JsError> {
    if inputs.is_null()
        || inputs.is_undefined()
        || js_sys::Array::is_array(inputs)
        || inputs.dyn_ref::<js_sys::Object>().is_none()
    {
        return Err(JsError::new("set_inputs expects an object of name -> finite number"));
    }
    serde_wasm_bindgen::from_value(inputs.clone())
        .map_err(|error| JsError::new(&format!("set_inputs expects numeric values: {error}")))
}

/// Convert a JS value to literal text, rejecting unrepresentable values
/// instead of silently dropping overrides.
fn var_define(name: &str, value: &JsValue) -> Result<(String, String), JsError> {
    let text = if let Some(number) = value.as_f64() {
        host::vars::number_expr(number).ok_or_else(|| {
            JsError::new(&format!("var '{name}': {number} has no Animatix number literal"))
        })?
    } else if let Some(text) = value.as_string() {
        if name == "appearance" && matches!(text.as_str(), "dark" | "light" | "auto") {
            text
        } else {
            host::vars::string_expr(&text).ok_or_else(|| {
                JsError::new(&format!(
                    "var '{name}': {text:?} cannot be written as an Animatix string literal (contains a control character, a backslash, or both quote kinds)"
                ))
            })?
        }
    } else if let Some(flag) = value.as_bool() {
        flag.to_string()
    } else {
        return Err(JsError::new(&format!(
            "var '{name}': {} cannot override a build-time variable; expected a number, string, or boolean",
            js_kind(value)
        )));
    };
    Ok((name.to_string(), text))
}

/// Type name for diagnostics. `JSON::stringify` can throw on cyclic values.
fn js_kind(value: &JsValue) -> &'static str {
    if value.is_null() {
        "`null`"
    } else if value.is_undefined() {
        "`undefined`"
    } else if value.is_function() {
        "a function"
    } else if value.is_symbol() {
        "a symbol"
    } else if value.is_bigint() {
        "a BigInt"
    } else if value.is_object() {
        "an object or array"
    } else {
        "a value of an unsupported type"
    }
}

fn js_structured_to_amx_value(
    name: &str,
    value: &JsValue,
    depth: usize,
) -> Result<animatix::timeline::Value, JsError> {
    use animatix::timeline::Value;
    if depth > 32 {
        return Err(JsError::new(&format!(
            "var '{name}': structured value exceeds maximum nesting depth"
        )));
    }
    if value.is_null() {
        return Ok(Value::Null);
    }
    if let Some(flag) = value.as_bool() {
        return Ok(Value::Bool(flag));
    }
    if let Some(num) = value.as_f64() {
        if !num.is_finite() {
            return Err(JsError::new(&format!("var '{name}': non-finite number {num}")));
        }
        return Ok(Value::Num(num));
    }
    if let Some(s) = value.as_string() {
        return Ok(Value::Str(s));
    }
    if js_sys::Array::is_array(value) {
        let arr = js_sys::Array::from(value);
        let mut out = Vec::with_capacity(arr.length() as usize);
        for item in arr.iter() {
            out.push(js_structured_to_amx_value(name, &item, depth + 1)?);
        }
        return Ok(Value::List(out.into()));
    }
    if let Some(obj) = value.dyn_ref::<js_sys::Object>()
        && !value.is_function()
    {
        let mut fields = std::collections::HashMap::new();
        for entry in js_sys::Object::entries(obj).iter() {
            let Some(pair) = entry.dyn_ref::<js_sys::Array>() else {
                return Err(JsError::new(&format!("var '{name}': invalid object entry")));
            };
            let Some(k) = pair.get(0).as_string() else {
                return Err(JsError::new(&format!("var '{name}': object keys must be strings")));
            };
            fields.insert(k, js_structured_to_amx_value(name, &pair.get(1), depth + 1)?);
        }
        return Ok(Value::Object("Object".to_string(), std::sync::Arc::new(fields)));
    }
    Err(JsError::new(&format!(
        "var '{name}': {} is not supported inside a structured input",
        js_kind(value)
    )))
}
