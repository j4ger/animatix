//! Presentation transport decisions, independent of the host's clock and UI.

/// Why a step command changes the transport.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StepDecision {
    /// Seek to an authored pause and stop.
    PauseAt(f64),
    /// Seek to zero and stop; there is no prior pause.
    PauseAtStart,
    /// Resume playback toward the next authored pause.
    ResumeToStep,
    /// Continue without an upcoming authored pause.
    ResumeToEnd,
    /// Resume from zero when already at the end.
    Restart,
}

/// The next authored pause strictly after the current time.
pub fn next_pause(mut points: impl Iterator<Item = f64>, time: f64) -> Option<f64> {
    points.find(|&p| p > time)
}

/// The previous authored pause strictly before the current time.
pub fn previous_pause(mut points: impl DoubleEndedIterator<Item = f64>, time: f64) -> Option<f64> {
    points.rfind(|&p| p < time)
}

/// The first pause crossed in the forward interval (old, next].
pub fn crossed_pause(points: impl Iterator<Item = f64>, old: f64, next: f64) -> Option<f64> {
    next_pause(points, old).filter(|&p| p <= next)
}

/// Advance a paused transport normally; skip to the next step if already playing.
pub fn step_forward(
    points: impl Iterator<Item = f64>,
    time: f64,
    duration: f64,
    playing: bool,
) -> StepDecision {
    match next_pause(points, time) {
        Some(p) if playing => StepDecision::PauseAt(p),
        Some(_) => StepDecision::ResumeToStep,
        None if time >= duration => StepDecision::Restart,
        None => StepDecision::ResumeToEnd,
    }
}

/// Seek to the preceding pause or stop at the start.
pub fn step_back(points: impl DoubleEndedIterator<Item = f64>, time: f64) -> StepDecision {
    previous_pause(points, time).map_or(StepDecision::PauseAtStart, StepDecision::PauseAt)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transport_skips_the_current_marker_and_stops_at_the_first_crossed_marker() {
        let points = || [0., 1., 2.].into_iter();
        assert_eq!(crossed_pause(points(), 0., 0.999), None);
        assert_eq!(crossed_pause(points(), 0., 1.), Some(1.));
        assert_eq!(crossed_pause(points(), 0., 2.), Some(1.));
        assert_eq!(crossed_pause(points(), 1., 0.), None);
        assert_eq!(step_forward(points(), 1., 3., true), StepDecision::PauseAt(2.));
        assert_eq!(step_forward(points(), 1., 3., false), StepDecision::ResumeToStep);
        assert_eq!(step_forward(points(), 2., 3., false), StepDecision::ResumeToEnd);
        assert_eq!(step_forward(points(), 3., 3., false), StepDecision::Restart);
        assert_eq!(step_back(points(), 2.), StepDecision::PauseAt(1.));
        assert_eq!(step_back(points(), 0.), StepDecision::PauseAtStart);
    }
}
