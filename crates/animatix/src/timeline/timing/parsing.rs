use super::stagger::default_easing_for;
use super::*;
use crate::diagnostics::DiagnosticPhase;

pub(crate) fn parse_timing_modifiers(
    modifiers: &[Modifier],
    host: ModifierHost,
    subject: Option<&str>,
    diagnostics: &mut Vec<Diagnostic>,
) -> ParsedTimingModifiers {
    let mut state = TimingModifierState::new();

    for modifier in modifiers {
        state.apply(modifier, host, subject, diagnostics);
    }

    // Role-appropriate default easing. See `default_easing_for`.
    if !state.saw_ease && state.parsed.duration_ms > 0.0 {
        state.parsed.easing = default_easing_for(host, subject);
    }
    state.parsed
}

/// Parse block-level timing defaults authored on a keyframe header (`#0.25s [1.75s, in_out]`).
pub(crate) fn parse_block_timing_modifiers(
    modifiers: &[Modifier],
    diagnostics: &mut Vec<Diagnostic>,
) -> BlockTimingDefaults {
    let parsed = parse_timing_modifiers(modifiers, ModifierHost::Keyframe, None, diagnostics);
    // A block header may omit the duration (statements may supply their own),
    // so only the structural hold/yoyo checks run against the authored span.
    let authored_duration = parsed.duration_authored.then_some(parsed.duration_ms);
    validate_yoyo_modifiers(&parsed, authored_duration, ModifierHost::Keyframe, diagnostics);
    BlockTimingDefaults {
        duration_ms: parsed.duration_authored.then_some(parsed.duration_ms),
        delay_ms: parsed.delay_authored.then_some(parsed.delay_ms),
        easing: parsed.ease_authored.then_some(parsed.easing),
        yoyo: parsed.yoyo,
        hold_ms: parsed.hold_ms,
        birth_entrance: parsed.birth_entrance,
        exit_verb: parsed.exit_verb,
        stagger_ms: parsed.stagger_ms,
    }
}

/// Parse statement modifiers and merge block-level and scene-level timing defaults.
///
/// Precedence: statement-level explicit modifier (including `[0s]`) > keyframe
/// block default > `config { ease }` > role default (`default_easing_for`).
pub(crate) fn resolve_timing_with_defaults(
    modifiers: &[Modifier],
    host: ModifierHost,
    subject: Option<&str>,
    explicit_easing: Option<Easing>,
    block_defaults: Option<BlockTimingDefaults>,
    scene_default_easing: Option<Easing>,
    diagnostics: &mut Vec<Diagnostic>,
) -> ParsedTimingModifiers {
    let mut parsed = parse_timing_modifiers(modifiers, host, subject, diagnostics);
    let inherit_decl_from_beat = matches!(
        host,
        ModifierHost::ActorDeclaration
            | ModifierHost::Text
            | ModifierHost::Math
            | ModifierHost::Code
    ) && block_defaults
        .is_some_and(BlockTimingDefaults::has_birth_scope)
        && parsed.birth_entrance != Some(BirthEntranceSpec::None);
    if (matches!(host, ModifierHost::Assignment | ModifierHost::Action) || inherit_decl_from_beat)
        && let Some(defaults) = block_defaults
    {
        if !parsed.duration_authored
            && let Some(duration_ms) = defaults.duration_ms
        {
            parsed.duration_ms = duration_ms;
            if inherit_decl_from_beat {
                parsed.duration_authored = true;
            }
        }
        if !parsed.delay_authored
            && let Some(delay_ms) = defaults.delay_ms
        {
            parsed.delay_ms = delay_ms;
        }
        if inherit_decl_from_beat {
            if parsed.birth_entrance.is_none() {
                parsed.birth_entrance = defaults.birth_entrance.or_else(|| {
                    (defaults.stagger_ms.is_some() || defaults.exit_verb.is_some())
                        .then_some(BirthEntranceSpec::Semantic)
                });
            }
            if parsed.exit_verb.is_none() {
                parsed.exit_verb = defaults.exit_verb;
            }
            if parsed.stagger_ms.is_none() {
                parsed.stagger_ms = defaults.stagger_ms;
            }
        }
    }
    // `yoyo`/`hold:` describe a round-trip property tween; they inherit from a
    // keyframe header only onto assignments, never onto actions or declarations.
    if host == ModifierHost::Assignment
        && let Some(defaults) = block_defaults
    {
        if !parsed.yoyo_authored {
            parsed.yoyo = defaults.yoyo;
        }
        if parsed.hold_ms.is_none() {
            parsed.hold_ms = defaults.hold_ms;
        }
    }
    validate_yoyo_modifiers(&parsed, Some(parsed.duration_ms), host, diagnostics);
    if let Some(easing) = explicit_easing {
        parsed.easing = easing;
        parsed.ease_authored = true;
    } else if !parsed.ease_authored && parsed.duration_ms > 0.0 {
        if let Some(easing) = block_defaults.and_then(|d| d.easing).or(scene_default_easing) {
            parsed.easing = easing;
            parsed.ease_authored = true;
        } else {
            parsed.easing = default_easing_for(host, subject);
        }
    }
    parsed
}

/// Validate the `yoyo`/`hold:` pairing once the duration is resolved.
///
/// `duration_ms` is the span the round trip runs over (statement duration plus
/// any inherited block duration); `None` means the duration is still unknown
/// (a keyframe header may omit it), so only the flag pairing is checked.
fn validate_yoyo_modifiers(
    parsed: &ParsedTimingModifiers,
    duration_ms: Option<f64>,
    host: ModifierHost,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if host == ModifierHost::Action && (parsed.yoyo || parsed.hold_ms.is_some()) {
        diagnostics.push(
            Diagnostic::error(
                DiagnosticCode::InvalidModifierValue,
                DiagnosticPhase::Build,
                "`yoyo` and `hold:` are only supported on continuously interpolatable property assignments and variable tracks; timeline calls do not support them.",
            )
            .with_subject("yoyo"),
        );
        return;
    }
    if let Some(hold_ms) = parsed.hold_ms {
        if !parsed.yoyo {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidModifierValue,
                    DiagnosticPhase::Build,
                    "`hold:` requires `yoyo` on the same statement; add `yoyo` or remove `hold:`.",
                )
                .with_subject("hold"),
            );
            return;
        }
        if let Some(duration_ms) = duration_ms
            && duration_ms > 0.0
            && hold_ms as f64 >= duration_ms
        {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidModifierValue,
                    DiagnosticPhase::Build,
                    format!(
                        "`hold:` ({hold_ms}ms) must be shorter than the yoyo duration ({duration_ms}ms); 0 <= hold < dur is required."
                    ),
                )
                .with_subject("hold"),
            );
        }
    }
    if parsed.yoyo
        && let Some(duration_ms) = duration_ms
        && duration_ms <= 0.0
    {
        diagnostics.push(
            Diagnostic::error(
                DiagnosticCode::InvalidModifierValue,
                DiagnosticPhase::Build,
                "`yoyo` requires a positive duration; the out and return legs need time to run.",
            )
            .with_subject("yoyo"),
        );
    }
}

/// Accumulated parse state for [`parse_timing_modifiers`]: the result being
/// built plus one saw-a-value flag per modifier family. The flags drive the
/// conflicting-modifier diagnostic. Holding them in a struct lets each
/// modifier family lower in its own helper.
struct TimingModifierState {
    parsed: ParsedTimingModifiers,
    saw_duration: bool,
    saw_delay: bool,
    saw_ease: bool,
    saw_strategy: bool,
    saw_path_arc: bool,
    saw_stretch: bool,
    saw_func_blend: bool,
}

impl TimingModifierState {
    fn new() -> Self {
        Self {
            parsed: ParsedTimingModifiers {
                duration_ms: 0.0,
                delay_ms: 0.0,
                duration_authored: false,
                delay_authored: false,
                easing: Easing::Linear,
                ease_authored: false,
                anticipate_ms: 0.0,
                morph_options: MorphOptions::default(),
                func_blend_mode: FuncBlendMode::Output,
                yoyo: false,
                yoyo_authored: false,
                hold_ms: None,
                birth_entrance: None,
                exit_verb: None,
                stagger_ms: None,
            },
            saw_duration: false,
            saw_delay: false,
            saw_ease: false,
            saw_strategy: false,
            saw_path_arc: false,
            saw_stretch: false,
            saw_func_blend: false,
        }
    }

    /// Lower one modifier by key. Key dispatch order, values and diagnostics
    /// are unchanged from the pre-split loop body.
    fn apply(
        &mut self,
        modifier: &Modifier,
        host: ModifierHost,
        subject: Option<&str>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        match modifier.name.as_deref() {
            Some("anchor" | "anchor_to" | "ramp" | "lead" | "lead_to" | "smooth")
                if subject == Some("camera.follow") => {},
            Some("padding" | "max_zoom" | "ramp" | "smooth") if subject == Some("camera.frame") => {
            },
            Some("delay") => self.apply_delay(modifier, host, subject, diagnostics),
            Some("anticipate") if host != ModifierHost::Keyframe => {
                self.apply_anticipate(modifier, host, subject, diagnostics)
            },
            Some("ease") => self.apply_ease(modifier, host, subject, diagnostics),
            Some("hold")
                if matches!(
                    host,
                    ModifierHost::Assignment | ModifierHost::Keyframe | ModifierHost::Action
                ) =>
            {
                self.apply_hold(modifier, host, subject, diagnostics)
            },
            Some("strategy") => self.apply_strategy(modifier, host, subject, diagnostics),
            Some("path_arc") => self.apply_path_arc(modifier, host, subject, diagnostics),
            Some("stretch") => self.apply_stretch(modifier, host, subject, diagnostics),
            Some("blend") if host == ModifierHost::Assignment => {
                self.apply_blend(modifier, host, subject, diagnostics)
            },
            Some("duration") => self.apply_duration(modifier, host, subject, diagnostics),
            Some("in")
                if matches!(
                    host,
                    ModifierHost::ActorDeclaration
                        | ModifierHost::Text
                        | ModifierHost::Math
                        | ModifierHost::Code
                        | ModifierHost::Keyframe
                ) =>
            {
                if let Some(spec) = parse_birth_entrance_expr(&modifier.value) {
                    self.parsed.birth_entrance = Some(spec);
                } else {
                    push_modifier_diagnostic(
                        diagnostics,
                        DiagnosticCode::InvalidModifierValue,
                        format!(
                            "Unsupported entrance verb {:?} on {}; expected settle_in, pop_in, grow_in, draw_in, reveal_in, wipe_in, fade_in, semantic, or none.",
                            modifier.value,
                            host.display_name()
                        ),
                        subject,
                    );
                }
            },
            Some("exit")
                if matches!(
                    host,
                    ModifierHost::ActorDeclaration
                        | ModifierHost::Text
                        | ModifierHost::Math
                        | ModifierHost::Code
                        | ModifierHost::Keyframe
                ) =>
            {
                if let Some(spec) = parse_exit_verb_expr(&modifier.value) {
                    self.parsed.exit_verb = Some(spec);
                } else {
                    push_modifier_diagnostic(
                        diagnostics,
                        DiagnosticCode::InvalidModifierValue,
                        format!(
                            "Unsupported exit verb {:?} on {}; expected fade_out, draw_out, wipe_out, reveal_out, shrink_out, or none.",
                            modifier.value,
                            host.display_name()
                        ),
                        subject,
                    );
                }
            },
            Some("stagger" | "each") if host == ModifierHost::Keyframe => {
                if let Some(ms) = duration_expr_to_ms(&modifier.value) {
                    self.parsed.stagger_ms = Some(ms.max(0.0));
                } else {
                    push_modifier_diagnostic(
                        diagnostics,
                        DiagnosticCode::InvalidModifierValue,
                        format!(
                            "Unsupported stagger value {:?} on {}; expected a duration like 0.15s or 150ms.",
                            modifier.value,
                            host.display_name()
                        ),
                        subject,
                    );
                }
            },
            // Action-specific effect modifiers are declared in
            // ActionSignature.modifiers and consumed by the action itself
            // (after this parser runs, validate_action_modifiers does the
            // signature check). The parser stays silent about them ONLY on
            // the Action host — on assignments/declarations/text these keys
            // have no vocabulary and would be silent no-ops, so they warn.
            Some(name)
                if (host == ModifierHost::Action && action_declares_modifier(subject, name))
                    || (name == "padding"
                        && subject.is_some_and(|s| {
                            s.ends_with(".focus") || s.ends_with(".focus_on")
                        })) => {},
            Some(name) => push_modifier_diagnostic(
                diagnostics,
                DiagnosticCode::UnsupportedModifierKey,
                format!(
                    "Unsupported modifier key '{name}' on {}; supported modifiers are duration shorthand, delay, and ease.",
                    host.display_name()
                ),
                subject,
            ),
            None => self.apply_bare_modifier(modifier, host, subject, diagnostics),
        }
    }

    /// `[delay: 120ms]`
    fn apply_delay(
        &mut self,
        modifier: &Modifier,
        host: ModifierHost,
        subject: Option<&str>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        if let Some(delay_ms) = duration_expr_to_ms(&modifier.value) {
            if self.saw_delay {
                push_conflicting_modifier_diagnostic(diagnostics, "delay", host, subject);
            }
            self.parsed.delay_ms = delay_ms;
            self.parsed.delay_authored = true;
            self.saw_delay = true;
        } else {
            let raw = match &modifier.value {
                Expr::Ident(raw) => format!("'{raw}'"),
                other => format!("{other:?}"),
            };
            push_modifier_diagnostic(
                diagnostics,
                DiagnosticCode::InvalidModifierValue,
                format!(
                    "Unsupported delay value {raw} on {}; expected a time literal such as 120ms or 1s.",
                    host.display_name()
                ),
                subject,
            );
        }
    }

    /// `[anticipate: 80ms]`
    fn apply_anticipate(
        &mut self,
        modifier: &Modifier,
        host: ModifierHost,
        subject: Option<&str>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        if let Some(ms) = duration_expr_to_ms(&modifier.value) {
            self.parsed.anticipate_ms = ms;
        } else {
            let value = match &modifier.value {
                Expr::Ident(raw) => format!("'{raw}'"),
                other => format!("{other:?}"),
            };
            push_modifier_diagnostic(
                diagnostics,
                DiagnosticCode::InvalidModifierValue,
                format!(
                    "Unsupported anticipate value {value} on {}; expected a time literal such as 80ms or 0.1s.",
                    host.display_name()
                ),
                subject,
            );
        }
    }

    /// `[hold: 120ms]` — peak plateau of a `yoyo` round trip.
    fn apply_hold(
        &mut self,
        modifier: &Modifier,
        host: ModifierHost,
        subject: Option<&str>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        if let Some(hold_ms) = duration_expr_to_ms(&modifier.value) {
            if self.parsed.hold_ms.is_some() {
                push_conflicting_modifier_diagnostic(diagnostics, "hold", host, subject);
            }
            // `hold_ms` is a non-negative millisecond count; validation of the
            // `0 <= hold < dur` range runs once the duration is resolved.
            self.parsed.hold_ms = Some(hold_ms.round().max(0.0) as u64);
        } else {
            let raw = match &modifier.value {
                Expr::Ident(raw) => format!("'{raw}'"),
                other => format!("{other:?}"),
            };
            push_modifier_diagnostic(
                diagnostics,
                DiagnosticCode::InvalidModifierValue,
                format!(
                    "Unsupported hold value {raw} on {}; expected a time literal such as 120ms or 0.1s.",
                    host.display_name()
                ),
                subject,
            );
        }
    }

    /// `[ease: ease-out]`
    fn apply_ease(
        &mut self,
        modifier: &Modifier,
        host: ModifierHost,
        subject: Option<&str>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        if let Some(easing) = parse_easing_expr(&modifier.value) {
            if self.saw_ease {
                push_conflicting_modifier_diagnostic(diagnostics, "ease", host, subject);
            }
            self.parsed.easing = easing;
            self.parsed.ease_authored = true;
            self.saw_ease = true;
        } else {
            push_modifier_diagnostic(
                diagnostics,
                DiagnosticCode::InvalidModifierValue,
                ease_value_diagnostic(&modifier.value, host),
                subject,
            );
        }
    }

    /// `[strategy: auto]` — morph-only.
    fn apply_strategy(
        &mut self,
        modifier: &Modifier,
        host: ModifierHost,
        subject: Option<&str>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        if !host.supports_morph_modifiers() {
            push_modifier_diagnostic(
                diagnostics,
                DiagnosticCode::UnsupportedModifierKey,
                format!(
                    "Unsupported modifier key 'strategy' on {}; morph-only keys are limited to path-morphing declarations.",
                    host.display_name()
                ),
                subject,
            );
            return;
        }

        match &modifier.value {
            Expr::Ident(raw) => {
                if self.saw_strategy {
                    push_conflicting_modifier_diagnostic(diagnostics, "strategy", host, subject);
                }
                match raw.as_str() {
                    "auto" => self.parsed.morph_options.strategy = MorphStrategy::Auto,
                    "match" => self.parsed.morph_options.strategy = MorphStrategy::Match,
                    "fade" => self.parsed.morph_options.strategy = MorphStrategy::Fade,
                    "nearest" => self.parsed.morph_options.strategy = MorphStrategy::Nearest,
                    other => push_modifier_diagnostic(
                        diagnostics,
                        DiagnosticCode::InvalidModifierValue,
                        format!(
                            "Unsupported strategy value '{other}' on {}; supported values are auto, match, fade, and nearest.",
                            host.display_name()
                        ),
                        subject,
                    ),
                }
                self.saw_strategy = true;
            },
            other => push_modifier_diagnostic(
                diagnostics,
                DiagnosticCode::InvalidModifierValue,
                format!(
                    "Unsupported strategy modifier value {:?} on {}; expected an identifier such as auto, match, fade, or nearest.",
                    other,
                    host.display_name()
                ),
                subject,
            ),
        }
    }

    /// `[path_arc: 0.5]` — morph-only.
    fn apply_path_arc(
        &mut self,
        modifier: &Modifier,
        host: ModifierHost,
        subject: Option<&str>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        if !host.supports_morph_modifiers() {
            push_modifier_diagnostic(
                diagnostics,
                DiagnosticCode::UnsupportedModifierKey,
                format!(
                    "Unsupported modifier key 'path_arc' on {}; morph-only keys are limited to path-morphing declarations.",
                    host.display_name()
                ),
                subject,
            );
            return;
        }

        let parsed_arc = match &modifier.value {
            Expr::Num(value) => Some(*value),
            Expr::Ident(raw) => raw.parse::<f64>().ok(),
            _ => None,
        };

        if let Some(path_arc) = parsed_arc {
            if self.saw_path_arc {
                push_conflicting_modifier_diagnostic(diagnostics, "path_arc", host, subject);
            }
            self.parsed.morph_options.path_arc = path_arc;
            self.saw_path_arc = true;
        } else {
            push_modifier_diagnostic(
                diagnostics,
                DiagnosticCode::InvalidModifierValue,
                format!(
                    "Unsupported path_arc value on {}; expected a numeric radians hint.",
                    host.display_name()
                ),
                subject,
            );
        }
    }

    /// `[stretch: true]` — morph-only.
    fn apply_stretch(
        &mut self,
        modifier: &Modifier,
        host: ModifierHost,
        subject: Option<&str>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        if !host.supports_morph_modifiers() {
            push_modifier_diagnostic(
                diagnostics,
                DiagnosticCode::UnsupportedModifierKey,
                format!(
                    "Unsupported modifier key 'stretch' on {}; morph-only keys are limited to path-morphing declarations.",
                    host.display_name()
                ),
                subject,
            );
            return;
        }

        match &modifier.value {
            Expr::Bool(value) => {
                if self.saw_stretch {
                    push_conflicting_modifier_diagnostic(diagnostics, "stretch", host, subject);
                }
                self.parsed.morph_options.stretch = *value;
                self.saw_stretch = true;
            },
            Expr::Ident(raw) if raw == "true" || raw == "false" => {
                if self.saw_stretch {
                    push_conflicting_modifier_diagnostic(diagnostics, "stretch", host, subject);
                }
                self.parsed.morph_options.stretch = raw == "true";
                self.saw_stretch = true;
            },
            other => push_modifier_diagnostic(
                diagnostics,
                DiagnosticCode::InvalidModifierValue,
                format!(
                    "Unsupported stretch modifier value {:?} on {}; expected true or false.",
                    other,
                    host.display_name()
                ),
                subject,
            ),
        }
    }

    /// `[blend: output]` on an assignment.
    fn apply_blend(
        &mut self,
        modifier: &Modifier,
        host: ModifierHost,
        subject: Option<&str>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        match &modifier.value {
            Expr::Ident(raw) => {
                if self.saw_func_blend {
                    push_conflicting_modifier_diagnostic(diagnostics, "blend", host, subject);
                }
                match raw.as_str() {
                    "output" => self.parsed.func_blend_mode = FuncBlendMode::Output,
                    "opacity" => self.parsed.func_blend_mode = FuncBlendMode::Opacity,
                    other => push_modifier_diagnostic(
                        diagnostics,
                        DiagnosticCode::InvalidModifierValue,
                        format!(
                            "Unsupported blend value '{other}' on {}; supported values are output and opacity.",
                            host.display_name()
                        ),
                        subject,
                    ),
                }
                self.saw_func_blend = true;
            },
            other => push_modifier_diagnostic(
                diagnostics,
                DiagnosticCode::InvalidModifierValue,
                format!(
                    "Unsupported blend modifier value {:?} on {}; expected output or opacity.",
                    other,
                    host.display_name()
                ),
                subject,
            ),
        }
    }

    /// Named `[duration: 2s]` modifier.
    fn apply_duration(
        &mut self,
        modifier: &Modifier,
        host: ModifierHost,
        subject: Option<&str>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        if let Some(duration_ms) = duration_expr_to_ms(&modifier.value) {
            if self.saw_duration {
                push_conflicting_modifier_diagnostic(diagnostics, "duration", host, subject);
            }
            self.parsed.duration_ms = duration_ms;
            self.parsed.duration_authored = true;
            self.saw_duration = true;
            return;
        }
        let raw = match &modifier.value {
            Expr::Ident(raw) => format!("'{raw}'"),
            other => format!("{other:?}"),
        };
        push_modifier_diagnostic(
            diagnostics,
            DiagnosticCode::InvalidModifierValue,
            format!(
                "Unsupported duration value {raw} on {}; expected a time literal such as 2s or 500ms.",
                host.display_name()
            ),
            subject,
        );
    }

    /// A bare (unnamed) modifier: duration shorthand (`[2s]`/`[500ms]`) or bare
    /// easing (`[in_out]`/`[out]`/`[cubic_bezier(…)]`).
    fn apply_bare_modifier(
        &mut self,
        modifier: &Modifier,
        host: ModifierHost,
        subject: Option<&str>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        if matches!(
            host,
            ModifierHost::ActorDeclaration
                | ModifierHost::Text
                | ModifierHost::Math
                | ModifierHost::Code
                | ModifierHost::Keyframe
        ) && let Some(spec) = parse_birth_entrance_expr(&modifier.value)
        {
            self.parsed.birth_entrance = Some(spec);
            return;
        }
        if matches!(host, ModifierHost::Assignment | ModifierHost::Keyframe | ModifierHost::Action)
            && is_bare_yoyo(&modifier.value)
        {
            self.parsed.yoyo = true;
            self.parsed.yoyo_authored = true;
            return;
        }
        if let Some(duration_ms) = duration_expr_to_ms(&modifier.value) {
            if self.saw_duration {
                push_conflicting_modifier_diagnostic(diagnostics, "duration", host, subject);
            }
            self.parsed.duration_ms = duration_ms;
            self.parsed.duration_authored = true;
            self.saw_duration = true;
            return;
        }
        if parse_easing_expr(&modifier.value).is_some()
            || matches!(
                &modifier.value,
                Expr::Call(callee, _)
                    if callee
                        .callable_name()
                        .as_deref()
                        .is_some_and(|name| easing_expects_args(name).is_some())
            )
        {
            self.apply_ease(modifier, host, subject, diagnostics);
            return;
        }
        if let Expr::Ident(raw) = &modifier.value {
            push_modifier_diagnostic(
                diagnostics,
                DiagnosticCode::InvalidModifierValue,
                format!(
                    "Unsupported bare modifier '{raw}' on {}; expected a duration like 2s/500ms or an easing like in_out/out.",
                    host.display_name()
                ),
                subject,
            );
        } else {
            push_modifier_diagnostic(
                diagnostics,
                DiagnosticCode::InvalidModifierValue,
                format!(
                    "Unsupported positional modifier value {:?} on {}; expected a bare duration like 2s/500ms or an easing like in_out/out.",
                    modifier.value,
                    host.display_name()
                ),
                subject,
            );
        }
    }
}

fn parse_birth_entrance_expr(expr: &Expr) -> Option<BirthEntranceSpec> {
    if matches!(expr, Expr::Null) {
        return Some(BirthEntranceSpec::None);
    }
    let Expr::Ident(raw) = expr else {
        return None;
    };
    match raw.as_str() {
        "none" => Some(BirthEntranceSpec::None),
        "semantic" => Some(BirthEntranceSpec::Semantic),
        "settle_in" => Some(BirthEntranceSpec::Verb("settle_in")),
        "pop_in" => Some(BirthEntranceSpec::Verb("pop_in")),
        "grow_in" => Some(BirthEntranceSpec::Verb("grow_in")),
        "draw_in" => Some(BirthEntranceSpec::Verb("draw_in")),
        "reveal_in" => Some(BirthEntranceSpec::Verb("reveal_in")),
        "wipe_in" => Some(BirthEntranceSpec::Verb("wipe_in")),
        "fade_in" => Some(BirthEntranceSpec::Verb("fade_in")),
        _ => None,
    }
}

fn parse_exit_verb_expr(expr: &Expr) -> Option<ExitVerbSpec> {
    if matches!(expr, Expr::Null) {
        return Some(ExitVerbSpec::None);
    }
    let Expr::Ident(raw) = expr else {
        return None;
    };
    match raw.as_str() {
        "none" => Some(ExitVerbSpec::None),
        "fade_out" => Some(ExitVerbSpec::Verb("fade_out")),
        "draw_out" => Some(ExitVerbSpec::Verb("draw_out")),
        "wipe_out" => Some(ExitVerbSpec::Verb("wipe_out")),
        "reveal_out" => Some(ExitVerbSpec::Verb("reveal_out")),
        "shrink_out" => Some(ExitVerbSpec::Verb("shrink_out")),
        _ => None,
    }
}
