//! Machine-readable sampled text and numeric content extraction for audit facts.

use animatix::timeline::{ActorField, EntityId, PropertyValue, Timeline};

/// Evaluated text and numeric content for one actor at a sampled timestamp.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ActorContentFact {
    /// Evaluated text content (from `text_content`, `Counter` formatting, or `label`).
    pub text: Option<String>,
    /// Evaluated numeric value (e.g. `Counter.value` or numeric `value` track).
    pub numeric_value: Option<f64>,
    /// Formatted display string for `Counter` actors.
    pub formatted_value: Option<String>,
}

impl ActorContentFact {
    pub(crate) fn is_empty(&self) -> bool {
        self.text.is_none() && self.numeric_value.is_none() && self.formatted_value.is_none()
    }

    pub(crate) fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "text": self.text,
            "numeric_value": self.numeric_value,
            "formatted_value": self.formatted_value,
        })
    }
}

/// Extract machine-readable text/numeric content for `id` at `time_ms`.
pub(crate) fn extract_actor_content(
    timeline: &Timeline,
    id: EntityId,
    time_ms: u64,
) -> Option<ActorContentFact> {
    let world = timeline.world();
    let mut fact = ActorContentFact::default();

    if let Some(text_tracks) = world.text(id) {
        if let Some(track) = &text_tracks.text_content {
            let evaluated = track.evaluate(time_ms);
            if !evaluated.is_empty() {
                fact.text = Some(evaluated);
            }
        }
        if let Some(counter) = &text_tracks.counter_data {
            let value = read_numeric_property(world, id, "value", time_ms)
                .unwrap_or(f64::from(counter.initial_value));
            let formatted = format_counter_value(
                value,
                counter.decimals,
                counter.use_comma,
                &counter.prefix_text,
                &counter.suffix_text,
            );
            fact.numeric_value = Some(value);
            fact.formatted_value = Some(formatted.clone());
            if fact.text.is_none() {
                fact.text = Some(formatted);
            }
        }
    }

    if fact.numeric_value.is_none() {
        fact.numeric_value = read_numeric_property(world, id, "value", time_ms);
    }

    if fact.text.is_none()
        && let Some(PropertyValue::String(label)) =
            world.read_property_value(id, ActorField::Tagged("label"), time_ms)
        && !label.is_empty()
    {
        fact.text = Some(label);
    }

    (!fact.is_empty()).then_some(fact)
}

fn read_numeric_property(
    world: &animatix::timeline::World,
    id: EntityId,
    name: &'static str,
    time_ms: u64,
) -> Option<f64> {
    match world.read_property_value(id, ActorField::Tagged(name), time_ms)? {
        PropertyValue::F32(v) if v.is_finite() => Some(f64::from(v)),
        PropertyValue::U32(v) => Some(f64::from(v)),
        _ => None,
    }
}

/// Format a counter numeric value using the same decimal/comma/affix settings as `Counter`.
pub(crate) fn format_counter_value(
    value: f64,
    decimals: u32,
    use_comma: bool,
    prefix: &str,
    suffix: &str,
) -> String {
    let negative = value < 0.0;
    let abs_val = value.abs();
    let scale = 10_f64.powi(decimals as i32);
    let rounded = (abs_val * scale).round();
    let int_part = (rounded / scale).floor() as u64;
    let frac_part = (rounded - (int_part as f64) * scale).round() as u64;

    let int_digits = int_part.to_string();
    let int_formatted = if use_comma {
        insert_thousands_commas(&int_digits)
    } else {
        int_digits
    };

    let sign = if negative { "-" } else { "" };
    if decimals > 0 {
        format!(
            "{prefix}{sign}{int_formatted}.{:0width$}{suffix}",
            frac_part,
            width = decimals as usize
        )
    } else {
        format!("{prefix}{sign}{int_formatted}{suffix}")
    }
}

fn insert_thousands_commas(digits: &str) -> String {
    let bytes = digits.as_bytes();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (idx, &b) in bytes.iter().enumerate() {
        let remaining = bytes.len() - idx;
        if idx > 0 && remaining.is_multiple_of(3) {
            out.push(',');
        }
        out.push(b as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_counter_values_with_commas_decimals_and_affixes() {
        assert_eq!(format_counter_value(1234.5, 2, true, "$", " USD"), "$1,234.50 USD");
        assert_eq!(format_counter_value(-42.0, 0, false, "", "%"), "-42%");
        assert_eq!(format_counter_value(1000000.0, 0, true, "", ""), "1,000,000");
    }

    #[test]
    fn extracts_text_and_counter_content_from_timeline() {
        let source = concat!(
            "#0s\n",
            "title: Text(\"Hello World\"), at: (100, 100)\n",
            "score: Counter, value: 42, decimals: 1, prefix: \"$\", at: (200, 100)\n",
            "#1s\n",
            "score.value = 100 [1s]\n",
        );
        let (ast, errors) = animatix_syntax::parser::parse_source(source);
        assert!(errors.is_empty(), "parse errors: {errors:?}");
        let report = animatix::timeline::Timeline::build_with_diagnostics(
            &ast.expect("ast"),
            &std::collections::HashMap::new(),
        );
        let timeline = report.output;
        let title_id = timeline.world().get_id("title").expect("title id");
        let title_content = extract_actor_content(&timeline, title_id, 0).expect("title content");
        assert_eq!(title_content.text.as_deref(), Some("Hello World"));

        let score_id = timeline.world().get_id("score").expect("score id");
        let start_content = extract_actor_content(&timeline, score_id, 0).expect("score start");
        assert_eq!(start_content.numeric_value, Some(42.0));
        assert_eq!(start_content.formatted_value.as_deref(), Some("$42.0"));

        let end_content = extract_actor_content(&timeline, score_id, 2000).expect("score end");
        assert_eq!(end_content.numeric_value, Some(100.0));
        assert_eq!(end_content.formatted_value.as_deref(), Some("$100.0"));
    }
}
