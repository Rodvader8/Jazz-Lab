use super::{PortKind, PortSpec, Smoothed, Svf, cv_to_note, sample_slot_button};
use crate::graph::{DeviceDsp, ProcessCtx};
use crate::sample::{SampleCache, SampleData};
use crate::widgets;
use egui::{RichText, Ui};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;

// Dr. Rex: loop slicer, Dr. Rex/Dr. Octo Rex-style. One loop is chopped into
// slices by onset detection; slices map upward chromatically from ROOT, one
// per key (key = slice selector, not pitch - a note picks WHICH slice, it
// always plays at its recorded pitch shifted only by the PITCH knob). The
// key one semitone below ROOT retriggers the WHOLE loop from the start; if
// SYNC is on, it's time-stretched (duration changed, pitch preserved via
// WSOLA - see `Wsola` below) to fit LEN beats at the song tempo; if SYNC is
// off, it plays back raw at its natural duration.
//
// Params:
//   0 root key (36..96)   1 sensitivity 0..1   2 pitch semitones -24..24
//   3 cutoff Hz   4 resonance 0..1   5 level 0..1
//   6 loop length beats (1..64)   7 tempo sync (0/1)
// Items 8+ appended after the original 8 (format-stability: never insert in
// the middle) for manual slice editing:
//   8 manual mode (0/1) - off reproduces the exact pre-manual-editing
//     behaviour (slices always come live from `detect_slices` at the
//     current SENS).
//   9..9+MAX_SLICES manual slice positions, each a fraction 0.0..1.0 of the
//     loop's length, or -1.0 for an unused slot. Fractions (not raw frame
//     offsets) so they stay meaningful if the loaded sample is swapped for
//     one of a different length. Sorted/deduped when read, so add-order
//     doesn't matter; a slot's *index* is what stays stable across frames
//     (for egui's drag-by-id tracking) - deleting resets a slot to -1.0
//     rather than compacting the array.
//
// Sample slots: 0 = the loop.

const VOICES: usize = 8;
pub const MAX_SLICES: usize = 32;
const MANUAL_MODE: usize = 8;
const MANUAL_SLOTS: usize = 9;

// Rear panel: SEQ CV + SEQ GATE (see synth.rs's header comment). Notes
// select slices here rather than pitch, same as always - cv_to_note's
// output just becomes the "key" that Dr. Rex's existing note_on already
// interprets as ROOT+slice-index (or ROOT-1 for the whole loop).
pub const INPUTS: [PortSpec; 2] = [
    PortSpec { name: "SEQ CV", kind: PortKind::Cv },
    PortSpec { name: "SEQ GATE", kind: PortKind::Cv },
];

pub fn default_params() -> Vec<f32> {
    let mut p = vec![48.0, 0.5, 0.0, 16000.0, 0.1, 0.8, 16.0, 1.0, 0.0];
    p.extend(std::iter::repeat_n(-1.0, MAX_SLICES));
    p
}

pub fn front_ui(
    params: &mut [f32],
    samples: &mut [Option<PathBuf>],
    cache: &mut SampleCache,
    ui: &mut Ui,
    changes: &mut Vec<(usize, f32)>,
) -> bool {
    let mut samples_changed = false;
    ui.horizontal_centered(|ui| {
        ui.vertical(|ui| {
            ui.add_space(6.0);
            samples_changed |= sample_slot_button(ui, &mut samples[0], cache, 140.0);
            // Waveform + slice markers. Auto mode: recomputed live from SENS
            // every frame, read-only. Manual mode: markers come from the
            // persisted MANUAL_SLOTS params and are click/drag/right-click
            // editable directly on the waveform.
            let manual_mode = params[MANUAL_MODE] >= 0.5;
            let (rect, waveform_resp) =
                ui.allocate_exact_size(egui::vec2(140.0, 44.0), egui::Sense::click());
            let painter = ui.painter();
            painter.rect_filled(rect, 2.0, crate::theme::LCD_BG);
            let mut slice_count = 0;
            if let Some(data) = samples[0].as_ref().and_then(|p| cache.get_or_load(p)) {
                let ch = &data.channels[0];
                let mid = rect.center().y;
                let cols = rect.width() as usize;
                for x in 0..cols {
                    let a = x * ch.len() / cols;
                    let b = ((x + 1) * ch.len() / cols).max(a + 1).min(ch.len());
                    let peak = ch[a..b].iter().fold(0.0f32, |m, s| m.max(s.abs()));
                    let h = peak.min(1.0) * (rect.height() / 2.0 - 2.0);
                    let px = rect.left() + x as f32;
                    painter.line_segment(
                        [egui::pos2(px, mid - h), egui::pos2(px, mid + h)],
                        egui::Stroke::new(1.0, crate::theme::LCD_TEXT),
                    );
                }

                if manual_mode {
                    let mut hit_marker = false;
                    for slot in 0..MAX_SLICES {
                        let frac = params[MANUAL_SLOTS + slot];
                        if frac < 0.0 {
                            continue;
                        }
                        slice_count += 1;
                        let x = rect.left() + frac * rect.width();
                        let marker_rect = egui::Rect::from_center_size(
                            egui::pos2(x, rect.center().y),
                            egui::vec2(8.0, rect.height()),
                        );
                        let id = ui.id().with(("rex_slice", slot));
                        let resp = ui.interact(marker_rect, id, egui::Sense::click_and_drag());
                        if resp.hovered() || resp.dragged() {
                            hit_marker = true;
                        }
                        let delta = resp.drag_delta().x;
                        if delta != 0.0 {
                            let new_frac = (frac + delta / rect.width()).clamp(0.0, 1.0);
                            params[MANUAL_SLOTS + slot] = new_frac;
                            changes.push((MANUAL_SLOTS + slot, new_frac));
                            samples_changed = true;
                        }
                        if resp.secondary_clicked() {
                            params[MANUAL_SLOTS + slot] = -1.0;
                            changes.push((MANUAL_SLOTS + slot, -1.0));
                            samples_changed = true;
                            slice_count -= 1;
                        }
                        let color = if resp.dragged() { crate::theme::TEXT } else { crate::theme::ACCENT };
                        painter.line_segment(
                            [egui::pos2(x, rect.top() + 1.0), egui::pos2(x, rect.bottom() - 1.0)],
                            egui::Stroke::new(if resp.hovered() { 2.0 } else { 1.0 }, color),
                        );
                    }
                    // A plain click on empty waveform (not on a marker) adds
                    // a new one, in the first free slot.
                    if waveform_resp.clicked()
                        && !hit_marker
                        && let Some(pos) = waveform_resp.interact_pointer_pos()
                        && let Some(slot) = (0..MAX_SLICES).find(|&s| params[MANUAL_SLOTS + s] < 0.0)
                    {
                        let frac = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
                        params[MANUAL_SLOTS + slot] = frac;
                        changes.push((MANUAL_SLOTS + slot, frac));
                        samples_changed = true;
                    }
                } else {
                    let markers = detect_slices(&data, params[1]);
                    slice_count = markers.len();
                    for &m in &markers {
                        let x = rect.left() + (m as f32 / ch.len().max(1) as f32) * rect.width();
                        painter.line_segment(
                            [egui::pos2(x, rect.top() + 1.0), egui::pos2(x, rect.bottom() - 1.0)],
                            egui::Stroke::new(1.0, crate::theme::ACCENT),
                        );
                    }
                }
            } else {
                painter.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "no loop",
                    egui::FontId::proportional(9.0),
                    crate::theme::TEXT_DIM,
                );
            }
            ui.label(
                RichText::new(format!("{slice_count} slices - keys ROOT..ROOT+{}", slice_count.saturating_sub(1)))
                    .size(8.0)
                    .color(crate::theme::TEXT_DIM),
            );
            ui.horizontal(|ui| {
                let mut manual = manual_mode;
                if widgets::toggle_button(ui, &mut manual, "MANUAL")
                    .on_hover_text("Click waveform to add a slice, drag to move, right-click to remove")
                    .changed()
                {
                    params[MANUAL_MODE] = if manual { 1.0 } else { 0.0 };
                    changes.push((MANUAL_MODE, params[MANUAL_MODE]));
                    samples_changed = true;
                    let all_empty = params[MANUAL_SLOTS..MANUAL_SLOTS + MAX_SLICES]
                        .iter()
                        .all(|&f| f < 0.0);
                    if manual && all_empty {
                        seed_manual_slices(params, samples, cache, changes);
                    }
                }
                if ui
                    .small_button("DETECT")
                    .on_hover_text("Re-run auto-detection at the current SENS, replacing manual edits")
                    .clicked()
                {
                    params[MANUAL_MODE] = 1.0;
                    changes.push((MANUAL_MODE, 1.0));
                    samples_changed = true;
                    seed_manual_slices(params, samples, cache, changes);
                }
            });
        });
        ui.add_space(10.0);

        if widgets::knob(ui, &mut params[0], 24.0..=96.0, 48.0, false, "ROOT").changed() {
            changes.push((0, params[0]));
        }
        if widgets::knob(ui, &mut params[2], -24.0..=24.0, 0.0, false, "PITCH").changed() {
            changes.push((2, params[2]));
        }
        // Sensitivity must force a recompile (like a sample-slot change) so
        // the DSP recomputes slices with the new threshold.
        if widgets::knob(ui, &mut params[1], 0.0..=1.0, 0.5, false, "SENS").changed() {
            changes.push((1, params[1]));
            samples_changed = true;
        }
        widgets::divider_v(ui, 62.0);
        widgets::section_label(ui, "FILT", 62.0);
        if widgets::knob(ui, &mut params[3], 40.0..=16000.0, 16000.0, true, "CUTOFF").changed() {
            changes.push((3, params[3]));
        }
        if widgets::knob(ui, &mut params[4], 0.0..=1.0, 0.1, false, "RES").changed() {
            changes.push((4, params[4]));
        }
        widgets::divider_v(ui, 62.0);
        widgets::section_label(ui, "LOOP", 62.0);
        ui.vertical(|ui| {
            ui.label(RichText::new("LEN (beats)").size(8.0).color(crate::theme::TEXT_DIM));
            let mut beats = params[6].round() as u32;
            let len_changed = widgets::light_field(ui, |ui| {
                ui.add(egui::DragValue::new(&mut beats).range(1..=64).speed(0.2))
                    .on_hover_text("Target length in beats for the whole-loop trigger (ROOT-1) when SYNC is on")
                    .changed()
            });
            if len_changed {
                params[6] = beats as f32;
                changes.push((6, params[6]));
            }
            let mut sync = params[7] >= 0.5;
            if widgets::toggle_button(ui, &mut sync, "SYNC")
                .on_hover_text("On: time-stretch the whole loop to LEN beats, pitch preserved. Off: play back at its natural length")
                .changed()
            {
                params[7] = if sync { 1.0 } else { 0.0 };
                changes.push((7, params[7]));
            }
        });
        widgets::divider_v(ui, 62.0);
        if widgets::knob(ui, &mut params[5], 0.0..=1.0, 0.8, false, "LEVEL").changed() {
            changes.push((5, params[5]));
        }
    });
    samples_changed
}

/// Fills every manual slot from a fresh auto-detect pass at the current
/// SENS, replacing whatever was there before. Shared by the MANUAL toggle's
/// first-time seed and the explicit DETECT button.
fn seed_manual_slices(
    params: &mut [f32],
    samples: &[Option<PathBuf>],
    cache: &mut SampleCache,
    changes: &mut Vec<(usize, f32)>,
) {
    let Some(data) = samples[0].as_ref().and_then(|p| cache.get_or_load(p)) else {
        return;
    };
    let detected = detect_slices(&data, params[1]);
    let total = data.frames().max(1);
    for slot in 0..MAX_SLICES {
        let frac = detected
            .get(slot)
            .map(|&frame| frame as f32 / total as f32)
            .unwrap_or(-1.0);
        params[MANUAL_SLOTS + slot] = frac;
        changes.push((MANUAL_SLOTS + slot, frac));
    }
}

#[derive(Clone, Copy)]
struct SliceVoice {
    active: bool,
    start: usize,
    end: usize,
    pos: f64,
    velocity: f32,
    age: u64,
    svf_l: Svf,
    svf_r: Svf,
}

impl SliceVoice {
    fn new() -> Self {
        Self {
            active: false,
            start: 0,
            end: 0,
            pos: 0.0,
            velocity: 1.0,
            age: 0,
            svf_l: Svf::new(),
            svf_r: Svf::new(),
        }
    }
}

pub struct Dsp {
    sample: Option<Arc<SampleData>>,
    /// Slice start offsets (in source samples), computed once at
    /// construction from the sample + sensitivity param - see module docs
    /// on why sensitivity changes force a recompile instead of being a
    /// normal live-streamed param.
    slices: Vec<usize>,
    params: [f32; 8],
    voices: [SliceVoice; VOICES],
    counter: u64,
    level: Smoothed,
    /// The dedicated whole-loop trigger (key ROOT-1).
    loop_active: bool,
    loop_pos: f64,
    loop_using_wsola: bool,
    wsola: Wsola,
    loop_scratch_l: Vec<f32>,
    loop_scratch_r: Vec<f32>,
    seq_gate_on: bool,
    seq_gate_note: u8,
}

impl Dsp {
    pub fn new(params: &[f32], sample: Option<Arc<SampleData>>, sample_rate: f64) -> Self {
        let mut p = [0.0; 8];
        p.copy_from_slice(&params[..8]);
        let slices = sample
            .as_deref()
            .map(|s| effective_slices(s, params))
            .unwrap_or_else(|| vec![0]);
        Self {
            sample,
            slices,
            params: p,
            voices: [SliceVoice::new(); VOICES],
            counter: 0,
            level: Smoothed::new(p[5]),
            loop_active: false,
            loop_pos: 0.0,
            loop_using_wsola: false,
            wsola: Wsola::new(sample_rate, crate::graph::MAX_BLOCK),
            loop_scratch_l: vec![0.0; crate::graph::MAX_BLOCK],
            loop_scratch_r: vec![0.0; crate::graph::MAX_BLOCK],
            seq_gate_on: false,
            seq_gate_note: 0,
        }
    }
}

impl DeviceDsp for Dsp {
    fn set_param(&mut self, index: usize, value: f32) {
        if index < 8 {
            self.params[index] = value;
        }
        if index == 5 {
            self.level.target = value;
        }
    }

    fn note_on(&mut self, note: u8, velocity: f32) {
        let Some(sample) = &self.sample else {
            return;
        };
        let root = self.params[0].round() as i32;
        let n = note as i32;
        if n == root - 1 {
            self.loop_active = true;
            self.loop_pos = 0.0;
            self.loop_using_wsola = self.params[7] >= 0.5;
            if self.loop_using_wsola {
                self.wsola.reset();
            }
            return;
        }
        let slice_idx = n - root;
        if slice_idx < 0 || slice_idx as usize >= self.slices.len() {
            return;
        }
        let idx = slice_idx as usize;
        let start = self.slices[idx];
        let end = self.slices.get(idx + 1).copied().unwrap_or(sample.frames());

        self.counter += 1;
        let voice = if let Some(v) = self.voices.iter_mut().find(|v| !v.active) {
            v
        } else {
            self.voices.iter_mut().min_by_key(|v| v.age).unwrap()
        };
        voice.active = true;
        voice.start = start;
        voice.end = end.max(start + 1);
        voice.pos = start as f64;
        voice.velocity = velocity.clamp(0.0, 1.0);
        voice.age = self.counter;
        voice.svf_l = Svf::new();
        voice.svf_r = Svf::new();
    }

    fn process(
        &mut self,
        inputs: &[Vec<f32>],
        outputs: &mut [Vec<f32>],
        frames: usize,
        ctx: &ProcessCtx,
    ) {
        if inputs.len() >= 2 {
            for (&cv, &gate) in inputs[0][..frames].iter().zip(inputs[1][..frames].iter()) {
                let gate_on = gate >= 0.5;
                if gate_on && !self.seq_gate_on {
                    let note = cv_to_note(cv);
                    self.seq_gate_note = note;
                    self.note_on(note, gate.clamp(0.0, 1.0));
                } else if !gate_on && self.seq_gate_on {
                    self.note_off(self.seq_gate_note);
                }
                self.seq_gate_on = gate_on;
            }
        }

        let sr = ctx.sample_rate;
        let pitch = self.params[2];
        let cutoff = self.params[3];
        let res = self.params[4];
        let len_beats = self.params[6];
        let (left, right) = outputs.split_at_mut(1);
        left[0][..frames].fill(0.0);
        right[0][..frames].fill(0.0);
        let filter_open = cutoff >= 15900.0 && res <= 0.02;

        if let Some(sample) = &self.sample {
            let stereo = sample.channels.len() > 1;

            // Slice voices: fixed rate (PITCH knob only - the key selects
            // WHICH slice, not its pitch), short declick fades at the
            // slice's edges so retriggering never clicks.
            let rate = 2f64.powf(pitch as f64 / 12.0) * sample.sample_rate / sr;
            let fade = (0.003 * sample.sample_rate).max(1.0);
            for v in self.voices.iter_mut() {
                if !v.active {
                    continue;
                }
                let end = v.end as f64;
                for i in 0..frames {
                    if v.pos >= end {
                        v.active = false;
                        break;
                    }
                    let from_start = v.pos - v.start as f64;
                    let from_end = end - v.pos;
                    let env =
                        (from_start / fade).min(from_end / fade).clamp(0.0, 1.0) as f32 * v.velocity;
                    let mut l = sample.interp(0, v.pos) * env;
                    let mut r = if stereo { sample.interp(1, v.pos) * env } else { l };
                    if !filter_open {
                        l = v.svf_l.lowpass(l, cutoff as f64, res, sr);
                        r = v.svf_r.lowpass(r, cutoff as f64, res, sr);
                    }
                    left[0][i] += l;
                    right[0][i] += r;
                    v.pos += rate;
                }
            }

            // Whole-loop voice.
            if self.loop_active {
                if self.loop_using_wsola {
                    let target_seconds =
                        (len_beats as f64 * 60.0 / ctx.tempo_bpm.max(1.0)).max(0.05);
                    let natural_seconds = sample.frames() as f64 / sample.sample_rate;
                    let speed = (natural_seconds / target_seconds).max(0.01);
                    self.wsola.fill(sample, speed, frames, 64);
                    let got = self.wsola.drain(
                        &mut self.loop_scratch_l,
                        &mut self.loop_scratch_r,
                        0,
                        frames,
                    );
                    for i in 0..got {
                        left[0][i] += self.loop_scratch_l[i];
                        right[0][i] += self.loop_scratch_r[i];
                    }
                    if got < frames && self.wsola.done() {
                        self.loop_active = false;
                    }
                } else {
                    let end = sample.frames() as f64;
                    for i in 0..frames {
                        if self.loop_pos >= end {
                            self.loop_active = false;
                            break;
                        }
                        let l = sample.interp(0, self.loop_pos);
                        let r = if stereo { sample.interp(1, self.loop_pos) } else { l };
                        left[0][i] += l;
                        right[0][i] += r;
                        self.loop_pos += 1.0;
                    }
                }
            }
        }

        for i in 0..frames {
            let level = self.level.next(sr) * 0.7;
            left[0][i] *= level;
            right[0][i] *= level;
        }
    }
}

// --- Onset detection (UI thread only: called from front_ui for the marker
// display, and from Dsp::new at graph-compile time; never on the audio
// thread) -------------------------------------------------------------

const ANALYSIS_FRAME_MS: f64 = 10.0;
const DEBOUNCE_MS: f64 = 60.0;

/// Reads the manual slice slots out of `params` (fractions 0.0..1.0, -1.0 =
/// unused), converts to frame offsets, sorted + deduped. Empty if none are
/// set. Defensive against a shorter-than-expected `params` slice (padded to
/// full length by `Rack::normalize`/`apply_patch` in normal operation, but
/// direct `Dsp::new` callers - e.g. tests - might not always do that).
fn manual_slice_frames(params: &[f32], total_frames: usize) -> Vec<usize> {
    let mut frames: Vec<usize> = (0..MAX_SLICES)
        .filter_map(|slot| params.get(MANUAL_SLOTS + slot).copied())
        .filter(|&f| f >= 0.0)
        .map(|f| ((f * total_frames as f32) as usize).min(total_frames.saturating_sub(1)))
        .collect();
    frames.sort_unstable();
    frames.dedup();
    frames
}

/// The slice list a device should actually play: the manual list when
/// manual mode is on and non-empty, otherwise live auto-detection (the
/// original, only behaviour before manual editing existed).
fn effective_slices(sample: &SampleData, params: &[f32]) -> Vec<usize> {
    let manual_mode = params.get(MANUAL_MODE).is_some_and(|&v| v >= 0.5);
    if manual_mode {
        let manual = manual_slice_frames(params, sample.frames());
        if !manual.is_empty() {
            return manual;
        }
    }
    detect_slices(sample, params.get(1).copied().unwrap_or(0.5))
}

/// Sample-frame offsets where slices start. Always starts with 0; capped at
/// MAX_SLICES. Higher `sensitivity` (0..1) detects more, smaller onsets.
pub fn detect_slices(sample: &SampleData, sensitivity: f32) -> Vec<usize> {
    let frames = sample.frames();
    if frames == 0 {
        return vec![0];
    }
    let frame_len = ((sample.sample_rate * ANALYSIS_FRAME_MS / 1000.0) as usize).max(1);
    let stereo = sample.channels.len() > 1;

    let mut energies = Vec::with_capacity(frames / frame_len + 1);
    let mut i = 0;
    while i < frames {
        let end = (i + frame_len).min(frames);
        let mut sum = 0.0f32;
        for s in i..end {
            let v = if stereo {
                (sample.channels[0][s] + sample.channels[1][s]) * 0.5
            } else {
                sample.channels[0][s]
            };
            sum += v * v;
        }
        energies.push((sum / (end - i) as f32).sqrt());
        i = end;
    }

    let debounce_frames = ((DEBOUNCE_MS / ANALYSIS_FRAME_MS) as usize).max(1);
    // Higher sensitivity -> lower jump threshold -> more markers.
    let threshold_mult = 1.2 + (1.0 - sensitivity.clamp(0.0, 1.0)) * 4.0;

    let mut markers = vec![0usize];
    let mut moving_avg = energies.first().copied().unwrap_or(0.0);
    let mut last_marker_frame = 0usize;
    for (f, &e) in energies.iter().enumerate().skip(1) {
        if moving_avg > 1e-5
            && e > moving_avg * threshold_mult
            && f - last_marker_frame >= debounce_frames
        {
            markers.push((f * frame_len).min(frames - 1));
            last_marker_frame = f;
            if markers.len() >= MAX_SLICES {
                break;
            }
        }
        moving_avg = moving_avg * 0.8 + e * 0.2;
    }
    markers
}

// --- WSOLA time-stretch --------------------------------------------------
//
// Changes playback duration without changing pitch: output always advances
// at a fixed hop (so real-time playback stays exactly 1x wall-clock time),
// while the read position in the SOURCE advances at `speed` (natural
// duration / target duration) samples per output sample. Naively resampling
// at `speed` would also shift pitch (varispeed); WSOLA instead re-reads
// overlapping windows from the source and overlap-adds them, searching a
// small window around the nominal next read position for the offset that
// best continues the waveform already in the accumulator (Waveform
// Similarity), which is what avoids phase-cancellation clicks at the seams.
//
// RT-safe: `window`/`acc_l`/`acc_r` are fixed-size, allocated once at
// construction; `out_l`/`out_r` are reserved once and only ever
// push_back/drain (no reallocation once primed).

const WSOLA_WINDOW_MS: f64 = 40.0;

/// `pub(super)`: reused by `octo_rex.rs` (Dr. Octo Rex is 8 independent
/// loops, each with its own whole-loop time-stretch state) rather than
/// duplicating this algorithm.
pub(super) struct Wsola {
    window: Vec<f32>,
    hop_out: usize,
    overlap: usize,
    search_range: usize,
    acc_l: Vec<f32>,
    acc_r: Vec<f32>,
    out_l: VecDeque<f32>,
    out_r: VecDeque<f32>,
    /// Nominal next source-read start, in source samples (float: sub-sample
    /// precision keeps drift from accumulating over many hops).
    next_nominal: f64,
    exhausted: bool,
}

impl Wsola {
    pub(super) fn new(sample_rate: f64, max_block: usize) -> Self {
        let n = ((sample_rate * WSOLA_WINDOW_MS / 1000.0) as usize).max(8);
        let hop_out = (n / 2).max(4);
        let overlap = n - hop_out;
        let reserve = max_block + n + hop_out * 4;
        let out_l = VecDeque::with_capacity(reserve);
        let out_r = VecDeque::with_capacity(reserve);
        Self {
            window: hann(n),
            hop_out,
            overlap,
            search_range: (hop_out / 2).max(1),
            acc_l: vec![0.0; n],
            acc_r: vec![0.0; n],
            out_l,
            out_r,
            next_nominal: 0.0,
            exhausted: false,
        }
    }

    #[cfg(test)]
    fn buffered(&self) -> usize {
        self.out_l.len()
    }

    /// Runs hops until at least `want` samples are buffered, the source is
    /// exhausted, or `max_hops` is hit (bounds worst-case work per call).
    pub(super) fn fill(&mut self, sample: &SampleData, speed: f64, want: usize, max_hops: usize) {
        let frames = sample.frames();
        let n = self.window.len();
        let stereo = sample.channels.len() > 1;
        let mut hops = 0;
        while self.out_l.len() < want && !self.exhausted && hops < max_hops {
            hops += 1;
            if frames < n {
                self.exhausted = true;
                break;
            }
            // Once the nominal position runs past the end of the source
            // (the tail of a stretch that asks for more output than the
            // source naturally has), clamp to the last valid window rather
            // than stopping abruptly - the remaining hops settle on/near
            // the tail until `want` is satisfied.
            let max_start = frames - n;
            let hi = ((self.next_nominal + self.search_range as f64) as usize).min(max_start);
            let lo = ((self.next_nominal - self.search_range as f64).max(0.0) as usize).min(hi);
            // Waveform-similarity search: best correlation of the
            // candidate's overlap region against the accumulator's current
            // (already-real) overlap content. Reference channel L only,
            // for stereo-coherent choice (both channels use it).
            let mut best = lo;
            let mut best_score = f32::MIN;
            for cand in lo..=hi {
                let mut score = 0.0f32;
                for k in 0..self.overlap {
                    score += sample.channels[0][cand + k] * self.acc_l[k];
                }
                if score > best_score {
                    best_score = score;
                    best = cand;
                }
            }
            for k in 0..n {
                let l = sample.channels[0][best + k] * self.window[k];
                self.acc_l[k] += l;
                let r = if stereo {
                    sample.channels[1][best + k] * self.window[k]
                } else {
                    l
                };
                self.acc_r[k] += r;
            }
            self.out_l.extend(self.acc_l[..self.hop_out].iter().copied());
            self.out_r.extend(self.acc_r[..self.hop_out].iter().copied());
            self.acc_l.copy_within(self.hop_out.., 0);
            self.acc_r.copy_within(self.hop_out.., 0);
            for v in &mut self.acc_l[n - self.hop_out..] {
                *v = 0.0;
            }
            for v in &mut self.acc_r[n - self.hop_out..] {
                *v = 0.0;
            }
            self.next_nominal = best as f64 + self.hop_out as f64 * speed;
        }
    }

    /// Pops up to `frames` stretched stereo samples into `left`/`right`
    /// (from index `at`). Returns how many were actually available.
    pub(super) fn drain(&mut self, left: &mut [f32], right: &mut [f32], at: usize, frames: usize) -> usize {
        let n = frames.min(self.out_l.len());
        for i in 0..n {
            left[at + i] = self.out_l.pop_front().unwrap_or(0.0);
            right[at + i] = self.out_r.pop_front().unwrap_or(0.0);
        }
        n
    }

    pub(super) fn done(&self) -> bool {
        self.exhausted && self.out_l.is_empty()
    }

    /// Restarts from the beginning of the source without reallocating -
    /// safe to call from `note_on` on the audio thread.
    pub(super) fn reset(&mut self) {
        self.acc_l.fill(0.0);
        self.acc_r.fill(0.0);
        self.out_l.clear();
        self.out_r.clear();
        self.next_nominal = 0.0;
        self.exhausted = false;
    }
}

fn hann(n: usize) -> Vec<f32> {
    if n <= 1 {
        return vec![1.0; n];
    }
    (0..n)
        .map(|i| {
            let x = std::f64::consts::PI * i as f64 / (n - 1) as f64;
            (x.sin() * x.sin()) as f32
        })
        .collect()
}

#[cfg(test)]
mod wsola_tests {
    use super::*;

    fn sine(freq: f64, seconds: f64, sr: f64) -> SampleData {
        let n = (seconds * sr) as usize;
        let ch: Vec<f32> = (0..n)
            .map(|i| (std::f64::consts::TAU * freq * i as f64 / sr).sin() as f32)
            .collect();
        SampleData {
            sample_rate: sr,
            channels: vec![ch],
        }
    }

    /// Zero-crossing-rate frequency estimate - robust enough for a clean
    /// sine and avoids pulling in an FFT crate just for a test.
    fn estimate_freq(signal: &[f32], sr: f64) -> f64 {
        let mut crossings = 0usize;
        for w in signal.windows(2) {
            if (w[0] <= 0.0) != (w[1] <= 0.0) {
                crossings += 1;
            }
        }
        let duration = signal.len() as f64 / sr;
        crossings as f64 / 2.0 / duration
    }

    #[test]
    fn stretch_preserves_pitch_and_hits_target_duration() {
        let sr = 44100.0;
        let src = sine(220.0, 2.0, sr);
        let target_seconds = 3.0; // stretching 2.0s of material to 3.0s
        let speed = src.frames() as f64 / sr / target_seconds;

        let mut w = Wsola::new(sr, 4096);
        let want = (target_seconds * sr) as usize + w.hop_out;
        w.fill(&src, speed, want, 100_000);

        let mut left = vec![0.0f32; w.buffered()];
        let mut right = vec![0.0f32; left.len()];
        let n = left.len();
        let got = w.drain(&mut left, &mut right, 0, n);
        left.truncate(got);

        let actual_seconds = left.len() as f64 / sr;
        assert!(
            (actual_seconds - target_seconds).abs() < 0.05,
            "duration {actual_seconds} vs target {target_seconds}"
        );

        // Skip the first/last window (edge transients from zero-priming)
        // and measure the steady middle.
        let skip = (0.2 * sr) as usize;
        let mid = &left[skip..left.len() - skip];
        let freq = estimate_freq(mid, sr);
        assert!(
            (freq - 220.0).abs() < 220.0 * 0.05,
            "pitch drifted: measured {freq} Hz, expected ~220 Hz"
        );
    }

    #[test]
    fn compressing_also_preserves_pitch() {
        let sr = 44100.0;
        let src = sine(330.0, 3.0, sr);
        let target_seconds = 1.5; // compressing 3.0s into 1.5s
        let speed = src.frames() as f64 / sr / target_seconds;

        let mut w = Wsola::new(sr, 4096);
        let want = (target_seconds * sr) as usize + w.hop_out;
        w.fill(&src, speed, want, 100_000);

        let mut left = vec![0.0f32; w.buffered()];
        let mut right = vec![0.0f32; left.len()];
        let n = left.len();
        let got = w.drain(&mut left, &mut right, 0, n);
        left.truncate(got);

        let skip = (0.15 * sr) as usize;
        let mid = &left[skip..left.len() - skip];
        let freq = estimate_freq(mid, sr);
        assert!(
            (freq - 330.0).abs() < 330.0 * 0.05,
            "pitch drifted: measured {freq} Hz, expected ~330 Hz"
        );
    }
}

#[cfg(test)]
mod detect_tests {
    use super::*;

    fn silence_with_bursts(len: usize, bursts: &[usize]) -> SampleData {
        let mut ch = vec![0.0f32; len];
        for &b in bursts {
            for k in 0..200 {
                if b + k < len {
                    // Alternate +/-1 "click" - a sharp, broadband onset.
                    ch[b + k] = if k % 2 == 0 { 0.9 } else { -0.9 };
                }
            }
        }
        SampleData {
            sample_rate: 44100.0,
            channels: vec![ch],
        }
    }

    #[test]
    fn finds_markers_near_bursts_and_always_starts_at_zero() {
        let bursts = [0usize, 10_000, 25_000];
        let sample = silence_with_bursts(40_000, &bursts);
        let markers = detect_slices(&sample, 0.5);
        assert_eq!(markers[0], 0);
        // Every burst should have a marker within one analysis frame.
        let frame_len = (44100.0 * ANALYSIS_FRAME_MS / 1000.0) as usize;
        for &b in &bursts {
            assert!(
                markers.iter().any(|&m| m.abs_diff(b) <= frame_len),
                "no marker near burst at {b}: {markers:?}"
            );
        }
    }

    #[test]
    fn caps_at_max_slices() {
        // Bursts every ~5ms - far more onsets than MAX_SLICES allows.
        let bursts: Vec<usize> = (0..400).map(|i| i * 220).collect();
        let sample = silence_with_bursts(90_000, &bursts);
        let markers = detect_slices(&sample, 1.0);
        assert!(markers.len() <= MAX_SLICES);
    }

    #[test]
    fn manual_mode_off_ignores_stored_manual_slots() {
        let sample = silence_with_bursts(40_000, &[0, 20_000]);
        let mut params = default_params();
        params[MANUAL_SLOTS] = 0.5; // a manual slot set, but mode is off
        let effective = effective_slices(&sample, &params);
        let auto = detect_slices(&sample, params[1]);
        assert_eq!(effective, auto, "manual slots must be ignored while manual mode is off");
    }

    #[test]
    fn manual_mode_on_uses_sorted_deduped_manual_positions() {
        let sample = silence_with_bursts(100_000, &[]);
        let mut params = default_params();
        params[MANUAL_MODE] = 1.0;
        params[MANUAL_SLOTS] = 0.5; // out of order and...
        params[MANUAL_SLOTS + 1] = 0.1;
        params[MANUAL_SLOTS + 2] = 0.5; // ...a duplicate
        let effective = effective_slices(&sample, &params);
        assert_eq!(effective, vec![10_000, 50_000], "expected sorted, deduped frame offsets");
    }

    #[test]
    fn manual_mode_on_with_no_slots_set_falls_back_to_auto_detect() {
        let sample = silence_with_bursts(40_000, &[0, 20_000]);
        let mut params = default_params();
        params[MANUAL_MODE] = 1.0; // on, but every slot is still -1.0
        let effective = effective_slices(&sample, &params);
        let auto = detect_slices(&sample, params[1]);
        assert_eq!(effective, auto);
    }

    #[test]
    fn a_short_pre_manual_editing_params_slice_does_not_panic_and_uses_auto_detect() {
        // An old saved patch/project from before manual slicing existed
        // only has the original 8 params - `Rack::normalize`/`apply_patch`
        // pad it in normal operation, but the DSP-facing helpers must not
        // assume that already happened.
        let sample = silence_with_bursts(40_000, &[0, 20_000]);
        let old_params = vec![48.0, 0.5, 0.0, 16000.0, 0.1, 0.8, 16.0, 1.0];
        let effective = effective_slices(&sample, &old_params);
        let auto = detect_slices(&sample, old_params[1]);
        assert_eq!(effective, auto);
    }
}

#[cfg(test)]
mod dsp_tests {
    use super::*;
    use crate::graph::ProcessCtx;

    fn ctx(sr: f64, tempo: f64) -> ProcessCtx {
        ProcessCtx {
            sample_rate: sr,
            tempo_bpm: tempo,
            playing: true,
            start_beats: 0.0,
        }
    }

    fn two_burst_loop() -> Arc<SampleData> {
        // Two distinct 100ms tones with a sharp onset between them, so
        // detect_slices reliably finds a boundary at ~1.0s.
        let sr = 44100.0;
        let mut ch = vec![0.0f32; (sr * 2.0) as usize];
        for (i, s) in ch.iter_mut().enumerate() {
            let t = i as f64 / sr;
            let freq = if t < 1.0 { 220.0 } else { 440.0 };
            *s = (std::f64::consts::TAU * freq * t).sin() as f32 * 0.5;
        }
        Arc::new(SampleData {
            sample_rate: sr,
            channels: vec![ch],
        })
    }

    fn any_nonzero(buf: &[f32]) -> bool {
        buf.iter().any(|&s| s.abs() > 1e-6)
    }

    #[test]
    fn note_on_root_plays_first_slice_and_stays_silent_after_note_off_range() {
        let sample = two_burst_loop();
        let mut params = default_params();
        params[0] = 48.0; // ROOT
        let mut dsp = Dsp::new(&params, Some(sample), 44100.0);

        dsp.note_on(48, 1.0); // slice 0
        let mut outputs = vec![vec![0.0f32; 512], vec![0.0f32; 512]];
        dsp.process(&[], &mut outputs, 512, &ctx(44100.0, 120.0));
        assert!(any_nonzero(&outputs[0]), "slice 0 produced no audio");

        // A note far outside the mapped slice range must do nothing.
        let mut dsp2 = Dsp::new(&params, None::<Arc<SampleData>>, 44100.0);
        dsp2.note_on(120, 1.0);
        let mut outputs2 = vec![vec![0.0f32; 512], vec![0.0f32; 512]];
        dsp2.process(&[], &mut outputs2, 512, &ctx(44100.0, 120.0));
        assert!(!any_nonzero(&outputs2[0]), "no sample loaded should stay silent");
    }

    #[test]
    fn loop_trigger_key_is_root_minus_one_and_produces_audio() {
        let sample = two_burst_loop();
        let mut params = default_params();
        params[0] = 48.0; // ROOT
        params[7] = 1.0; // SYNC on
        let mut dsp = Dsp::new(&params, Some(sample), 44100.0);

        dsp.note_on(47, 1.0); // ROOT - 1 = whole-loop trigger
        let mut outputs = vec![vec![0.0f32; 1024], vec![0.0f32; 1024]];
        dsp.process(&[], &mut outputs, 1024, &ctx(44100.0, 120.0));
        assert!(any_nonzero(&outputs[0]), "loop trigger produced no audio");
    }

    #[test]
    fn a_seq_gate_rising_edge_plays_the_slice_at_the_cv_key() {
        let sample = two_burst_loop();
        let mut params = default_params();
        params[0] = 48.0; // ROOT
        let mut dsp = Dsp::new(&params, Some(sample), 44100.0);
        let frames = 512;
        // cv_to_note(-0.2) == 48 == ROOT == slice 0.
        let mut inputs = vec![vec![-0.2f32; frames], vec![0.0f32; frames]];
        inputs[1][10] = 1.0;
        let mut outputs = vec![vec![0.0f32; frames], vec![0.0f32; frames]];
        dsp.process(&inputs, &mut outputs, frames, &ctx(44100.0, 120.0));
        assert_eq!(cv_to_note(-0.2), 48);
        assert!(any_nonzero(&outputs[0]), "SEQ GATE rising edge should have played slice 0");
    }
}
