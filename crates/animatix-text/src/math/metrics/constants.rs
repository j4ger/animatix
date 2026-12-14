//! Normalized OpenType `MATH` table constants in `em` units.

/// Normalized OpenType `MATH` table constants in `em` units.
#[derive(Debug, Clone)]
pub(crate) struct MathMetrics {
    pub axis_height: f64,
    pub fraction_rule_thickness: f64,
    pub fraction_num_shift_up: f64,
    pub fraction_num_display_shift_up: f64,
    pub fraction_den_shift_down: f64,
    pub fraction_den_display_shift_down: f64,
    pub fraction_num_gap_min: f64,
    pub fraction_num_display_gap_min: f64,
    pub fraction_den_gap_min: f64,
    pub fraction_den_display_gap_min: f64,
    pub stack_top_shift_up: f64,
    pub stack_top_display_shift_up: f64,
    pub stack_bottom_shift_down: f64,
    pub stack_bottom_display_shift_down: f64,
    pub stack_gap_min: f64,
    pub stack_display_gap_min: f64,
    pub script_percent_scale_down: f64,
    pub script_script_percent_scale_down: f64,
    pub superscript_shift_up: f64,
    pub superscript_shift_up_cramped: f64,
    pub subscript_shift_down: f64,
    pub sub_superscript_gap_min: f64,
    pub superscript_bottom_min: f64,
    pub superscript_bottom_max_with_subscript: f64,
    pub superscript_baseline_drop_max: f64,
    pub subscript_top_max: f64,
    pub subscript_baseline_drop_min: f64,
    pub space_after_script: f64,
    pub upper_limit_gap_min: f64,
    pub upper_limit_baseline_rise_min: f64,
    pub lower_limit_gap_min: f64,
    pub lower_limit_baseline_drop_min: f64,
    pub display_operator_min_height: f64,
    pub radical_rule_thickness: f64,
    pub radical_vertical_gap: f64,
    pub radical_display_vertical_gap: f64,
    pub radical_extra_ascender: f64,
    pub radical_kern_before_degree: f64,
    pub radical_kern_after_degree: f64,
    pub radical_degree_bottom_raise_percent: f64,
    pub overbar_vertical_gap: f64,
    pub overbar_rule_thickness: f64,
    pub overbar_extra_ascender: f64,
    pub underbar_vertical_gap: f64,
    pub underbar_rule_thickness: f64,
    pub underbar_extra_descender: f64,
    pub accent_base_height: f64,
    pub flattened_accent_base_height: f64,
    pub min_connector_overlap: f64,
}

impl Default for MathMetrics {
    fn default() -> Self {
        Self {
            axis_height: 0.25,
            fraction_rule_thickness: 0.05,
            fraction_num_shift_up: 0.45,
            fraction_num_display_shift_up: 0.68,
            fraction_den_shift_down: 0.38,
            fraction_den_display_shift_down: 0.65,
            fraction_num_gap_min: 0.06,
            fraction_num_display_gap_min: 0.15,
            fraction_den_gap_min: 0.06,
            fraction_den_display_gap_min: 0.15,
            stack_top_shift_up: 0.45,
            stack_top_display_shift_up: 0.58,
            stack_bottom_shift_down: 0.48,
            stack_bottom_display_shift_down: 0.70,
            stack_gap_min: 0.20,
            stack_display_gap_min: 0.50,
            script_percent_scale_down: 0.70,
            script_script_percent_scale_down: 0.55,
            superscript_shift_up: 0.40,
            superscript_shift_up_cramped: 0.27,
            subscript_shift_down: 0.35,
            sub_superscript_gap_min: 0.20,
            superscript_bottom_min: 0.13,
            superscript_bottom_max_with_subscript: 0.52,
            superscript_baseline_drop_max: 0.36,
            subscript_top_max: 0.52,
            subscript_baseline_drop_min: 0.25,
            space_after_script: 0.04,
            upper_limit_gap_min: 0.15,
            upper_limit_baseline_rise_min: 0.15,
            lower_limit_gap_min: 0.15,
            lower_limit_baseline_drop_min: 0.60,
            display_operator_min_height: 1.25,
            radical_rule_thickness: 0.05,
            radical_vertical_gap: 0.09,
            radical_display_vertical_gap: 0.14,
            radical_extra_ascender: 0.07,
            radical_kern_before_degree: 0.25,
            radical_kern_after_degree: -0.40,
            radical_degree_bottom_raise_percent: 0.60,
            overbar_vertical_gap: 0.15,
            overbar_rule_thickness: 0.06,
            overbar_extra_ascender: 0.05,
            underbar_vertical_gap: 0.15,
            underbar_rule_thickness: 0.06,
            underbar_extra_descender: 0.05,
            accent_base_height: 0.52,
            flattened_accent_base_height: 0.68,
            min_connector_overlap: 0.02,
        }
    }
}

impl MathMetrics {
    /// Extract OpenType `MATH` constants normalized by `units_per_em`, falling
    /// back to canonical defaults when the table or individual fields are absent.
    pub fn from_face(face: &ttf_parser::Face<'_>) -> Self {
        let mut m = Self::default();
        let Some(math) = face.tables().math else {
            return m;
        };
        let upm = f64::from(face.units_per_em().max(1));
        if let Some(variants) = math.variants {
            let ov = f64::from(variants.min_connector_overlap) / upm;
            if ov > 0.0 {
                m.min_connector_overlap = ov;
            }
        }
        let Some(c) = math.constants else {
            return m;
        };
        macro_rules! load_np {
            ($($dst:ident => $src:ident),* $(,)?) => {
                $(if c.$src().value > 0 { m.$dst = f64::from(c.$src().value) / upm; })*
            };
        }
        macro_rules! load_pct {
            ($($dst:ident => $src:ident),* $(,)?) => {
                $(if c.$src() > 0 { m.$dst = f64::from(c.$src()) / 100.0; })*
            };
        }

        load_np! {
            axis_height => axis_height,
            fraction_rule_thickness => fraction_rule_thickness,
            fraction_num_shift_up => fraction_numerator_shift_up,
            fraction_num_display_shift_up => fraction_numerator_display_style_shift_up,
            fraction_den_shift_down => fraction_denominator_shift_down,
            fraction_den_display_shift_down => fraction_denominator_display_style_shift_down,
            fraction_num_gap_min => fraction_numerator_gap_min,
            fraction_num_display_gap_min => fraction_num_display_style_gap_min,
            fraction_den_gap_min => fraction_denominator_gap_min,
            fraction_den_display_gap_min => fraction_denominator_display_style_gap_min,
            stack_top_shift_up => stack_top_shift_up,
            stack_top_display_shift_up => stack_top_display_style_shift_up,
            stack_bottom_shift_down => stack_bottom_shift_down,
            stack_bottom_display_shift_down => stack_bottom_display_style_shift_down,
            stack_gap_min => stack_gap_min,
            stack_display_gap_min => stack_display_style_gap_min,
            superscript_shift_up => superscript_shift_up,
            superscript_shift_up_cramped => superscript_shift_up_cramped,
            subscript_shift_down => subscript_shift_down,
            sub_superscript_gap_min => sub_superscript_gap_min,
            superscript_bottom_min => superscript_bottom_min,
            superscript_bottom_max_with_subscript => superscript_bottom_max_with_subscript,
            superscript_baseline_drop_max => superscript_baseline_drop_max,
            subscript_top_max => subscript_top_max,
            subscript_baseline_drop_min => subscript_baseline_drop_min,
            upper_limit_gap_min => upper_limit_gap_min,
            upper_limit_baseline_rise_min => upper_limit_baseline_rise_min,
            lower_limit_gap_min => lower_limit_gap_min,
            lower_limit_baseline_drop_min => lower_limit_baseline_drop_min,
            radical_rule_thickness => radical_rule_thickness,
            radical_vertical_gap => radical_vertical_gap,
            radical_display_vertical_gap => radical_display_style_vertical_gap,
            radical_extra_ascender => radical_extra_ascender,
            overbar_vertical_gap => overbar_vertical_gap,
            overbar_rule_thickness => overbar_rule_thickness,
            overbar_extra_ascender => overbar_extra_ascender,
            underbar_vertical_gap => underbar_vertical_gap,
            underbar_rule_thickness => underbar_rule_thickness,
            underbar_extra_descender => underbar_extra_descender,
            accent_base_height => accent_base_height,
            flattened_accent_base_height => flattened_accent_base_height,
        }
        load_pct! {
            script_percent_scale_down => script_percent_scale_down,
            script_script_percent_scale_down => script_script_percent_scale_down,
            radical_degree_bottom_raise_percent => radical_degree_bottom_raise_percent,
        }
        m.space_after_script = (f64::from(c.space_after_script().value) / upm).max(0.0);
        if c.display_operator_min_height() > 0 {
            m.display_operator_min_height = f64::from(c.display_operator_min_height()) / upm;
        }
        m.radical_kern_before_degree = f64::from(c.radical_kern_before_degree().value) / upm;
        m.radical_kern_after_degree = f64::from(c.radical_kern_after_degree().value) / upm;
        m
    }
}
