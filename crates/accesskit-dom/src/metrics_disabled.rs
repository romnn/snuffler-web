//! The no-op stand-in for `metrics` without the `metrics` feature: the same API, recording
//! nothing.

/// Opaque start-of-pass marker: a named type rather than `()`, so the call site does not trip
/// `clippy::let_unit_value`.
#[derive(Clone, Copy)]
pub(crate) struct PassStart;

pub(crate) struct Recorder;

#[expect(
    clippy::unused_self,
    reason = "no-op stand-ins mirror the metrics-enabled `Recorder` API exactly"
)]
impl Recorder {
    pub fn new() -> Self {
        Self
    }

    pub fn start_pass(&self) -> PassStart {
        PassStart
    }

    pub fn end_pass(&mut self, _pass_start: PassStart) {}

    pub fn record_description(&mut self) {}

    pub fn record_placement(&mut self) {}
}
