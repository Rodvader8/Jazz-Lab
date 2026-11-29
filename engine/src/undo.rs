use crate::graph::{MIXER_CHANNELS, Rack};
use crate::mixer_ui::MixerState;
use crate::song::Song;
use crate::transport::Transport;
use egui::Context;

// Undo/redo (Ctrl+Z / Ctrl+Shift+Z or Ctrl+Y). Snapshot-based, not a command
// pattern: every widget in this codebase mutates its target value in place
// (e.g. `widgets::knob(ui, &mut params[idx], ..)`), so there's no separate
// "old value" available after the fact to build an inverse operation from -
// capturing the whole editable project state before an edit and restoring
// it wholesale is far simpler and matches how project save/load already
// works. Scope is deliberately the same as a saved project (see
// `ProjectRef`/`Project` in project.rs): rack, song, tempo/time-sig/loop/
// click, mixer strips. Pure-UI/session state (selection, fold, scroll
// position, open clip, transport play/position) is excluded - undo restores
// edits, not where you were looking or whether it's playing.

#[derive(Clone, PartialEq)]
pub struct Snapshot {
    pub rack: Rack,
    pub song: Song,
    pub tempo_bpm: f64,
    pub time_sig: (u32, u32),
    pub loop_enabled: bool,
    pub loop_start_beats: f64,
    pub loop_end_beats: f64,
    pub click_enabled: bool,
    pub mixer_levels: [f32; MIXER_CHANNELS],
    pub mixer_pans: [f32; MIXER_CHANNELS],
    pub mixer_mutes: [bool; MIXER_CHANNELS],
    pub mixer_solos: [bool; MIXER_CHANNELS],
    pub mixer_master: f32,
}

impl Snapshot {
    pub fn capture(rack: &Rack, song: &Song, transport: &Transport, mixer: &MixerState) -> Self {
        Self {
            rack: rack.clone(),
            song: song.clone(),
            tempo_bpm: transport.tempo_bpm,
            time_sig: transport.time_sig,
            loop_enabled: transport.loop_enabled,
            loop_start_beats: transport.loop_start_beats,
            loop_end_beats: transport.loop_end_beats,
            click_enabled: transport.click_enabled,
            mixer_levels: mixer.levels,
            mixer_pans: mixer.pans,
            mixer_mutes: mixer.mutes,
            mixer_solos: mixer.solos,
            mixer_master: mixer.master,
        }
    }

    /// Restores every field this snapshot covers. Callers still need to
    /// recompile the graph and push it (+ song, + mixer) to the engine
    /// afterwards - this only updates the UI-side model.
    pub fn apply(self, rack: &mut Rack, song: &mut Song, transport: &mut Transport, mixer: &mut MixerState) {
        *rack = self.rack;
        rack.normalize();
        *song = self.song;
        transport.apply_loaded(
            self.tempo_bpm,
            self.loop_enabled,
            self.loop_start_beats,
            self.loop_end_beats,
            self.click_enabled,
            self.time_sig,
        );
        mixer.levels = self.mixer_levels;
        mixer.pans = self.mixer_pans;
        mixer.mutes = self.mixer_mutes;
        mixer.solos = self.mixer_solos;
        mixer.master = self.mixer_master;
    }
}

const MAX_HISTORY: usize = 100;

#[derive(Default)]
pub struct UndoHistory {
    undo_stack: Vec<Snapshot>,
    redo_stack: Vec<Snapshot>,
    /// State as of just before the currently in-progress edit gesture (a
    /// drag, a click, a keypress) - captured when the gesture starts,
    /// resolved (pushed or discarded) when it ends. `None` while idle.
    pending: Option<Snapshot>,
}

impl UndoHistory {
    /// Call once per frame, before any UI runs. `snapshot` is only invoked
    /// (i.e. only actually clones the project) if a gesture is starting
    /// this frame and none is already pending - an idle or hover-only frame
    /// costs nothing.
    pub fn maybe_capture(&mut self, ctx: &Context, snapshot: impl FnOnce() -> Snapshot) {
        if self.pending.is_some() {
            return;
        }
        let gesture_starting = ctx.input(|i| {
            i.pointer.any_pressed()
                || i.smooth_scroll_delta != egui::Vec2::ZERO
                || i.events.iter().any(|e| matches!(e, egui::Event::Key { pressed: true, .. }))
        });
        if gesture_starting {
            self.pending = Some(snapshot());
        }
    }

    /// Call once per frame, after all UI has run. If a gesture was pending
    /// and the pointer is no longer held down (true immediately for a
    /// plain click or a keyboard-only edit, true the frame after release
    /// for a drag), resolve it: push the pre-gesture snapshot if the
    /// project actually differs from it now, or discard it silently if
    /// nothing changed (e.g. a click that only selected a device).
    pub fn maybe_resolve(&mut self, ctx: &Context, current: impl FnOnce() -> Snapshot) {
        if self.pending.is_none() || ctx.input(|i| i.pointer.any_down()) {
            return;
        }
        let before = self.pending.take().unwrap();
        if before != current() {
            self.undo_stack.push(before);
            if self.undo_stack.len() > MAX_HISTORY {
                self.undo_stack.remove(0);
            }
            self.redo_stack.clear();
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// Pops the most recent undo snapshot, stashing `current` onto the redo
    /// stack so redo can restore it again. Also discards any pending
    /// gesture capture: the click that invoked undo is itself a pointer
    /// press `maybe_capture` already snapshotted as a would-be edit, and
    /// since undo legitimately changes the project, `maybe_resolve` would
    /// otherwise treat that as a real new edit at the end of this frame -
    /// pushing a redundant undo entry and (worse) wiping the redo stack
    /// this call just populated. Caught by testing an actual undo/redo
    /// cycle in the running app, not just the stack logic in isolation.
    pub fn undo(&mut self, current: Snapshot) -> Option<Snapshot> {
        let snap = self.undo_stack.pop()?;
        self.redo_stack.push(current);
        self.pending = None;
        Some(snap)
    }

    /// Pops the most recent redo snapshot, stashing `current` back onto the
    /// undo stack. See `undo`'s doc comment for why `pending` is cleared.
    pub fn redo(&mut self, current: Snapshot) -> Option<Snapshot> {
        let snap = self.redo_stack.pop()?;
        self.undo_stack.push(current);
        self.pending = None;
        Some(snap)
    }

    /// A new/opened/imported project makes prior history meaningless.
    pub fn clear(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.pending = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::DeviceKind;

    fn snap(rack: Rack) -> Snapshot {
        Snapshot {
            rack,
            song: Song::default(),
            tempo_bpm: 120.0,
            time_sig: (4, 4),
            loop_enabled: true,
            loop_start_beats: 0.0,
            loop_end_beats: 32.0,
            click_enabled: true,
            mixer_levels: [0.8; MIXER_CHANNELS],
            mixer_pans: [0.0; MIXER_CHANNELS],
            mixer_mutes: [false; MIXER_CHANNELS],
            mixer_solos: [false; MIXER_CHANNELS],
            mixer_master: 0.8,
        }
    }

    #[test]
    fn undo_then_redo_round_trips_through_the_same_state() {
        let mut history = UndoHistory::default();
        let empty = snap(Rack::new());
        let mut with_synth = Rack::new();
        with_synth.add_device(DeviceKind::Synth);
        let with_synth = snap(with_synth);

        // Editing pushed `empty` as the pre-edit snapshot; current state is
        // now `with_synth`.
        history.undo_stack.push(empty.clone());

        let restored = history.undo(with_synth.clone()).expect("undo available");
        assert!(restored == empty, "undo should restore the pre-edit state");
        assert!(!history.can_undo());
        assert!(history.can_redo());

        let redone = history.redo(empty).expect("redo available");
        assert!(redone == with_synth, "redo should restore the pre-undo state");
        assert!(history.can_undo());
        assert!(!history.can_redo());
    }

    #[test]
    fn clear_drops_both_stacks_and_any_pending_gesture() {
        let mut history = UndoHistory::default();
        history.undo_stack.push(snap(Rack::new()));
        history.redo_stack.push(snap(Rack::new()));
        history.pending = Some(snap(Rack::new()));
        history.clear();
        assert!(!history.can_undo());
        assert!(!history.can_redo());
        assert!(history.pending.is_none());
    }

    /// Regression test for a real bug caught by exercising undo/redo in the
    /// running app (not just this stack logic in isolation): the mouse
    /// click that invokes Undo/Redo is itself a pointer press, which
    /// `maybe_capture` (called earlier the same frame, before
    /// `run_file_action` runs) had already snapshotted as a would-be edit.
    /// Since undo/redo legitimately changes the project, `maybe_resolve` at
    /// the end of that same frame would otherwise see a real difference
    /// and treat it as a brand new edit - pushing a redundant undo entry
    /// and wiping the redo stack `undo()` just populated. `undo`/`redo`
    /// must clear `pending` so `maybe_resolve` has nothing left to do.
    #[test]
    fn undo_and_redo_clear_any_pending_capture_from_their_own_click() {
        let mut history = UndoHistory::default();
        history.undo_stack.push(snap(Rack::new()));
        let mut with_synth = Rack::new();
        with_synth.add_device(DeviceKind::Synth);
        // Simulates `maybe_capture` having fired for the click that
        // invokes undo, snapshotting the pre-undo state as a pending edit.
        history.pending = Some(snap(with_synth.clone()));

        history.undo(snap(with_synth)).expect("undo available");
        assert!(history.pending.is_none(), "undo must discard the click's own pending capture");
        assert!(history.can_redo(), "undo must still populate redo despite the pending capture");

        // Same scenario for redo's own click.
        history.pending = Some(snap(Rack::new()));
        history.redo(snap(Rack::new())).expect("redo available");
        assert!(history.pending.is_none(), "redo must discard the click's own pending capture");
        assert!(history.can_undo(), "redo must still populate undo despite the pending capture");
    }
}
