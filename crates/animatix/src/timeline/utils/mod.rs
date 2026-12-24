//! Expression evaluator for the animation timeline.
//!
//! Uses an [`Environment`](crate::timeline::env::Environment) (`Rc<RefCell<HashMap>>`) for shared
//! mutable scope.
//! Built-ins (sin, cos, lerp, rand, format) resolve through the environment.
//! Closures evaluate against a clone of the caller environment with parameter bindings added.

mod expr;
pub(crate) use expr::{eval_enum_expr, evaluate_argument, matches_enum_variant};
#[cfg(test)]
mod tests;
mod value;

#[cfg(test)]
pub(crate) use expr::evaluate_call_value;
pub use expr::{
    clear_eval_cache, disable_eval_cache, enable_eval_cache, evaluate_expr, safe_div, safe_rem,
};
pub(crate) use expr::{
    closure_environment, evaluate_call_arguments, evaluate_callable_value,
    evaluate_expr_with_points, expr_contains_lambda, invoke_closure_value, make_vec_value,
};
pub(crate) use value::{color_from_value, evaluate_color_expr};
pub use value::{
    parse_color, parse_color_in_env, resolve_color_in_env, time_to_ms, time_to_ms_at_beat,
};

pub use crate::time::sample_tick_millis;
pub(crate) use crate::time::seconds_to_millis;

/// Split a `yoyo` round trip into its peak plateau and end timestamps.
///
/// `duration_ms` is the full round-trip total; the out and return legs split
/// the time not occupied by `hold_ms` evenly. Returns
/// `(t_peak_start, t_peak_end, t_end)`.
pub(crate) fn yoyo_schedule(
    t_start_ms: u64,
    duration_ms: u64,
    hold_ms: Option<u64>,
) -> (u64, u64, u64) {
    let hold = hold_ms.unwrap_or(0).min(duration_ms);
    let leg = duration_ms.saturating_sub(hold) / 2;
    let t_peak_start = t_start_ms + leg;
    let t_peak_end = t_peak_start + hold;
    (t_peak_start, t_peak_end, t_start_ms + duration_ms)
}
