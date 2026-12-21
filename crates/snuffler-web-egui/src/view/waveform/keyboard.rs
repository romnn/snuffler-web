//! Snuffler's keyboard commands on the waveform canvas.

use egui::{Event, Key, Modifiers};
use snuffler_web_core::bridge::{Bridge, ViewTrack};
use snuffler_web_core::markers::PHASE_KEYS;
use snuffler_web_core::state::{AppState, PickingState, ScalingGroup, SortMode};

use super::marker_edits::{self, deselect_all};

/// The canvas facts the keyboard commands need besides the app state.
pub(super) struct KeyboardContext<'a> {
    pub(super) canvas_width: f32,
    /// The whole pile's time span, for `g` with nothing selected.
    pub(super) scene_range: Option<(f64, f64)>,
    /// The pile's finest sampling interval, which sizes the go-to windows.
    pub(super) deltatmin: f64,
    /// Where the marker keys submit their event-registry edits, at the press, so the
    /// edits are queued ahead of anything the rest of the frame submits.
    pub(super) bridge: &'a Bridge,
}

/// What the keys of one frame act on, read before any of them acts.
///
/// Several keys in one frame all see the view as the frame began.
struct FrameStart<'a> {
    context: &'a KeyboardContext<'a>,
    /// Whether a widget holds the keyboard focus.
    widget_focused: bool,
    /// The view's duration in seconds.
    duration: f64,
    /// How many rows the canvas shows, including a partial row when Snap is off.
    rows_shown: f32,
}

/// The digit keys, which set the marker kind of the same number.
const KIND_KEYS: [Key; 8] = [
    Key::Num0,
    Key::Num1,
    Key::Num2,
    Key::Num3,
    Key::Num4,
    Key::Num5,
    Key::Num6,
    Key::Num7,
];

/// F1-F9, which name a phase from [`PHASE_KEYS`].
const PHASE_NAME_KEYS: [Key; 9] = [
    Key::F1,
    Key::F2,
    Key::F3,
    Key::F4,
    Key::F5,
    Key::F6,
    Key::F7,
    Key::F8,
    Key::F9,
];

/// Handles this frame's keyboard commands.
///
/// `tracks` are every row of the view, which Tab's active-event walk orders by.
pub(super) fn handle_keyboard(
    ui: &egui::Ui,
    state: &mut AppState,
    tracks: &[ViewTrack],
    context: &KeyboardContext<'_>,
) {
    // Don't fire single-key shortcuts while a text field (FDSN forms, command
    // line) has the keyboard, or typing "n" would jump markers.
    //
    // Asked of the text edit specifically, not of focus in general:
    // `egui_wants_keyboard_input` is true whenever *any* widget holds focus, so a
    // menu item activated from the keyboard would keep every single-key shortcut
    // dead until a pointer click on the canvas.
    // Snuffler has no such state: closing a menu returns the keyboard to the viewer.
    //
    // An open menu still swallows them, the way a QMenu holds the keyboard while it
    // is up.
    if ui.ctx().text_edit_focused() || ui.ctx().any_popup_open() {
        return;
    }
    // Read before entering the input closure: `ui.input` holds the egui context
    // lock while its closure runs, so asking the context anything from inside
    // (`memory()`, another `input()`) self-deadlocks.
    // On the web that surfaced as an `Instant::now` panic out of the lock's debug
    // timeout.
    let widget_focused = ui.ctx().memory(|memory| memory.focused().is_some());
    let frame = FrameStart {
        context,
        widget_focused,
        duration: (state.tmax - state.tmin).max(1e-9),
        rows_shown: state.visible_track_count(tracks.len()),
    };
    // Copied out of `ui.input`, which holds the context lock, so the handlers below
    // can submit bridge work.
    let keys = ui.input(|input| Presses::of_events(&input.events));
    // Qt dispatches its letter commands on the typed text, so a Ctrl, Cmd or
    // Alt chord produces a control character and matches nothing
    // (pile_viewer.py:2225); its accelerators are separate QActions.
    // Same split here: a chord only reaches the accelerators and a bare key only
    // the single-key commands, so Ctrl+P is not the previous-marker key.
    file_accelerators(&keys, state);
    if s_chord(&keys, state) {
        return;
    }
    view_keys(&keys, state, tracks.len(), &frame);
    marker_keys(&keys, state, tracks, &frame);
    app_keys(&keys, state);
}

/// One frame's key presses, each read with the modifiers it was pressed with.
///
/// The frame's modifier state can disagree with a press: a key event from a focused
/// accessibility proxy carries its modifiers without a `ModifiersChanged` beside it,
/// and a release can arrive before the frame is drawn.
struct Presses {
    pressed: Vec<(Key, Modifiers)>,
}

impl Presses {
    /// The presses among `events`, key repeats included.
    fn of_events(events: &[Event]) -> Self {
        let pressed = events
            .iter()
            .filter_map(|event| match event {
                Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => Some((*key, *modifiers)),
                _ => None,
            })
            .collect();
        Self { pressed }
    }

    /// The modifiers of every press of `key` this frame.
    fn of(&self, key: Key) -> impl Iterator<Item = Modifiers> + '_ {
        self.pressed
            .iter()
            .filter(move |(pressed_key, _)| *pressed_key == key)
            .map(|(_, modifiers)| *modifiers)
    }

    /// Whether `key` was pressed without Ctrl, Cmd or Alt, with or without Shift.
    fn bare(&self, key: Key) -> bool {
        self.of(key).any(|modifiers| !is_chord(modifiers))
    }

    /// Whether `key` was pressed with Shift alone.
    fn shifted(&self, key: Key) -> bool {
        self.of(key)
            .any(|modifiers| modifiers.shift && !is_chord(modifiers))
    }

    /// Whether any key was pressed without Ctrl, Cmd or Alt.
    fn any_bare(&self) -> bool {
        self.pressed
            .iter()
            .any(|(_, modifiers)| !is_chord(*modifiers))
    }
}

/// Whether a press with `modifiers` is a chord rather than a typed key.
fn is_chord(modifiers: Modifiers) -> bool {
    modifiers.ctrl || modifiers.command || modifiers.alt
}

/// Snuffler's File accelerators (`pile_viewer.py:874-921`).
///
/// Ctrl+O and Ctrl+S shadow browser chords, deliberately: egui consumes the handled
/// key, and snuffler muscle memory outweighs the host's Open-file and Save-page here.
fn file_accelerators(keys: &Presses, state: &mut AppState) {
    let accelerator = |key| {
        keys.of(key)
            .find(|modifiers| (modifiers.ctrl || modifiers.command) && !modifiers.alt)
    };
    if accelerator(Key::O).is_some() {
        state.open_files_requested = true;
    }
    if let Some(modifiers) = accelerator(Key::S) {
        state.save_markers_requested = Some(modifiers.shift);
    }
    if accelerator(Key::E).is_some() {
        state.export_image_requested = true;
    }
}

/// Snuffler's two-stroke `s` chords, bound there as `QKeySequence`s
/// (`pile_viewer.py:935`, `:987`).
///
/// A bare `s` arms the chord, and the next keypress completes or cancels it,
/// whatever it is: a Qt sequence swallows its second key the same way.
/// Returns whether the chord took this frame's keys.
fn s_chord(keys: &Presses, state: &mut AppState) -> bool {
    if state.pending_s_chord {
        if !keys.any_bare() {
            return true;
        }
        state.pending_s_chord = false;
        if keys.bare(Key::I) {
            state.scaling_group = ScalingGroup::Individual;
        } else if keys.bare(Key::C) {
            state.scaling_group = ScalingGroup::Common;
        } else if keys.bare(Key::S) {
            state.scaling_group = ScalingGroup::PerStation;
        } else if keys.bare(Key::N) {
            state.sort = SortMode::Name;
        } else if keys.bare(Key::D) {
            state.sort = SortMode::Distance;
        }
        return true;
    }
    if keys.bare(Key::S) && !keys.shifted(Key::S) {
        state.pending_s_chord = true;
        return true;
    }
    false
}

/// Paging through time and tracks, track zoom, fullscreen and demean.
///
/// Arrows and Space are the keys egui's focused widgets also act on: a focused
/// slider plus Left would both move the slider and nudge the selected markers, and
/// a focused checkbox plus Space would toggle and page.
/// Qt's sliders decline those keys (`QSliderNoWheel.keyPressEvent`), so the viewer
/// sees them.
/// Here the widget keeps them while it has focus.
fn view_keys(keys: &Presses, state: &mut AppState, track_count: usize, frame: &FrameStart<'_>) {
    let FrameStart {
        widget_focused,
        duration,
        rows_shown,
        ..
    } = *frame;

    // The browser's Fullscreen API needs a real user gesture and a DOM call
    // (eframe's viewport command is unhandled on the web), so the app performs the
    // toggle.
    // Snuffler binds `f` (View ▸ Fullscreen).
    // Its `q`/`x` Close pair is deliberately not bound: a page cannot close a tab
    // it did not open, and an inert key is worse than an absent one.
    if keys.bare(Key::F) {
        state.fullscreen_toggle_requested = true;
    }

    // Time paging
    if keys.bare(Key::Space) && !widget_focused {
        state.tmin += duration;
        state.tmax += duration;
    }
    if keys.bare(Key::B) {
        state.tmin -= duration;
        state.tmax -= duration;
    }

    // Track zoom: + shows one track more, - one less, = resets to the initial count.
    // Plus is Shift+Equals on most layouts, so accept either for "more".
    // Bare Equals (no shift) resets the preferred count.
    if keys.bare(Key::Plus) || (keys.bare(Key::Equals) && keys.shifted(Key::Equals)) {
        state.tracks_per_page = Some(rows_shown + 1.0);
    }
    if keys.bare(Key::Minus) && !keys.shifted(Key::Minus) {
        state.tracks_per_page = Some((rows_shown - 1.0).max(1.0));
    }
    // Shift+Minus is `_`, snuffler's Demean toggle (its menu shortcut).
    if keys.bare(Key::Minus) && keys.shifted(Key::Minus) {
        state.demean = !state.demean;
    }
    if keys.bare(Key::Equals) && !keys.shifted(Key::Equals) {
        state.tracks_per_page = None;
    }

    // Track paging
    if keys.bare(Key::PageDown) {
        #[expect(
            clippy::cast_precision_loss,
            reason = "a track count is far below f32's exact integer range"
        )]
        let max_scroll = (track_count as f32 - rows_shown).max(0.0);
        state.track_scroll = (state.track_scroll + rows_shown).min(max_scroll);
    }
    if keys.bare(Key::PageUp) {
        state.track_scroll = (state.track_scroll - rows_shown).max(0.0);
    }
}

/// Marker selection, navigation and editing.
fn marker_keys(keys: &Presses, state: &mut AppState, tracks: &[ViewTrack], frame: &FrameStart<'_>) {
    let FrameStart {
        widget_focused,
        duration,
        rows_shown,
        ..
    } = *frame;
    let KeyboardContext {
        canvas_width,
        scene_range,
        deltatmin,
        bridge,
        ..
    } = *frame.context;

    if (keys.bare(Key::Backspace) || keys.bare(Key::Delete))
        && let Some(permit) = bridge.marker_edit_permit()
    {
        let _submission = bridge.remove_events(state.remove_selected_markers(permit));
    }

    // Selection navigation (snuffler keyPressEvent, pile_viewer.py:2258-2368)
    if keys.bare(Key::Tab) {
        marker_edits::cycle_selection(
            state,
            !keys.shifted(Key::Tab),
            tracks,
            rows_shown,
            scene_range,
            deltatmin,
        );
    }
    // Shift+N and Shift+P step through events only.
    if keys.bare(Key::N) {
        marker_edits::select_relative(state, true, keys.shifted(Key::N));
    }
    if keys.bare(Key::P) {
        marker_edits::select_relative(state, false, keys.shifted(Key::P));
    }
    if keys.bare(Key::A) {
        marker_edits::select_all(state, keys.shifted(Key::A));
    }
    if keys.bare(Key::D) {
        deselect_all(state);
    }
    // Shift+G fits the selection tightly.
    if keys.bare(Key::G) {
        marker_edits::go_to_selection(state, keys.shifted(Key::G), scene_range, deltatmin);
    }

    // Active event
    if keys.bare(Key::E) {
        let request = if keys.shifted(Key::E) {
            Some(marker_edits::deactivate_events(state))
        } else {
            marker_edits::activate_selected_event(state)
        };
        if let Some(request) = request {
            let _submission = bridge.set_active_event(request);
        }
    }

    // First-motion polarity on the floating pick or the selected phase picks
    // (pile_viewer.py:2233-2251)
    if keys.bare(Key::ArrowUp) && !widget_focused {
        marker_edits::set_polarity(state, true, keys.shifted(Key::ArrowUp));
    }
    if keys.bare(Key::ArrowDown) && !widget_focused {
        marker_edits::set_polarity(state, false, keys.shifted(Key::ArrowDown));
    }

    // Nudge the selected picks by exactly one screen pixel of time, as snuffler
    // quantises it (pile_viewer.py:2533); Shift moves ten.
    if (keys.bare(Key::ArrowLeft) || keys.bare(Key::ArrowRight)) && !widget_focused {
        let direction = if keys.bare(Key::ArrowLeft) { -1.0 } else { 1.0 };
        let key = if direction < 0.0 {
            Key::ArrowLeft
        } else {
            Key::ArrowRight
        };
        let pixels = if keys.shifted(key) { 10.0 } else { 1.0 };
        marker_edits::nudge_selected(
            state,
            direction * pixels * duration / f64::from(canvas_width.max(1.0)),
        );
    }

    // Escape toggles batch picking (snuffler): it enters batch mode, or aborts an
    // in-progress pick and exits the mode (`take()` discards the floating pick).
    // `start_picking` deselects everything on entry, so nothing but the floating
    // pick can be acted on, and a fresh pick is always kind 0.
    if keys.bare(Key::Escape) && state.picking.take().is_none() {
        deselect_all(state);
        state.picking = Some(PickingState {
            batch_mode: true,
            ..Default::default()
        });
    }

    // Marker kind and phase
    for (kind, key) in (0_u8..).zip(KIND_KEYS) {
        if keys.bare(key) {
            marker_edits::set_kind(state, kind);
        }
    }
    for (key, phase) in PHASE_NAME_KEYS.into_iter().zip(PHASE_KEYS) {
        if keys.bare(key) {
            marker_edits::set_phase(state, phase);
        }
    }
    if keys.bare(Key::F10) {
        marker_edits::clear_phase(state);
    }
}

/// Keys that open windows or reload.
fn app_keys(keys: &Presses, state: &mut AppState) {
    if keys.bare(Key::M) {
        state.show_marker_editor = !state.show_marker_editor;
    }
    if keys.bare(Key::C) {
        state.show_controls = !state.show_controls;
    }
    // `r` reloads modified files from disk, and Shift+R reloads the Python
    // snufflings.
    // The App consumes the flags, since keyboard handlers may not touch the bridge.
    if keys.bare(Key::R) {
        if keys.shifted(Key::R) {
            state.reload_snufflings_requested = true;
        } else {
            state.reload_files_requested = true;
        }
    }
    if keys.bare(Key::Questionmark) || (keys.bare(Key::Slash) && keys.shifted(Key::Slash)) {
        state.show_help = true;
    }
    // ':' is Shift+Semicolon on most layouts; egui reports either depending on
    // whether the browser gave it a logical or a physical key.
    if keys.bare(Key::Colon) || (keys.bare(Key::Semicolon) && keys.shifted(Key::Semicolon)) {
        state.command.show();
    }
}
