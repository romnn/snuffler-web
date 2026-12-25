//! How a Python result becomes bridge state.
//!
//! Every reply installs through these, so the invalidation rules live in one place:
//! a new scene clears the view, a new event registry clears the map and re-requests
//! the view, and every replacement bumps the generation its consumer polls.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

use crate::markers::MarkerBudget;

use super::proto::pb;
use super::{
    ActiveEventResult, BridgeError, BundleAbout, BundleView, CallError, DatasetNote, Inner,
    Outcome, ReloadError, ReloadSourceError, SceneMeta, SnufflingResult, ViewData,
};

/// How long a failed view request waits before it is retried.
const VIEW_RETRY_DELAY_S: f64 = 0.5;

/// The marker budget every marker-producing request carries.
pub(super) fn standard_marker_budget() -> pb::MarkerBudget {
    MarkerBudget::standard().into()
}

impl Inner {
    /// Installs a scene and drops the view drawn from the previous one.
    pub(super) fn replace_scene(&mut self, scene: SceneMeta) {
        self.scene = Some(scene);
        self.scene_generation = self.scene_generation.wrapping_add(1);
        self.clear_view();
    }

    /// Installs loaded waveforms without settling the diagnostic, for a file load that
    /// settles it once at its end ([`Self::finish_file_load`]).
    pub(super) fn install_waveform_content(&mut self, mut result: pb::LoadBytesResult) {
        self.replace_scene(result.scene.take().unwrap_or_default());
        if let Some(event_state) = result.event_state.take() {
            self.install_event_state(event_state);
        }
    }

    pub(super) fn install_bundle_result(&mut self, result: pb::BundleResult) {
        self.diagnostic = None;
        self.install_bundle_content(result);
    }

    /// Installs a loaded bundle without settling the diagnostic, as
    /// [`Self::install_waveform_content`] does.
    pub(super) fn install_bundle_content(&mut self, mut result: pb::BundleResult) {
        self.replace_scene(result.scene.take().unwrap_or_default());
        self.install_bundle_presentation(result.view.take(), result.about.take());
        if let Some(info) = result.info.take() {
            self.install_snuffling_result(info);
        }
    }

    /// Settles a finished browser file load, picked, reloaded or polled in the
    /// background, from the sources it loaded, the ones that failed, and how many files
    /// it committed.
    pub(super) fn finish_file_load(
        &mut self,
        loaded: &HashSet<String>,
        failures: Vec<ReloadSourceError>,
        committed: u32,
    ) -> Result<Outcome, BridgeError> {
        let failed = !failures.is_empty();
        self.report_file_load(loaded, failures);
        match &self.diagnostic {
            Some(error) if failed && committed == 0 => Err(error.clone()),
            _ => Ok(Outcome::Succeeded),
        }
    }

    /// Updates the diagnostic with the sources a file load loaded and the ones that failed.
    ///
    /// A watched-file poll runs every second and reads only the files that changed, so it
    /// keeps what it did not settle: an earlier failure of another file, or why a live
    /// stream stopped.
    pub(super) fn report_file_load(
        &mut self,
        loaded: &HashSet<String>,
        mut failures: Vec<ReloadSourceError>,
    ) {
        match &self.diagnostic {
            Some(BridgeError::Reload(earlier)) => {
                let unsettled = earlier.failures.iter().filter(|earlier| {
                    !loaded.contains(&earlier.source_id)
                        && failures
                            .iter()
                            .all(|failure| failure.source_id != earlier.source_id)
                });
                let unsettled: Vec<_> = unsettled.cloned().collect();
                failures.extend(unsettled);
            }
            Some(_) if failures.is_empty() => return,
            _ => {}
        }
        self.diagnostic = (!failures.is_empty()).then(|| ReloadError { failures }.into());
    }

    /// Clears the diagnostic when it reports a failed file load, and keeps any other.
    pub(super) fn clear_file_load_diagnostic(&mut self) {
        if matches!(self.diagnostic, Some(BridgeError::Reload(_))) {
            self.diagnostic = None;
        }
    }

    /// Parks what a bundle says about how to show itself, for the frontend to apply.
    ///
    /// The note is stamped with the scene generation it arrived with, so any later
    /// load retires it without a call site having to remember to.
    pub(super) fn install_bundle_presentation(
        &mut self,
        view: Option<BundleView>,
        about: Option<BundleAbout>,
    ) {
        self.pending_view = view;
        self.dataset_note = about.map(|about| DatasetNote {
            scene_generation: self.scene_generation,
            about,
        });
    }

    /// Installs a snuffling-shaped result, and the event registry it carries if any.
    pub(super) fn install_snuffling_result(&mut self, mut result: SnufflingResult) {
        if let Some(event_state) = result.event_state.take() {
            self.install_event_state(event_state);
        }
        self.snuffling = Some(result);
        self.snuffling_generation = self.snuffling_generation.wrapping_add(1);
    }

    /// Installs the report of loaded stations or responses.
    /// The sort order, the track labels and deconvolution depend on them, so the view is
    /// requested again.
    pub(super) fn install_station_metadata(&mut self, result: SnufflingResult) {
        self.install_snuffling_result(result);
        self.invalidate_view_request();
    }

    /// Shows `text` as a snuffling result with no markers.
    pub(super) fn install_snuffling_text(&mut self, text: String, show_window: bool) {
        self.install_snuffling_result(SnufflingResult {
            show_window,
            text,
            markers: Vec::new(),
            scene: None,
            origin: String::new(),
            event_state: None,
            markers_dropped: 0,
            marker_budget: MarkerBudget::standard().get(),
            nslc_table: Vec::new(),
        });
    }

    /// Installs Python's canonical event registry.
    /// Distances and the sort order depend on the active event, so the map and the
    /// view are requested again.
    pub(super) fn install_event_state(&mut self, state: ActiveEventResult) {
        self.event_state = Some(state);
        self.active_event_generation = self.active_event_generation.wrapping_add(1);
        self.clear_map();
        self.invalidate_view_request();
    }

    pub(super) fn clear_event_state(&mut self) {
        self.event_state = None;
        self.active_event_generation = self.active_event_generation.wrapping_add(1);
        self.clear_map();
    }

    pub(super) fn clear_map(&mut self) {
        self.map = None;
        self.map_request = None;
        self.map_job = None;
        self.map_request_generation = self.map_request_generation.wrapping_add(1);
    }

    /// Installs the reply to the `GetView` with this sequence number.
    ///
    /// A reply that [`Self::clear_view`] no longer waits for is dropped, because it shows
    /// the previous scene.
    pub(super) fn install_view_reply(
        &mut self,
        reply: Result<ViewData, CallError>,
        sequence: u64,
        now_s: f64,
    ) -> Result<(), BridgeError> {
        let requests = &mut self.view_requests;
        let Some(in_flight) = requests
            .in_flight
            .take_if(|in_flight| in_flight.sequence == sequence)
        else {
            return Ok(());
        };
        let view = match reply {
            Ok(view) => view,
            Err(err) => {
                requests.retry_after_s = now_s + VIEW_RETRY_DELAY_S;
                requests.desired_params = in_flight.params;
                return Err(err.into());
            }
        };

        // Staleness fences: the reply must answer this request, from the current session
        if view.meta.view_sequence != sequence
            || view.meta.session_generation < requests.python_session_generation
        {
            requests.desired_params = in_flight.params;
            return Err(BridgeError::browser(
                "applying a waveform view",
                "stale view reply",
            ));
        }
        requests.python_session_generation = view.meta.session_generation;
        requests.retry_after_s = 0.0;

        // Every reply that passed the fences is applied, even when a newer window is
        // already desired or the data has changed since the request.
        // During a continuous drag, or while a live stream delivers packets, that is true
        // of every reply, and skipping them would freeze the canvas for as long as it lasts.
        // The newer request still goes out, because it differs from `applied_params`.
        requests.applied_params = in_flight.params;
        if requests.desired_params == requests.applied_params {
            requests.desired_params = None;
        }
        self.view = Some(Arc::new(view));
        self.view_epoch += 1;
        Ok(())
    }

    /// Requests the same window again, because the data behind it changed.
    /// The drawn view stays on screen until a newer one lands, which may be the reply to
    /// the request in flight.
    pub(super) fn invalidate_view_request(&mut self) {
        let requests = &mut self.view_requests;
        requests.applied_params = None;
        if let Some(in_flight) = &mut requests.in_flight {
            in_flight.params = None;
        }
    }

    /// Drops the drawn view, and the reply to a request in flight, with the scene they show.
    pub(super) fn clear_view(&mut self) {
        self.view = None;
        self.view_requests.applied_params = None;
        self.view_requests.desired_params = None;
        self.view_requests.in_flight = None;
    }
}

/// Records a recoverable failure for the status line.
pub(super) fn set_diagnostic(inner: &Rc<RefCell<Inner>>, error: BridgeError) {
    inner.borrow_mut().diagnostic = Some(error);
}

/// Settles the diagnostic from one export's result: success clears it, failure takes it.
/// The failure is still returned, so the ledger and the status line agree.
pub(super) fn settle_diagnostic(
    inner: &Rc<RefCell<Inner>>,
    result: Result<(), BridgeError>,
) -> Result<(), BridgeError> {
    match result {
        Ok(()) => {
            inner.borrow_mut().diagnostic = None;
            Ok(())
        }
        Err(error) => {
            inner.borrow_mut().diagnostic = Some(error.clone());
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use color_eyre::eyre;

    use super::Inner;
    use crate::activity::Operation;
    use crate::bridge::proto::pb;
    use crate::bridge::{InFlightView, ViewData, ViewMeta};

    const SEQUENCE: u64 = 7;

    /// A bridge that waits for the reply to its first view request.
    fn requesting_inner() -> Inner {
        let mut inner = Inner::default();
        let job = inner
            .activity
            .submit(Operation::GetView, None, Vec::new(), 0.0)
            .handle();
        inner.view_requests.in_flight = Some(InFlightView {
            job,
            sequence: SEQUENCE,
            params: Some(pb::ViewParams::default()),
        });
        inner
    }

    fn reply() -> ViewData {
        ViewData {
            meta: ViewMeta {
                view_sequence: SEQUENCE,
                ..ViewMeta::default()
            },
            ys: Vec::new(),
        }
    }

    #[test]
    fn a_view_reply_settles_its_request() -> eyre::Result<()> {
        let mut inner = requesting_inner();
        inner.install_view_reply(Ok(reply()), SEQUENCE, 0.0)?;

        assert!(inner.view.is_some());
        assert_eq!(
            inner.view_requests.applied_params,
            Some(pb::ViewParams::default())
        );
        assert!(inner.view_requests.in_flight.is_none());
        Ok(())
    }

    /// While packets arrive faster than a view computes, each one invalidates the view in
    /// flight, so a canvas that waited for an undisturbed reply would never update.
    #[test]
    fn a_view_whose_data_changed_in_flight_is_drawn_and_requested_again() -> eyre::Result<()> {
        let mut inner = requesting_inner();
        inner.invalidate_view_request();
        inner.install_view_reply(Ok(reply()), SEQUENCE, 0.0)?;

        assert!(inner.view.is_some(), "the reply is drawn");
        assert_eq!(
            inner.view_requests.applied_params, None,
            "and does not count as up to date"
        );
        Ok(())
    }

    #[test]
    fn a_view_of_the_previous_scene_is_never_drawn() -> eyre::Result<()> {
        let mut inner = requesting_inner();
        inner.replace_scene(pb::SceneMeta::default());
        inner.install_view_reply(Ok(reply()), SEQUENCE, 0.0)?;

        assert!(inner.view.is_none());
        Ok(())
    }
}
