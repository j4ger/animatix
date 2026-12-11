// ── Serde helpers (theme-json feature) ────────────────────────────────

#[cfg(feature = "theme-json")]
pub(crate) fn parse_color(text: &str) -> Result<egui::Color32, String> {
    let trimmed = text.trim();
    if let Some(rest) = trimmed.strip_prefix("rgba(") {
        let inner =
            rest.strip_suffix(')').ok_or_else(|| format!("malformed rgba color {text:?}"))?;
        let parts: Vec<&str> = inner.split(',').collect();
        if parts.len() != 4 {
            return Err(format!("rgba color {text:?} must have 4 components"));
        }
        let r = parse_u8_channel(parts[0], text)?;
        let g = parse_u8_channel(parts[1], text)?;
        let b = parse_u8_channel(parts[2], text)?;
        let a_str = parts[3].trim();
        let a = a_str.parse::<f32>().map_err(|_| format!("invalid alpha in color {text:?}"))?;
        if !a.is_finite() || !(0.0..=1.0).contains(&a) {
            return Err(format!("alpha out of range 0.0..=1.0 in color {text:?}"));
        }
        let alpha_u8 = (a * 255.0).round().clamp(0.0, 255.0) as u8;
        return Ok(egui::Color32::from_rgba_unmultiplied(r, g, b, alpha_u8));
    }
    if let Some(rest) = trimmed.strip_prefix("rgb(") {
        let inner =
            rest.strip_suffix(')').ok_or_else(|| format!("malformed rgb color {text:?}"))?;
        let parts: Vec<&str> = inner.split(',').collect();
        if parts.len() != 3 {
            return Err(format!("rgb color {text:?} must have 3 components"));
        }
        let r = parse_u8_channel(parts[0], text)?;
        let g = parse_u8_channel(parts[1], text)?;
        let b = parse_u8_channel(parts[2], text)?;
        return Ok(egui::Color32::from_rgb(r, g, b));
    }
    egui::Color32::from_hex(trimmed).map_err(|e| format!("invalid color {text:?}: {e:?}"))
}

#[cfg(feature = "theme-json")]
fn parse_u8_channel(raw: &str, full_text: &str) -> Result<u8, String> {
    let s = raw.trim();
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("invalid RGB channel {raw:?} in color {full_text:?}"));
    }
    s.parse::<u8>()
        .map_err(|_| format!("RGB channel out of range 0..=255 in color {full_text:?}"))
}

#[cfg(feature = "theme-json")]
pub(crate) mod serde_color32 {
    use egui::Color32;
    use serde::{Deserialize, Deserializer, Serializer};

    /// Serialize colors as hex strings (`#rrggbb` or `#rrggbbaa`).
    pub fn serialize<S: Serializer>(color: &Color32, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&color.to_hex())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Color32, D::Error> {
        let text = String::deserialize(deserializer)?;
        super::parse_color(&text).map_err(serde::de::Error::custom)
    }
}

#[cfg(feature = "theme-json")]
pub(crate) mod serde_shadow {
    use egui::Shadow;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use serde_json::Value;

    pub fn serialize<S: Serializer>(shadow: &Shadow, serializer: S) -> Result<S::Ok, S::Error> {
        let value = serde_json::json!({
            "offset": shadow.offset,
            "blur": shadow.blur,
            "spread": shadow.spread,
            "color": shadow.color.to_hex(),
        });
        value.serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Shadow, D::Error> {
        let value = Value::deserialize(deserializer)?;
        let offset = value
            .get("offset")
            .and_then(Value::as_array)
            .filter(|items| items.len() == 2)
            .and_then(|items| Some([as_i8(&items[0])?, as_i8(&items[1])?]))
            .ok_or_else(|| serde::de::Error::custom("shadow offset must be [x, y]"))?;
        let blur = value.get("blur").and_then(Value::as_u64).and_then(|v| u8::try_from(v).ok());
        let spread = value.get("spread").and_then(Value::as_u64).and_then(|v| u8::try_from(v).ok());
        let color_text = value
            .get("color")
            .and_then(Value::as_str)
            .ok_or_else(|| serde::de::Error::custom("shadow color must be a color string"))?;
        let color = super::parse_color(color_text).map_err(serde::de::Error::custom)?;
        Ok(Shadow {
            offset,
            blur: blur.ok_or_else(|| serde::de::Error::custom("shadow blur must be a u8"))?,
            spread: spread.ok_or_else(|| serde::de::Error::custom("shadow spread must be a u8"))?,
            color,
        })
    }

    fn as_i8(value: &Value) -> Option<i8> {
        value.as_i64().and_then(|v| i8::try_from(v).ok())
    }
}
