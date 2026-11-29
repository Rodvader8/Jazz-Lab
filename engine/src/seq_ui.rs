use crate::devices;
use crate::graph::{DeviceId, Rack};
use crate::song::{Clip, Note, Song};
use crate::theme;
use crate::transport::Transport;
use egui::{Color32, Pos2, Rect, RichText, Sense, Stroke, Ui, vec2};

// Sequencer area: track list, arrange area with clips, piano-roll editor.

const PPB: f32 = 28.0; // pixels per beat in the arrange area
const TRACK_H: f32 = 44.0;
const RULER_H: f32 = 22.0;
const LIST_W: f32 = 150.0;

// Piano roll.
const KEY_LO: u8 = 36; // C2
const KEY_HI: u8 = 84; // C6
const ROW_H: f32 = 12.0;
const GUTTER_W: f32 = 44.0;
const EDITOR_H: f32 = 305.0;
const LANE_H: f32 = 52.0;

/// Grid divisions (label, cell length in quarter-note beats). Shared with
/// the transport's SNAP selector.
pub(crate) const GRID_OPTIONS: [(&str, f64); 9] = [
    ("1/4", 1.0),
    ("1/8", 0.5),
    ("1/8T", 1.0 / 3.0),
    ("1/16", 0.25),
    ("1/16T", 1.0 / 6.0),
    ("1/32", 0.125),
    ("1/32T", 1.0 / 12.0),
    ("1/64", 0.0625),
    ("1/64T", 1.0 / 24.0),
];

/// GRID_OPTIONS index matching a track's snap division (falls back to 1/16).
pub(crate) fn grid_index(div: f64) -> usize {
    GRID_OPTIONS
        .iter()
        .position(|(_, d)| (d - div).abs() < 1e-9)
        .unwrap_or(3)
}

enum ClipDrag {
    Move(f64),
    Resize,
}

/// A drag-in-progress on the loop region band in the ruler: resizing one
/// edge (independently, keeping the other fixed - same convention as
/// `NoteDrag::Resize`), or moving the whole region (`Move` holds the grab
/// offset from the region's start, like `ClipDrag::Move`).
enum LoopDrag {
    Move(f64),
    ResizeLeft,
    ResizeRight,
}

/// Minimum loop length in beats - matches the existing clip-length floor.
const MIN_LOOP_BEATS: f64 = 1.0;

/// New (start, end) for a loop-region drag at snapped absolute `beat`,
/// given the drag kind and the region's values at drag-start. Each edge
/// resizes independently (same per-call clamping philosophy as
/// `resize_edge`); a move preserves length and clamps the whole region at 0.
/// `beat` is the raw (unrounded) cursor position - each arm snaps at the
/// point that matches `ClipDrag::Move`'s convention: a grab offset is
/// subtracted BEFORE rounding (so the region's length, not the cursor
/// itself, lands on a whole beat), while a plain edge position rounds
/// directly since there's no offset involved.
fn drag_loop_region(kind: &LoopDrag, beat: f64, start: f64, end: f64) -> (f64, f64) {
    match kind {
        LoopDrag::ResizeLeft => (beat.round().clamp(0.0, end - MIN_LOOP_BEATS), end),
        LoopDrag::ResizeRight => (start, beat.round().max(start + MIN_LOOP_BEATS)),
        LoopDrag::Move(grab) => {
            let len = end - start;
            let new_start = (beat - grab).round().max(0.0);
            (new_start, new_start + len)
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum NoteEdge {
    Left,
    Right,
}

/// Snapshot of one note's (index, orig start, orig length) at drag-start.
type NoteSnapshot = Vec<(usize, f64, f64)>;

/// Trim one edge of a note by `delta` beats, keeping the other edge fixed.
/// Clamped so length never drops below `min_len` and start never goes
/// negative - applied per-note so a uniform group delta (see `drag_note`)
/// can't corrupt a chord whose notes have different lengths.
fn resize_edge(orig_start: f64, orig_length: f64, delta: f64, edge: NoteEdge, min_len: f64) -> (f64, f64) {
    match edge {
        NoteEdge::Left => {
            let end = orig_start + orig_length;
            let new_start = (orig_start + delta).clamp(0.0, end - min_len);
            (new_start, end - new_start)
        }
        NoteEdge::Right => {
            let new_end = (orig_start + orig_length + delta).max(orig_start + min_len);
            (orig_start, new_end - orig_start)
        }
    }
}

/// Move a note by a beat/semitone delta. Each note clamps independently
/// (start >= 0, key within [key_lo, key_hi]) - same "no group-wide
/// distortion, just per-note safety" philosophy as `resize_edge`.
fn move_note(orig_start: f64, orig_key: u8, delta_beat: f64, delta_key: i32, key_lo: u8, key_hi: u8) -> (f64, u8) {
    let new_start = (orig_start + delta_beat).max(0.0);
    let new_key = (orig_key as i32 + delta_key).clamp(key_lo as i32, key_hi as i32) as u8;
    (new_start, new_key)
}

/// A drag-in-progress on one or more notes: resizing an edge, or moving
/// (start + pitch). Both hold a drag-start snapshot so per-frame deltas
/// come from a stable origin rather than accumulating rounding error.
enum NoteDrag {
    Resize(NoteEdge, NoteSnapshot),
    /// `anchor` is the press position; `notes` is (index, orig start, orig key).
    Move { anchor: Pos2, notes: Vec<(usize, f64, u8)> },
}

pub struct SeqUi {
    pub open_clip: Option<(DeviceId, usize)>,
    /// Clip highlighted by a single click (copy/duplicate target).
    pub selected_clip: Option<(DeviceId, usize)>,
    /// Clip clipboard: source device + a deep copy of the clip.
    clipboard: Option<(DeviceId, Clip)>,
    /// Note-level selection (indices into the open clip's notes) and its
    /// clipboard (starts normalised to the earliest note).
    note_selection: Vec<usize>,
    note_clipboard: Vec<Note>,
    /// Whether the most recent Ctrl+C copied notes (vs a whole clip).
    last_copy_notes: bool,
    /// Rubber-band selection anchor while Shift+dragging.
    band: Option<Pos2>,
    /// Tracks editor-target changes to invalidate the note selection.
    last_open: Option<(DeviceId, usize)>,
    drag_clip: Option<(DeviceId, usize, ClipDrag)>,
    /// Loop-region edit in progress on the ruler, see `LoopDrag`.
    drag_loop: Option<LoopDrag>,
    pending_note: Option<(u8, usize)>,
    /// Note edge-resize or body-move in progress, see `NoteDrag`.
    drag_note: Option<NoteDrag>,
    /// Key currently sounding from a click on the piano gutter.
    audition: Option<u8>,
    /// Piano-roll zoom (Ctrl+scroll horizontal, Ctrl+Shift+scroll vertical).
    zoom_x: f32,
    zoom_y: f32,
}

impl Default for SeqUi {
    fn default() -> Self {
        Self {
            open_clip: None,
            selected_clip: None,
            clipboard: None,
            note_selection: Vec::new(),
            note_clipboard: Vec::new(),
            last_copy_notes: false,
            band: None,
            last_open: None,
            drag_clip: None,
            drag_loop: None,
            pending_note: None,
            drag_note: None,
            audition: None,
            zoom_x: 1.0,
            zoom_y: 1.0,
        }
    }
}

impl SeqUi {
    fn open_clip_ref<'s>(&self, song: &'s Song) -> Option<&'s Clip> {
        let (device, ci) = self.open_clip?;
        song.tracks
            .iter()
            .find(|t| t.device == device)
            .and_then(|t| t.clips.get(ci))
    }

    fn open_clip_mut<'s>(&self, song: &'s mut Song) -> Option<&'s mut Clip> {
        let (device, ci) = self.open_clip?;
        song.track_mut(device).and_then(|t| t.clips.get_mut(ci))
    }

    /// Ctrl+C: copy the note selection if there is one, else the
    /// selected/open clip.
    pub fn copy_selected(&mut self, song: &Song) {
        if !self.note_selection.is_empty()
            && let Some(clip) = self.open_clip_ref(song)
        {
            let earliest = self
                .note_selection
                .iter()
                .filter_map(|&i| clip.notes.get(i))
                .map(|n| n.start)
                .fold(f64::MAX, f64::min);
            self.note_clipboard = self
                .note_selection
                .iter()
                .filter_map(|&i| clip.notes.get(i))
                .map(|n| {
                    let mut n = n.clone();
                    n.start -= earliest;
                    n
                })
                .collect();
            self.last_copy_notes = !self.note_clipboard.is_empty();
            if self.last_copy_notes {
                return;
            }
        }
        self.last_copy_notes = false;
        let Some((device, ci)) = self.selected_clip.or(self.open_clip) else {
            return;
        };
        if let Some(clip) = song
            .tracks
            .iter()
            .find(|t| t.device == device)
            .and_then(|t| t.clips.get(ci))
        {
            self.clipboard = Some((device, clip.clone()));
        }
    }

    /// Ctrl+V with notes on the clipboard and an open editor: paste into
    /// the open clip at the playhead (grid-snapped, clip-relative). This is
    /// how notes/chords move to "another part of the song" in this editor
    /// (one part open at a time, Reason-style): copy in part A, open part B
    /// (any track), paste - `note_clipboard` survives switching the open
    /// clip. If the playhead sits past the clip's current end, the clip
    /// grows to fit rather than silently snapping the paste back to 0.
    /// Returns true if it handled the paste.
    pub fn paste_notes(&mut self, song: &mut Song, playhead: f64) -> bool {
        if !self.last_copy_notes || self.note_clipboard.is_empty() {
            return false;
        }
        let div = self
            .open_clip
            .and_then(|(device, _)| song.tracks.iter().find(|t| t.device == device))
            .map(|t| t.snap)
            .unwrap_or_else(crate::song::default_snap);
        let clipboard = self.note_clipboard.clone();
        let Some(clip) = self.open_clip_mut(song) else {
            return false;
        };
        let rel = (playhead - clip.start).max(0.0);
        let at = (rel / div).round() * div;
        let first_new = clip.notes.len();
        let mut end = clip.length;
        for note in clipboard {
            let mut n = note;
            n.start += at;
            end = end.max(n.start + n.length);
            clip.notes.push(n);
        }
        clip.length = end;
        // Select the pasted notes so Delete/copy applies to them.
        self.note_selection = (first_new..clip.notes.len()).collect();
        true
    }

    /// Delete: remove the note selection if any (returns song-changed),
    /// else delete the selected clip.
    pub fn delete_selection(&mut self, song: &mut Song) -> bool {
        if !self.note_selection.is_empty() {
            if let Some(clip) = self.open_clip_mut(song) {
                let mut indices = std::mem::take(&mut self.note_selection);
                indices.sort_unstable_by(|a, b| b.cmp(a));
                for i in indices {
                    if i < clip.notes.len() {
                        clip.notes.remove(i);
                    }
                }
                return true;
            }
            self.note_selection.clear();
        }
        if let Some((device, ci)) = self.selected_clip.take()
            && let Some(track) = song.track_mut(device)
            && ci < track.clips.len()
        {
            track.clips.remove(ci);
            if self.open_clip == Some((device, ci)) {
                self.open_clip = None;
            }
            return true;
        }
        false
    }

    /// Ctrl+V: paste at `at_beats` (bar-snapped by the caller), preferring
    /// the given target track, falling back to the clip's source track.
    /// Returns true if the song changed.
    pub fn paste(
        &mut self,
        song: &mut Song,
        target: Option<DeviceId>,
        at_beats: f64,
    ) -> bool {
        let Some((source, clip)) = &self.clipboard else {
            return false;
        };
        let device = target
            .filter(|d| song.tracks.iter().any(|t| t.device == *d))
            .unwrap_or(*source);
        let Some(track) = song.track_mut(device) else {
            return false;
        };
        let mut pasted = clip.clone();
        pasted.start = at_beats.max(0.0);
        track.clips.push(pasted);
        self.selected_clip = Some((device, track.clips.len() - 1));
        true
    }

    /// Ctrl+D: duplicate the selected (or open) clip right after itself.
    pub fn duplicate_selected(&mut self, song: &mut Song) -> bool {
        let Some((device, ci)) = self.selected_clip.or(self.open_clip) else {
            return false;
        };
        let Some(track) = song.track_mut(device) else {
            return false;
        };
        let Some(clip) = track.clips.get(ci) else {
            return false;
        };
        let mut copy = clip.clone();
        copy.start = clip.start + clip.length;
        track.clips.push(copy);
        self.selected_clip = Some((device, track.clips.len() - 1));
        true
    }

    /// Returns true if the song changed (caller recompiles and pushes it).
    pub fn ui(
        &mut self,
        song: &mut Song,
        rack: &Rack,
        transport: &mut Transport,
        selected: &mut Option<DeviceId>,
        ui: &mut Ui,
    ) -> bool {
        let mut changed = false;

        // Validate editor/selection targets.
        let clip_exists = |target: Option<(DeviceId, usize)>| -> bool {
            target.is_some_and(|(device, idx)| {
                song.tracks
                    .iter()
                    .find(|t| t.device == device)
                    .is_some_and(|t| idx < t.clips.len())
            })
        };
        if !clip_exists(self.open_clip) {
            self.open_clip = None;
        }
        if !clip_exists(self.selected_clip) {
            self.selected_clip = None;
        }
        if self.open_clip != self.last_open {
            self.note_selection.clear();
            self.band = None;
            self.last_open = self.open_clip;
        }

        let editor_open = self.open_clip.is_some();
        let arrange_h = if editor_open {
            (ui.available_height() - EDITOR_H).max(120.0)
        } else {
            ui.available_height()
        };

        ui.allocate_ui(vec2(ui.available_width(), arrange_h), |ui| {
            ui.set_min_height(arrange_h);
            ui.horizontal_top(|ui| {
                changed |= self.track_list(song, rack, selected, arrange_h, ui);
                egui::ScrollArea::horizontal()
                    .id_salt("arrange_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        changed |= self.arrange(song, rack, transport, arrange_h, ui);
                    });
            });
        });

        if editor_open {
            ui.separator();
            changed |= self.editor(song, rack, transport, ui);
        }

        changed
    }

    fn track_list(
        &mut self,
        song: &mut Song,
        rack: &Rack,
        selected: &mut Option<DeviceId>,
        height: f32,
        ui: &mut Ui,
    ) -> bool {
        let mut changed = false;
        ui.vertical(|ui| {
            ui.set_width(LIST_W);
            ui.set_min_height(height);
            ui.add_space(RULER_H);
            if song.tracks.is_empty() {
                ui.label(
                    RichText::new("create an instrument\nto get a track")
                        .size(9.0)
                        .color(theme::TEXT_DIM),
                );
            }
            for track in &mut song.tracks {
                let Some(device) = rack.device(track.device) else {
                    continue;
                };
                let (rect, response) =
                    ui.allocate_exact_size(vec2(LIST_W - 4.0, TRACK_H - 4.0), Sense::click());
                // CV toggle sits at the row's right edge - excluded from
                // the row's own click-to-select below it, same pattern as
                // rack_ui.rs's fold arrow vs. its background click (two
                // overlapping raw Sense::click() regions don't resolve by
                // z-order on their own).
                // 44x20 matches widgets::toggle_button's own min_size exactly,
                // so the button fills this rect with no overflow/clipping.
                let cv_rect = Rect::from_center_size(
                    rect.right_center() + vec2(-24.0, 0.0),
                    vec2(44.0, 20.0),
                );
                let click_pos = ui.input(|i| i.pointer.interact_pos());
                if response.clicked() && !click_pos.is_some_and(|p| cv_rect.contains(p)) {
                    *selected = Some(track.device);
                }
                let is_selected = *selected == Some(track.device);
                let painter = ui.painter();
                painter.rect_filled(
                    rect,
                    3.0,
                    if is_selected {
                        theme::PANEL_BG.linear_multiply(1.6)
                    } else {
                        theme::PANEL_BG
                    },
                );
                if is_selected {
                    painter.rect_stroke(
                        rect,
                        3.0,
                        Stroke::new(1.0, theme::ACCENT),
                        egui::StrokeKind::Inside,
                    );
                }
                painter.rect_filled(
                    Rect::from_min_size(rect.min + vec2(4.0, 4.0), vec2(6.0, rect.height() - 8.0)),
                    2.0,
                    devices::panel_color(device.kind).linear_multiply(1.8),
                );
                painter.text(
                    rect.min + vec2(16.0, rect.height() / 2.0),
                    egui::Align2::LEFT_CENTER,
                    match &device.custom_name {
                        Some(_) => device.display_name().to_string(),
                        None => format!("{} {}", devices::name(device.kind), track.device),
                    },
                    egui::FontId::proportional(11.0),
                    theme::TEXT,
                );
                let mut cv_on = track.via_cv;
                let mut cv_child = ui.new_child(egui::UiBuilder::new().max_rect(cv_rect));
                if crate::widgets::toggle_button(&mut cv_child, &mut cv_on, "CV")
                    .on_hover_text(
                        "Deliver this track's notes as a SEQ CV/GATE signal instead of \
                         directly - monophonic (last note wins), for testing/using a Player \
                         or another CV device cabled into the target's SEQ CV/GATE input",
                    )
                    .changed()
                {
                    track.via_cv = cv_on;
                    changed = true;
                }
                ui.add_space(4.0);
            }
        });
        changed
    }

    fn arrange(
        &mut self,
        song: &mut Song,
        rack: &Rack,
        transport: &mut Transport,
        height: f32,
        ui: &mut Ui,
    ) -> bool {
        let mut changed = false;
        let last_end = song
            .tracks
            .iter()
            .flat_map(|t| t.clips.iter().map(|c| c.start + c.length))
            .fold(transport.loop_end_beats, f64::max);
        let content_beats = ((last_end / 16.0).ceil() * 16.0 + 32.0).max(64.0);
        let size = vec2(
            content_beats as f32 * PPB,
            height.max(RULER_H + song.tracks.len() as f32 * TRACK_H),
        );
        let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
        let painter = ui.painter();
        let to_x = |beat: f64| rect.left() + beat as f32 * PPB;
        let to_beat = |x: f32| ((x - rect.left()) / PPB) as f64;

        painter.rect_filled(rect, 0.0, theme::APP_BG);

        // Ruler.
        let ruler = Rect::from_min_size(rect.min, vec2(rect.width(), RULER_H));
        painter.rect_filled(ruler, 0.0, theme::PANEL_EDGE);
        // Loop region band.
        painter.rect_filled(
            Rect::from_min_max(
                Pos2::new(to_x(transport.loop_start_beats), ruler.top() + 2.0),
                Pos2::new(to_x(transport.loop_end_beats), ruler.bottom() - 2.0),
            ),
            2.0,
            theme::ACCENT.linear_multiply(0.25),
        );
        let bar_beats = transport.bar_beats();
        let bars = (content_beats / bar_beats) as usize;
        for bar in 0..=bars {
            let x = to_x(bar as f64 * bar_beats);
            painter.line_segment(
                [Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())],
                Stroke::new(1.0, Color32::from_white_alpha(if bar % 4 == 0 { 22 } else { 10 })),
            );
            painter.text(
                Pos2::new(x + 4.0, ruler.center().y),
                egui::Align2::LEFT_CENTER,
                format!("{}", bar + 1),
                egui::FontId::proportional(9.0),
                theme::TEXT_DIM,
            );
        }

        // Track rows and clips.
        for (row, track) in song.tracks.iter().enumerate() {
            let top = rect.top() + RULER_H + row as f32 * TRACK_H;
            if row % 2 == 1 {
                painter.rect_filled(
                    Rect::from_min_size(
                        Pos2::new(rect.left(), top),
                        vec2(rect.width(), TRACK_H),
                    ),
                    0.0,
                    Color32::from_white_alpha(4),
                );
            }
            let color = rack
                .device(track.device)
                .map(|d| devices::panel_color(d.kind))
                .unwrap_or(theme::PANEL_BG);
            for (ci, clip) in track.clips.iter().enumerate() {
                let clip_rect = Rect::from_min_max(
                    Pos2::new(to_x(clip.start), top + 3.0),
                    Pos2::new(to_x(clip.start + clip.length), top + TRACK_H - 3.0),
                );
                let is_open = self.open_clip == Some((track.device, ci));
                let is_selected = self.selected_clip == Some((track.device, ci));
                painter.rect_filled(clip_rect, 3.0, color.linear_multiply(2.2));
                let stroke = if is_open {
                    Stroke::new(1.0, theme::ACCENT)
                } else if is_selected {
                    Stroke::new(1.5, Color32::from_white_alpha(180))
                } else {
                    Stroke::new(1.0, theme::PANEL_EDGE)
                };
                painter.rect_stroke(clip_rect, 3.0, stroke, egui::StrokeKind::Inside);
                // Mini note preview.
                for note in &clip.notes {
                    let nx = to_x(clip.start + note.start);
                    let frac = 1.0 - (note.key.saturating_sub(KEY_LO)) as f32
                        / (KEY_HI - KEY_LO) as f32;
                    let ny = clip_rect.top() + 4.0 + frac * (clip_rect.height() - 8.0);
                    painter.line_segment(
                        [
                            Pos2::new(nx, ny),
                            Pos2::new(nx + (note.length as f32 * PPB).max(2.0), ny),
                        ],
                        Stroke::new(1.5, Color32::from_white_alpha(120)),
                    );
                }
            }
        }

        // Playhead.
        let px = to_x(transport.position_beats);
        painter.line_segment(
            [Pos2::new(px, rect.top()), Pos2::new(px, rect.bottom())],
            Stroke::new(1.5, theme::PLAY_GREEN),
        );

        // -- Interaction --
        let pointer = response.interact_pointer_pos();
        let hit = |song: &Song, pos: Pos2| -> Option<(usize, usize)> {
            let row = ((pos.y - rect.top() - RULER_H) / TRACK_H).floor() as isize;
            if row < 0 || row as usize >= song.tracks.len() {
                return None;
            }
            let beat = to_beat(pos.x);
            let track = &song.tracks[row as usize];
            track
                .clips
                .iter()
                .position(|c| beat >= c.start && beat < c.start + c.length)
                .map(|ci| (row as usize, ci))
        };

        if let Some(pos) = pointer {
            let in_ruler = pos.y < rect.top() + RULER_H;

            // Loop region editing: drag an edge to resize independently
            // (matching NoteDrag::Resize's philosophy), drag the body to
            // move both ends together (matching ClipDrag::Move). Hit-tested
            // before the plain ruler-seek below, which only fires when a
            // drag/click ISN'T grabbing the loop band - so clicking
            // elsewhere in the ruler still seeks exactly as before.
            let loop_left_x = to_x(transport.loop_start_beats);
            let loop_right_x = to_x(transport.loop_end_beats);
            const EDGE_PX: f32 = 7.0;
            if in_ruler {
                let near_left = (pos.x - loop_left_x).abs() < EDGE_PX;
                let near_right = (pos.x - loop_right_x).abs() < EDGE_PX;
                if near_left || near_right {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                } else if pos.x > loop_left_x && pos.x < loop_right_x {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
                }
                if response.drag_started() && self.drag_loop.is_none() {
                    // Classify by where the drag actually BEGAN, not by
                    // `pos` (the current frame's pointer position): egui
                    // only reports `drag_started` after the pointer has
                    // already moved a few pixels past its own drag
                    // threshold, so by then `pos` may have drifted outside
                    // the edge-detection band even for a press that started
                    // right on the edge.
                    let press = ui.input(|i| i.pointer.press_origin()).unwrap_or(pos);
                    let near_left = (press.x - loop_left_x).abs() < EDGE_PX;
                    let near_right = (press.x - loop_right_x).abs() < EDGE_PX;
                    self.drag_loop = if near_left {
                        Some(LoopDrag::ResizeLeft)
                    } else if near_right {
                        Some(LoopDrag::ResizeRight)
                    } else if press.x > loop_left_x && press.x < loop_right_x {
                        Some(LoopDrag::Move(to_beat(press.x) - transport.loop_start_beats))
                    } else {
                        None
                    };
                }
            }
            if let Some(kind) = &self.drag_loop {
                if response.dragged() {
                    ui.ctx().set_cursor_icon(match kind {
                        LoopDrag::Move(_) => egui::CursorIcon::Grabbing,
                        LoopDrag::ResizeLeft | LoopDrag::ResizeRight => {
                            egui::CursorIcon::ResizeHorizontal
                        }
                    });
                    (transport.loop_start_beats, transport.loop_end_beats) = drag_loop_region(
                        kind,
                        to_beat(pos.x),
                        transport.loop_start_beats,
                        transport.loop_end_beats,
                    );
                    transport.push_loop();
                }
                if response.drag_stopped() {
                    self.drag_loop = None;
                }
            }

            if in_ruler
                && (response.clicked() || response.dragged())
                && self.drag_loop.is_none()
            {
                transport.seek(to_beat(pos.x).max(0.0).floor());
            }

            // Single click selects a clip (copy/duplicate target).
            if response.clicked() && !in_ruler {
                self.selected_clip =
                    hit(song, pos).map(|(row, ci)| (song.tracks[row].device, ci));
            }

            if response.double_clicked() {
                if let Some((row, ci)) = hit(song, pos) {
                    self.open_clip = Some((song.tracks[row].device, ci));
                } else if !in_ruler {
                    let row = ((pos.y - rect.top() - RULER_H) / TRACK_H).floor() as usize;
                    if row < song.tracks.len() {
                        let start = (to_beat(pos.x) / bar_beats).floor() * bar_beats;
                        let device = song.tracks[row].device;
                        song.tracks[row].clips.push(Clip {
                            start: start.max(0.0),
                            length: bar_beats,
                            notes: Vec::new(),
                        });
                        self.open_clip = Some((device, song.tracks[row].clips.len() - 1));
                        changed = true;
                    }
                }
            }

            // Hovering a clip's right edge = resize handle.
            let near_right_edge = |song: &Song, row: usize, ci: usize, x: f32| -> bool {
                let clip = &song.tracks[row].clips[ci];
                (to_x(clip.start + clip.length) - x).abs() < 7.0
            };
            if !in_ruler
                && let Some((row, ci)) = hit(song, pos)
                && near_right_edge(song, row, ci, pos.x)
            {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            }

            if response.drag_started()
                && !in_ruler
                && let Some((row, ci)) = hit(song, pos)
            {
                let device = song.tracks[row].device;
                let kind = if near_right_edge(song, row, ci, pos.x) {
                    ClipDrag::Resize
                } else {
                    ClipDrag::Move(to_beat(pos.x) - song.tracks[row].clips[ci].start)
                };
                self.drag_clip = Some((device, ci, kind));
            }
            if let Some((device, ci, kind)) = &self.drag_clip {
                if response.dragged()
                    && let Some(track) = song.track_mut(*device)
                    && let Some(clip) = track.clips.get_mut(*ci)
                {
                    match kind {
                        ClipDrag::Move(grab) => {
                            clip.start = ((to_beat(pos.x) - grab).round()).max(0.0);
                        }
                        ClipDrag::Resize => {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                            clip.length =
                                (to_beat(pos.x) - clip.start).round().max(1.0);
                        }
                    }
                }
                if response.drag_stopped() {
                    self.drag_clip = None;
                    changed = true;
                }
            }

            if response.secondary_clicked()
                && let Some((row, ci)) = hit(song, pos)
            {
                let device = song.tracks[row].device;
                song.tracks[row].clips.remove(ci);
                if self.open_clip == Some((device, ci)) {
                    self.open_clip = None;
                }
                changed = true;
            }
        }

        changed
    }

    fn editor(
        &mut self,
        song: &mut Song,
        rack: &Rack,
        transport: &mut Transport,
        ui: &mut Ui,
    ) -> bool {
        let mut changed = false;
        let Some((device, ci)) = self.open_clip else {
            return false;
        };
        let device_name = rack
            .device(device)
            .map(|d| d.display_name())
            .unwrap_or("?");

        ui.horizontal(|ui| {
            ui.add_space(6.0);
            let bar_beats = transport.bar_beats();
            let Some(track) = song.track_mut(device) else {
                return;
            };
            let clip = &mut track.clips[ci];
            ui.label(
                RichText::new(format!(
                    "EDIT: {} - bar {} - {:.3} bars long",
                    device_name,
                    (clip.start / bar_beats) as u64 + 1,
                    clip.length / bar_beats,
                ))
                .size(10.0)
                .color(theme::TEXT_DIM),
            );
            ui.add_space(8.0);
            // Clip length in whole bars (right-edge drag in the arrange
            // area gives beat-level control).
            if ui
                .button(RichText::new("+BAR").size(9.0))
                .on_hover_text("Lengthen clip by one bar")
                .clicked()
            {
                clip.length += bar_beats;
                changed = true;
            }
            if ui
                .button(RichText::new("-BAR").size(9.0))
                .on_hover_text("Shorten clip by one bar")
                .clicked()
            {
                clip.length = (clip.length - bar_beats).max(1.0);
                changed = true;
            }
            ui.add_space(8.0);
            ui.label(RichText::new("GRID").size(9.0).color(theme::TEXT_DIM));
            // Per-track snap: shared with the transport's SNAP selector.
            let mut grid = grid_index(track.snap);
            egui::ComboBox::from_id_salt("piano_roll_grid")
                .selected_text(GRID_OPTIONS[grid].0)
                .width(64.0)
                .show_ui(ui, |ui| {
                    for (i, (label, _)) in GRID_OPTIONS.iter().enumerate() {
                        ui.selectable_value(&mut grid, i, *label);
                    }
                });
            track.snap = GRID_OPTIONS[grid].1;
            ui.add_space(8.0);
            ui.label(RichText::new("ZOOM").size(9.0).color(theme::TEXT_DIM));
            ui.add(
                egui::DragValue::new(&mut self.zoom_x)
                    .range(0.25..=4.0)
                    .speed(0.02)
                    .prefix("H ")
                    .fixed_decimals(2),
            )
            .on_hover_text("Horizontal zoom (Ctrl+scroll over the grid)");
            ui.add(
                egui::DragValue::new(&mut self.zoom_y)
                    .range(0.5..=2.5)
                    .speed(0.02)
                    .prefix("V ")
                    .fixed_decimals(2),
            )
            .on_hover_text("Vertical zoom (Ctrl+Shift+scroll over the grid)");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("CLOSE").clicked() {
                    self.open_clip = None;
                }
            });
        });
        if self.open_clip.is_none() {
            return false;
        }

        // Grid geometry, shared by the note grid and the velocity lane.
        let (div, clip_length) = song
            .track_mut(device)
            .map(|t| (t.snap, t.clips[ci].length))
            .unwrap_or((crate::song::default_snap(), 4.0));
        // Cell width scales with the division and zoom but never collapses.
        let cell_w = (((80.0 * div) as f32).max(9.0) * self.zoom_x).max(4.0);
        let row_h = ROW_H * self.zoom_y;
        let px_per_beat = cell_w / div as f32;
        let cols = (clip_length / div).ceil() as usize;
        let content_w = GUTTER_W + cols as f32 * cell_w;

        let scroll_out = egui::ScrollArea::both()
            .id_salt("piano_roll")
            .max_height(EDITOR_H - 34.0 - LANE_H)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let Some(track) = song.track_mut(device) else {
                    return;
                };
                let clip = &mut track.clips[ci];
                let rows = (KEY_HI - KEY_LO + 1) as usize;
                let size = vec2(
                    GUTTER_W + cols as f32 * cell_w,
                    rows as f32 * row_h,
                );
                let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
                let painter = ui.painter();
                let grid_left = rect.left() + GUTTER_W;

                // Rows (top = KEY_HI) with a playable piano-key gutter on
                // the left - click a key to audition it on this device.
                for r in 0..rows {
                    let key = KEY_HI - r as u8;
                    let top = rect.top() + r as f32 * row_h;
                    let is_black = matches!(key % 12, 1 | 3 | 6 | 8 | 10);
                    painter.rect_filled(
                        Rect::from_min_size(
                            Pos2::new(grid_left, top),
                            vec2(rect.width() - GUTTER_W, row_h),
                        ),
                        0.0,
                        if is_black {
                            Color32::from_rgb(26, 27, 30)
                        } else {
                            Color32::from_rgb(32, 34, 38)
                        },
                    );

                    // The key itself.
                    let pressed = self.audition == Some(key);
                    let key_fill = if pressed {
                        theme::ACCENT
                    } else if is_black {
                        Color32::from_rgb(22, 23, 26)
                    } else {
                        Color32::from_rgb(222, 220, 214)
                    };
                    painter.rect_filled(
                        Rect::from_min_max(
                            Pos2::new(rect.left(), top + 0.5),
                            Pos2::new(grid_left - 2.0, top + row_h - 0.5),
                        ),
                        1.0,
                        key_fill,
                    );
                    if key.is_multiple_of(12) {
                        painter.text(
                            Pos2::new(grid_left - 5.0, top + row_h / 2.0),
                            egui::Align2::RIGHT_CENTER,
                            format!("C{}", key / 12 - 1),
                            egui::FontId::proportional(8.0),
                            if pressed {
                                Color32::WHITE
                            } else {
                                Color32::from_rgb(70, 70, 74)
                            },
                        );
                        painter.line_segment(
                            [
                                Pos2::new(grid_left, top),
                                Pos2::new(rect.right(), top),
                            ],
                            Stroke::new(1.0, Color32::from_white_alpha(18)),
                        );
                    }
                }

                // Gutter audition: press to hear, drag for glissando.
                let key_at_gutter = |pos: Pos2| -> Option<u8> {
                    if pos.x < rect.left() || pos.x >= grid_left - 2.0 {
                        return None;
                    }
                    let row = ((pos.y - rect.top()) / row_h).floor();
                    (row >= 0.0 && (row as usize) < rows).then(|| KEY_HI - row as u8)
                };
                if ui.input(|i| i.pointer.primary_down())
                    && let Some(pos) = response.interact_pointer_pos()
                    && let Some(key) = key_at_gutter(pos)
                    && self.audition != Some(key)
                {
                    if let Some(engine) = transport.engine_mut() {
                        if let Some(old) = self.audition {
                            engine.send(crate::engine::Command::NoteOff {
                                device,
                                note: old,
                            });
                        }
                        engine.send(crate::engine::Command::NoteOn {
                            device,
                            note: key,
                            velocity: 1.0,
                        });
                    }
                    self.audition = Some(key);
                }
                if ui.input(|i| i.pointer.primary_released())
                    && let Some(old) = self.audition.take()
                    && let Some(engine) = transport.engine_mut()
                {
                    engine.send(crate::engine::Command::NoteOff { device, note: old });
                }
                // Column grid: cells light, signature beats stronger,
                // bars strongest (classified by each column's beat value,
                // so triplet grids still show true beat/bar lines).
                let bar_beats = transport.bar_beats();
                let unit = 4.0 / transport.time_sig.1.max(1) as f64;
                let on_multiple = |beat: f64, of: f64| -> bool {
                    let r = (beat / of).round();
                    (beat - r * of).abs() < 1e-6
                };
                for c in 0..=cols {
                    let beat = c as f64 * div;
                    let x = grid_left + c as f32 * cell_w;
                    let alpha = if on_multiple(beat, bar_beats) {
                        40
                    } else if on_multiple(beat, unit) {
                        20
                    } else {
                        8
                    };
                    painter.line_segment(
                        [Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())],
                        Stroke::new(1.0, Color32::from_white_alpha(alpha)),
                    );
                }

                // Notes (positioned by beats, so they stay put when the
                // grid selection changes). Brightness tracks velocity;
                // selected notes get a white outline.
                let note_rect_of = |note: &Note| -> Rect {
                    let r = (KEY_HI - note.key) as f32;
                    Rect::from_min_size(
                        Pos2::new(
                            grid_left + note.start as f32 * px_per_beat,
                            rect.top() + r * row_h + 1.0,
                        ),
                        vec2(note.length as f32 * px_per_beat - 1.0, row_h - 2.0),
                    )
                };
                for (ni, note) in clip.notes.iter().enumerate() {
                    let note_rect = note_rect_of(note);
                    painter.rect_filled(
                        note_rect,
                        2.0,
                        theme::ACCENT.linear_multiply(0.3 + 0.7 * note.velocity),
                    );
                    if self.note_selection.contains(&ni) {
                        painter.rect_stroke(
                            note_rect,
                            2.0,
                            Stroke::new(1.5, Color32::from_white_alpha(220)),
                            egui::StrokeKind::Outside,
                        );
                    }
                }

                // Playhead within clip.
                let rel = transport.position_beats - clip.start;
                if rel >= 0.0 && rel <= clip.length {
                    let x = grid_left + rel as f32 * px_per_beat;
                    painter.line_segment(
                        [Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())],
                        Stroke::new(1.5, theme::PLAY_GREEN),
                    );
                }

                // Ctrl+scroll zooms horizontally, Ctrl+Shift vertically.
                if response.hovered() {
                    let (zoom, shift) = ui.input(|i| (i.zoom_delta(), i.modifiers.shift));
                    if zoom != 1.0 {
                        if shift {
                            self.zoom_y = (self.zoom_y * zoom).clamp(0.5, 2.5);
                        } else {
                            self.zoom_x = (self.zoom_x * zoom).clamp(0.25, 4.0);
                        }
                    }
                }

                // -- Interaction --
                let cell_at = |pos: Pos2| -> Option<(u8, usize)> {
                    if pos.x < grid_left {
                        return None;
                    }
                    let col = ((pos.x - grid_left) / cell_w).floor() as usize;
                    let row = ((pos.y - rect.top()) / row_h).floor() as usize;
                    (col < cols && row < rows).then(|| (KEY_HI - row as u8, col))
                };
                let note_at = |clip: &Clip, key: u8, col: usize| -> Option<usize> {
                    // Probe the cell's midpoint so any note overlapping the
                    // clicked cell is found regardless of grid alignment.
                    let beat = (col as f64 + 0.5) * div;
                    clip.notes.iter().position(|n| {
                        n.key == key && beat >= n.start && beat < n.start + n.length
                    })
                };
                // Hit-test a note's left/right edge (resize handle) within
                // a small pixel margin - checked before falling back to
                // note_at's whole-note hit test.
                const EDGE_PX: f32 = 5.0;
                let edge_at = |clip: &Clip, pos: Pos2| -> Option<(usize, NoteEdge)> {
                    let row = ((pos.y - rect.top()) / row_h).floor();
                    if row < 0.0 || row as usize >= rows {
                        return None;
                    }
                    let key = KEY_HI - row as u8;
                    clip.notes.iter().enumerate().find_map(|(ni, note)| {
                        if note.key != key {
                            return None;
                        }
                        let nr = note_rect_of(note);
                        if (pos.x - nr.left()).abs() <= EDGE_PX {
                            Some((ni, NoteEdge::Left))
                        } else if (pos.x - nr.right()).abs() <= EDGE_PX {
                            Some((ni, NoteEdge::Right))
                        } else {
                            None
                        }
                    })
                };

                let pointer = response.interact_pointer_pos();
                if let Some(pos) = pointer {
                    let pressed = ui.input(|i| i.pointer.primary_pressed());
                    let released = ui.input(|i| i.pointer.primary_released());
                    let shift = ui.input(|i| i.modifiers.shift);

                    let cursor = match &self.drag_note {
                        Some(NoteDrag::Resize(..)) => Some(egui::CursorIcon::ResizeHorizontal),
                        Some(NoteDrag::Move { .. }) => Some(egui::CursorIcon::Grabbing),
                        None if shift => None,
                        None if edge_at(clip, pos).is_some() => {
                            Some(egui::CursorIcon::ResizeHorizontal)
                        }
                        None if cell_at(pos)
                            .is_some_and(|(key, col)| note_at(clip, key, col).is_some()) =>
                        {
                            Some(egui::CursorIcon::Grab)
                        }
                        None => None,
                    };
                    if let Some(cursor) = cursor {
                        ui.ctx().set_cursor_icon(cursor);
                    }

                    // Shift: rubber-band selection (or click-toggle).
                    if shift && pressed && pos.x >= grid_left {
                        self.band = Some(pos);
                    }
                    if let Some(anchor) = self.band {
                        let band_rect = Rect::from_two_pos(anchor, pos);
                        painter.rect_stroke(
                            band_rect,
                            0.0,
                            Stroke::new(1.0, theme::ACCENT),
                            egui::StrokeKind::Outside,
                        );
                        painter.rect_filled(
                            band_rect,
                            0.0,
                            theme::ACCENT.linear_multiply(0.12),
                        );
                        if released {
                            self.band = None;
                            if band_rect.width() < 4.0 && band_rect.height() < 4.0 {
                                // Click-toggle a single note.
                                if let Some((key, col)) = cell_at(pos)
                                    && let Some(ni) = note_at(clip, key, col)
                                {
                                    if let Some(at) =
                                        self.note_selection.iter().position(|&i| i == ni)
                                    {
                                        self.note_selection.remove(at);
                                    } else {
                                        self.note_selection.push(ni);
                                    }
                                }
                            } else {
                                self.note_selection = clip
                                    .notes
                                    .iter()
                                    .enumerate()
                                    .filter(|(_, n)| {
                                        band_rect.intersects(note_rect_of(n))
                                    })
                                    .map(|(i, _)| i)
                                    .collect();
                            }
                        }
                    }

                    if !shift && self.band.is_none() && pressed {
                        if let Some((ni, edge)) = edge_at(clip, pos) {
                            // Grabbing an edge inside a multi-note selection
                            // trims the whole group together; otherwise it
                            // trims (and selects) just this one note.
                            let affected = if self.note_selection.len() > 1
                                && self.note_selection.contains(&ni)
                            {
                                self.note_selection.clone()
                            } else {
                                self.note_selection = vec![ni];
                                vec![ni]
                            };
                            let snapshot = affected
                                .into_iter()
                                .filter_map(|i| clip.notes.get(i).map(|n| (i, n.start, n.length)))
                                .collect();
                            self.drag_note = Some(NoteDrag::Resize(edge, snapshot));
                        } else if let Some((key, col)) = cell_at(pos) {
                            if let Some(ni) = note_at(clip, key, col) {
                                // Select (preserving a multi-selection this
                                // note belongs to) and arm a move - a plain
                                // click with no drag is a zero-delta move,
                                // so this is also how you select a note.
                                // To delete: select, then Delete/Backspace.
                                let affected = if self.note_selection.len() > 1
                                    && self.note_selection.contains(&ni)
                                {
                                    self.note_selection.clone()
                                } else {
                                    self.note_selection = vec![ni];
                                    vec![ni]
                                };
                                let snapshot = affected
                                    .into_iter()
                                    .filter_map(|i| clip.notes.get(i).map(|n| (i, n.start, n.key)))
                                    .collect();
                                self.drag_note = Some(NoteDrag::Move { anchor: pos, notes: snapshot });
                            } else {
                                self.pending_note = Some((key, col));
                            }
                        }
                    }
                    // Apply an in-progress edge trim or note move.
                    if let Some(drag) = &self.drag_note {
                        match drag {
                            // Same beat delta for every affected note
                            // (derived from the grabbed note's snapped
                            // edge), each clamped independently so a chord
                            // with differing note lengths can't be
                            // corrupted.
                            NoteDrag::Resize(edge, snapshot) => {
                                let edge = *edge;
                                if let Some(&(_, primary_start, primary_length)) = snapshot.first() {
                                    let pointer_beat = ((pos.x - grid_left) / px_per_beat) as f64;
                                    let snapped = (pointer_beat / div).round() * div;
                                    let primary_end = primary_start + primary_length;
                                    let delta = match edge {
                                        NoteEdge::Left => {
                                            snapped.clamp(0.0, primary_end - div) - primary_start
                                        }
                                        NoteEdge::Right => {
                                            snapped.max(primary_start + div) - primary_end
                                        }
                                    };
                                    for &(ni, orig_start, orig_length) in snapshot {
                                        if let Some(note) = clip.notes.get_mut(ni) {
                                            let (new_start, new_length) =
                                                resize_edge(orig_start, orig_length, delta, edge, div);
                                            note.start = new_start;
                                            note.length = new_length;
                                        }
                                    }
                                }
                            }
                            // Same beat/semitone delta for every affected
                            // note (from the press point to the current
                            // pointer position), each clamped independently
                            // (start >= 0, key in range).
                            NoteDrag::Move { anchor, notes } => {
                                let delta_beat = (((pos.x - anchor.x) / px_per_beat) as f64
                                    / div)
                                    .round()
                                    * div;
                                let delta_key = ((anchor.y - pos.y) / row_h).round() as i32;
                                for &(ni, orig_start, orig_key) in notes {
                                    if let Some(note) = clip.notes.get_mut(ni) {
                                        let (new_start, new_key) = move_note(
                                            orig_start, orig_key, delta_beat, delta_key, KEY_LO, KEY_HI,
                                        );
                                        note.start = new_start;
                                        note.key = new_key;
                                    }
                                }
                            }
                        }
                        if released {
                            self.drag_note = None;
                            changed = true;
                        }
                    }
                    // Preview while dragging out a new note.
                    if let Some((key, start_col)) = self.pending_note {
                        let end_col = cell_at(pos).map(|(_, c)| c).unwrap_or(start_col);
                        let (a, b) = (start_col.min(end_col), start_col.max(end_col));
                        let r = (KEY_HI - key) as f32;
                        painter.rect_filled(
                            Rect::from_min_size(
                                Pos2::new(
                                    grid_left + a as f32 * cell_w,
                                    rect.top() + r * row_h + 1.0,
                                ),
                                vec2((b - a + 1) as f32 * cell_w - 1.0, row_h - 2.0),
                            ),
                            2.0,
                            theme::ACCENT.linear_multiply(0.6),
                        );
                        if released {
                            clip.notes.push(Note {
                                key,
                                start: a as f64 * div,
                                length: (b - a + 1) as f64 * div,
                                velocity: 1.0,
                            });
                            self.pending_note = None;
                            self.note_selection.clear();
                            changed = true;
                        }
                    }
                    if response.secondary_clicked()
                        && let Some((key, col)) = cell_at(pos)
                        && let Some(ni) = note_at(clip, key, col)
                    {
                        clip.notes.remove(ni);
                        self.note_selection.clear();
                        changed = true;
                    }
                }
                if ui.input(|i| i.pointer.primary_released()) {
                    self.pending_note = None;
                    self.drag_note = None;
                }
            });

        // -- Velocity lane, horizontally synced with the grid --
        let scroll_x = scroll_out.state.offset.x;
        egui::ScrollArea::horizontal()
            .id_salt("velocity_lane")
            .horizontal_scroll_offset(scroll_x)
            .max_height(LANE_H)
            .auto_shrink([false, false])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                let Some(track) = song.track_mut(device) else {
                    return;
                };
                let clip = &mut track.clips[ci];
                let (rect, response) =
                    ui.allocate_exact_size(vec2(content_w, LANE_H - 4.0), Sense::click_and_drag());
                let painter = ui.painter();
                painter.rect_filled(rect, 0.0, Color32::from_rgb(20, 21, 24));
                painter.text(
                    Pos2::new(rect.left() + 4.0, rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    "VEL",
                    egui::FontId::proportional(8.0),
                    theme::TEXT_DIM,
                );
                let grid_left = rect.left() + GUTTER_W;

                for note in &clip.notes {
                    let x = grid_left + note.start as f32 * px_per_beat;
                    let h = note.velocity.clamp(0.05, 1.0) * (rect.height() - 4.0);
                    let w = (note.length as f32 * px_per_beat - 2.0).clamp(2.0, 9.0);
                    painter.rect_filled(
                        Rect::from_min_max(
                            Pos2::new(x, rect.bottom() - 2.0 - h),
                            Pos2::new(x + w, rect.bottom() - 2.0),
                        ),
                        1.0,
                        theme::ACCENT.linear_multiply(0.3 + 0.7 * note.velocity),
                    );
                }

                // Drag in the lane to set the velocity of the nearest note.
                if (response.dragged() || response.clicked())
                    && let Some(pos) = response.interact_pointer_pos()
                {
                    let beat = ((pos.x - grid_left) / px_per_beat) as f64;
                    let vel =
                        (1.0 - (pos.y - rect.top() - 2.0) / (rect.height() - 4.0)).clamp(0.05, 1.0);
                    let reach = div.max(0.125);
                    if let Some(note) = clip
                        .notes
                        .iter_mut()
                        .filter(|n| (n.start - beat).abs() < reach)
                        .min_by(|a, b| {
                            (a.start - beat)
                                .abs()
                                .partial_cmp(&(b.start - beat).abs())
                                .unwrap()
                        })
                        && (note.velocity - vel).abs() > 1e-3
                    {
                        note.velocity = vel;
                        changed = true;
                    }
                }
            });

        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::song::Track;

    #[test]
    fn resize_edge_left_trims_start_and_clamps_to_min_len() {
        // Note spans [2, 6) (start=2, length=4). Trim the left edge in by
        // 1 beat: start moves to 3, length shrinks to 3, end (6) unchanged.
        let (start, length) = resize_edge(2.0, 4.0, 1.0, NoteEdge::Left, 0.25);
        assert_eq!((start, start + length), (3.0, 6.0));

        // A delta that would collapse the note past min_len clamps instead.
        let (start, length) = resize_edge(2.0, 4.0, 10.0, NoteEdge::Left, 0.25);
        assert_eq!(length, 0.25);
        assert_eq!(start + length, 6.0); // end still fixed

        // A delta that would push start negative clamps to 0.
        let (start, _) = resize_edge(2.0, 4.0, -5.0, NoteEdge::Left, 0.25);
        assert_eq!(start, 0.0);
    }

    #[test]
    fn resize_edge_right_trims_end_and_clamps_to_min_len() {
        // Note spans [2, 6). Extend the right edge out by 2 beats: end
        // moves to 8, start (2) unchanged.
        let (start, length) = resize_edge(2.0, 4.0, 2.0, NoteEdge::Right, 0.25);
        assert_eq!((start, start + length), (2.0, 8.0));

        // A delta that would collapse the note past min_len clamps instead.
        let (start, length) = resize_edge(2.0, 4.0, -10.0, NoteEdge::Right, 0.25);
        assert_eq!(start, 2.0);
        assert_eq!(length, 0.25);
    }

    #[test]
    fn move_note_shifts_time_and_pitch_together() {
        let (start, key) = move_note(2.0, 60, 1.5, 3, KEY_LO, KEY_HI);
        assert_eq!((start, key), (3.5, 63));
    }

    #[test]
    fn move_note_clamps_start_to_zero_and_key_to_range() {
        // A large negative beat delta clamps start at 0, not negative.
        let (start, _) = move_note(1.0, 60, -5.0, 0, KEY_LO, KEY_HI);
        assert_eq!(start, 0.0);

        // A key delta pushing past either bound clamps to that bound.
        let (_, key) = move_note(0.0, KEY_HI, 0.0, 5, KEY_LO, KEY_HI);
        assert_eq!(key, KEY_HI);
        let (_, key) = move_note(0.0, KEY_LO, 0.0, -5, KEY_LO, KEY_HI);
        assert_eq!(key, KEY_LO);
    }

    fn song_with_two_tracks() -> (Song, DeviceId, DeviceId) {
        let (a, b): (DeviceId, DeviceId) = (1, 2);
        let song = Song {
            tracks: vec![
                Track {
                    device: a,
                    clips: vec![Clip {
                        start: 0.0,
                        length: 4.0,
                        notes: vec![
                            Note { key: 60, start: 0.0, length: 1.0, velocity: 1.0 },
                            Note { key: 64, start: 1.0, length: 1.0, velocity: 1.0 },
                        ],
                    }],
                    snap: 0.25,
                    via_cv: false,
                },
                Track {
                    device: b,
                    clips: vec![Clip { start: 0.0, length: 4.0, notes: Vec::new() }],
                    snap: 0.25,
                    via_cv: false,
                },
            ],
        };
        (song, a, b)
    }

    #[test]
    fn paste_notes_survives_switching_the_open_clip() {
        // Copy a 2-note selection from track A's clip, then "open" track
        // B's clip (mirroring double-clicking a different part) and
        // paste - the clipboard must not be tied to the clip it came from.
        let (mut song, a, b) = song_with_two_tracks();
        let mut seq = SeqUi {
            open_clip: Some((a, 0)),
            note_selection: vec![0, 1],
            ..Default::default()
        };
        seq.copy_selected(&song);
        assert!(seq.last_copy_notes);

        seq.open_clip = Some((b, 0));
        let pasted = seq.paste_notes(&mut song, 0.0);
        assert!(pasted);

        let a_notes = &song.tracks[0].clips[0].notes;
        let b_notes = &song.tracks[1].clips[0].notes;
        assert_eq!(a_notes.len(), 2, "source clip must be untouched");
        assert_eq!(b_notes.len(), 2, "notes landed in the newly opened clip");
    }

    #[test]
    fn paste_notes_grows_the_clip_when_pasting_past_its_end() {
        let (mut song, a, _b) = song_with_two_tracks();
        let mut seq = SeqUi {
            open_clip: Some((a, 0)),
            note_selection: vec![0, 1], // spans beats [0, 2)
            ..Default::default()
        };
        seq.copy_selected(&song);

        // Paste at beat 3.5 (rel = 3.5, past the clip's length of 4 once
        // the 2-beat-long phrase is added: 3.5 + 2 = 5.5).
        seq.paste_notes(&mut song, 3.5);
        let clip = &song.tracks[0].clips[0];
        assert_eq!(clip.length, 5.5, "clip grows to fit the pasted phrase");
        assert_eq!(clip.notes.len(), 4);
    }

    #[test]
    fn paste_notes_clamps_a_playhead_before_the_clip_start() {
        let (mut song, a, _b) = song_with_two_tracks();
        let mut seq = SeqUi {
            open_clip: Some((a, 0)),
            note_selection: vec![0],
            ..Default::default()
        };
        seq.copy_selected(&song);

        seq.paste_notes(&mut song, -3.0);
        let clip = &song.tracks[0].clips[0];
        // Playhead before the clip start clamps to the clip's own start (0),
        // not to some arbitrary earlier position.
        assert_eq!(clip.notes[2].start, 0.0);
    }

    #[test]
    fn drag_loop_region_resize_edges_trim_independently_and_clamp() {
        // Region [4, 12). Drag the left edge in to beat 6: start moves,
        // end (12) stays fixed.
        let (start, end) = drag_loop_region(&LoopDrag::ResizeLeft, 6.0, 4.0, 12.0);
        assert_eq!((start, end), (6.0, 12.0));

        // Dragging the left edge past (end - MIN_LOOP_BEATS) clamps rather
        // than collapsing or inverting the region.
        let (start, end) = drag_loop_region(&LoopDrag::ResizeLeft, 20.0, 4.0, 12.0);
        assert_eq!((start, end), (11.0, 12.0));

        // Drag the right edge out to beat 20: end moves, start (4) fixed.
        let (start, end) = drag_loop_region(&LoopDrag::ResizeRight, 20.0, 4.0, 12.0);
        assert_eq!((start, end), (4.0, 20.0));

        // Dragging the right edge below (start + MIN_LOOP_BEATS) clamps.
        let (start, end) = drag_loop_region(&LoopDrag::ResizeRight, 0.0, 4.0, 12.0);
        assert_eq!((start, end), (4.0, 5.0));

        // A raw (unrounded) cursor position snaps to the nearest beat.
        let (start, _) = drag_loop_region(&LoopDrag::ResizeLeft, 6.3, 4.0, 12.0);
        assert_eq!(start, 6.0);
    }

    #[test]
    fn drag_loop_region_move_preserves_length_and_clamps_at_zero() {
        // Region [4, 12), 8 beats long. Grabbed 1 beat into the region;
        // dragging to beat 10 moves the region to start at 9, same length.
        let (start, end) = drag_loop_region(&LoopDrag::Move(1.0), 10.0, 4.0, 12.0);
        assert_eq!((start, end), (9.0, 17.0));

        // Dragging far enough left that the grab-relative start would go
        // negative clamps the whole region at 0, length still preserved.
        let (start, end) = drag_loop_region(&LoopDrag::Move(1.0), -5.0, 4.0, 12.0);
        assert_eq!((start, end), (0.0, 8.0));

        // Rounding happens AFTER subtracting the grab offset (matching
        // ClipDrag::Move), not before - a fractional grab must not leave
        // the region off the beat grid.
        let (start, _) = drag_loop_region(&LoopDrag::Move(0.3), 10.0, 4.0, 12.0);
        assert_eq!(start, 10.0); // (10.0 - 0.3).round() = 10.0, not 9.7
    }
}
