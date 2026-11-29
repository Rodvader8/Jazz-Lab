use super::{Adsr, EnvStage, PortKind, PortSpec, Smoothed, Svf, cv_to_note, note_freq, polyblep};
use crate::graph::{DeviceDsp, ProcessCtx};
use crate::widgets;
use egui::{RichText, Ui};

// Poly Synth: 8-voice (or mono) two-oscillator subtractive synth.
// PolyBLEP saw/square/sine oscillators, TPT state-variable lowpass with a
// full ADSR filter envelope + velocity control, amp ADSR, glide, LFO to
// pitch/cutoff, and a built-in stereo chorus.
//
// Rear panel: SEQ CV + SEQ GATE inputs (Reason's "Sequencer Control" jack -
// see `devices::cv_to_note` for the CV convention). A rising edge on GATE
// triggers a note at whatever pitch SEQ CV encodes at that instant (GATE's
// own level doubles as velocity); a falling edge releases that same note,
// even if CV has since drifted - the note is snapshotted at trigger time.
// This is the proof-of-concept for routing notes as ordinary CV+Gate
// cables (e.g. from a future Player device) alongside the existing direct
// note_on/note_off dispatch from the keyboard/sequencer, which is
// untouched and keeps working exactly as before. Unpatched inputs read as
// silence (0.0), so an idle GATE never fires - existing behaviour for a
// synth with nothing cabled into its rear CV inputs is unchanged.
//
// Params (append-only - never reorder; old projects/patches are padded
// with the defaults below):
//   0  osc1 wave (0 saw / 1 square / 2 sine)
//   1  cutoff Hz            2  resonance 0..1    3  filter env amount 0..1
//   4  filter attack s      5  filter decay s
//   6  amp attack s         7  amp decay s
//   8  amp sustain 0..1     9  amp release s
//   10 level 0..1
//   11 osc1 octave -2..2    12 osc1 fine cents -50..50
//   13 filter sustain 0..1  14 filter release s
//   15 mono legacy flag (0 poly / 1 mono-legato) 16 glide s
//   17 velocity->filter 0..1
//   18 osc2 wave            19 osc2 octave       20 osc2 detune cents
//   21 osc mix 0..1 (0 = osc1 only)
//   22 lfo rate Hz          23 lfo->pitch 0..1   24 lfo->cutoff 0..1
//   25 chorus amount 0..1
//   26 filter key tracking 0..1
//   27 phase reset (0 free-running / 1 reset osc phase on fresh/retriggered note)
//   28 play mode (0 poly / 1 mono retrigger / 2 mono legato)
//   29 velocity->amp 0..1

const WAVE_NAMES: [&str; 3] = ["SAW", "SQR", "SIN"];
const PLAY_MODE_NAMES: [&str; 3] = ["POLY", "MONO", "LEGA"];
const VOICES: usize = 8;
pub const PARAMS: usize = 30;

pub const INPUTS: [PortSpec; 2] = [
    PortSpec { name: "SEQ CV", kind: PortKind::Cv },
    PortSpec { name: "SEQ GATE", kind: PortKind::Cv },
];

pub fn default_params() -> Vec<f32> {
    vec![
        0.0, 1800.0, 0.18, 0.35, 0.005, 0.22, 0.003, 0.25, 0.75, 0.18, 0.7, // 0..=10 legacy core
        0.0, 0.0, // 11 osc1 oct, 12 fine
        0.15, 0.18, // 13 f.sus, 14 f.rel
        0.0, 0.001, // 15 legacy mono flag, 16 glide
        0.25, // 17 vel->filter
        0.0, 0.0, 5.0, 0.35, // 18 wave2, 19 oct2, 20 det2, 21 mix
        4.0, 0.0, 0.0, // 22 lfo rate, 23 ->pitch, 24 ->cutoff
        0.15, // 25 chorus
        0.25, // 26 filter key tracking
        0.0,  // 27 phase reset
        0.0,  // 28 play mode: poly
        1.0,  // 29 velocity->amp. 1.0 preserves the original always-velocity-sensitive behaviour.
    ]
}

#[inline]
fn norm_exp(value: f32, min: f32, max: f32) -> f32 {
    ((value.clamp(min, max) / min).ln() / (max / min).ln()).clamp(0.0, 1.0)
}

#[inline]
fn denorm_exp(norm: f32, min: f32, max: f32) -> f32 {
    min * (max / min).powf(norm.clamp(0.0, 1.0))
}

fn wave_button(ui: &mut Ui, params: &mut [f32], idx: usize, changes: &mut Vec<(usize, f32)>) {
    let wave = params[idx].round() as usize % 3;
    if ui
        .add(egui::Button::new(RichText::new(WAVE_NAMES[wave]).size(9.0)).min_size(egui::vec2(36.0, 18.0)))
        .on_hover_text("Waveform")
        .clicked()
    {
        params[idx] = ((wave + 1) % 3) as f32;
        changes.push((idx, params[idx]));
    }
}

fn knob(
    ui: &mut Ui,
    params: &mut [f32],
    changes: &mut Vec<(usize, f32)>,
    idx: usize,
    range: std::ops::RangeInclusive<f32>,
    default: f32,
    label: &str,
) {
    if widgets::knob_small(ui, &mut params[idx], range, default, label).changed() {
        changes.push((idx, params[idx]));
    }
}

// Log/exponential feel for frequency, rates and time constants while keeping the
// stored parameter as the real-world value in Hz/seconds for patch compatibility.
#[allow(clippy::too_many_arguments)]
fn knob_exp(
    ui: &mut Ui,
    params: &mut [f32],
    changes: &mut Vec<(usize, f32)>,
    idx: usize,
    min: f32,
    max: f32,
    default: f32,
    label: &str,
) {
    let mut normalised = norm_exp(params[idx], min, max);
    let default_norm = norm_exp(default, min, max);
    if widgets::knob_small(ui, &mut normalised, 0.0..=1.0, default_norm, label).changed() {
        params[idx] = denorm_exp(normalised, min, max);
        changes.push((idx, params[idx]));
    }
}

pub fn front_ui(params: &mut [f32], ui: &mut Ui, changes: &mut Vec<(usize, f32)>) {
    let section = |ui: &mut Ui, text: &str| widgets::section_label(ui, text, 42.0);
    let divider = |ui: &mut Ui| widgets::divider_v(ui, 42.0);

    // Keep the new play-mode param compatible with projects/patches that only
    // carried the old mono flag. The UI also mirrors changes back to param 15.
    if params.len() > 28 && params[15] >= 0.5 && params[28] < 0.5 {
        params[28] = 2.0; // old mono behaved as legato mono
    }

    ui.vertical(|ui| {
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            section(ui, "OSC1");
            wave_button(ui, params, 0, changes);
            knob(ui, params, changes, 11, -2.0..=2.0, 0.0, "OCT");
            knob(ui, params, changes, 12, -50.0..=50.0, 0.0, "FINE");
            divider(ui);
            section(ui, "OSC2");
            wave_button(ui, params, 18, changes);
            knob(ui, params, changes, 19, -2.0..=2.0, 0.0, "OCT");
            knob(ui, params, changes, 20, -50.0..=50.0, 5.0, "DET");
            knob(ui, params, changes, 21, 0.0..=1.0, 0.35, "MIX");
            divider(ui);
            section(ui, "LFO");
            knob_exp(ui, params, changes, 22, 0.05, 20.0, 4.0, "RATE");
            knob(ui, params, changes, 23, 0.0..=1.0, 0.0, ">PIT");
            knob(ui, params, changes, 24, 0.0..=1.0, 0.0, ">CUT");
        });
        ui.add_space(16.0);
        ui.horizontal(|ui| {
            section(ui, "FILT");
            knob_exp(ui, params, changes, 1, 40.0, 12000.0, 1800.0, "CUT");
            knob(ui, params, changes, 2, 0.0..=1.0, 0.18, "RES");
            knob(ui, params, changes, 3, 0.0..=1.0, 0.35, "ENV");
            knob(ui, params, changes, 17, 0.0..=1.0, 0.25, "VEL");
            knob(ui, params, changes, 26, 0.0..=1.0, 0.25, "KEY");
            knob_exp(ui, params, changes, 4, 0.001, 2.0, 0.005, "F-A");
            knob_exp(ui, params, changes, 5, 0.01, 3.0, 0.22, "F-D");
            knob(ui, params, changes, 13, 0.0..=1.0, 0.15, "F-S");
            knob_exp(ui, params, changes, 14, 0.01, 4.0, 0.18, "F-R");
            divider(ui);
            section(ui, "AMP");
            knob_exp(ui, params, changes, 6, 0.001, 2.0, 0.003, "A-A");
            knob_exp(ui, params, changes, 7, 0.01, 3.0, 0.25, "A-D");
            knob(ui, params, changes, 8, 0.0..=1.0, 0.75, "A-S");
            knob_exp(ui, params, changes, 9, 0.01, 4.0, 0.18, "A-R");
            divider(ui);
            section(ui, "OUT");

            let mode = params[28].round().clamp(0.0, 2.0) as usize;
            if ui
                .add(egui::Button::new(RichText::new(PLAY_MODE_NAMES[mode]).size(9.0)).min_size(egui::vec2(42.0, 18.0)))
                .on_hover_text("Play mode: POLY / MONO retrigger / LEGA legato")
                .clicked()
            {
                let next = ((mode + 1) % 3) as f32;
                params[28] = next;
                params[15] = if next >= 0.5 { 1.0 } else { 0.0 }; // legacy mirror
                changes.push((28, params[28]));
                changes.push((15, params[15]));
            }

            let mut reset_phase = params[27] >= 0.5;
            let phase_label = if reset_phase { "RST" } else { "FREE" };
            if widgets::toggle_button(ui, &mut reset_phase, phase_label)
                .on_hover_text("Osc phase: free-running or reset on attack")
                .changed()
            {
                params[27] = if reset_phase { 1.0 } else { 0.0 };
                changes.push((27, params[27]));
            }

            knob_exp(ui, params, changes, 16, 0.001, 1.0, 0.001, "GLIDE");
            knob(ui, params, changes, 25, 0.0..=1.0, 0.15, "CHOR");
            knob(ui, params, changes, 29, 0.0..=1.0, 1.0, "V-AMP");
            knob(ui, params, changes, 10, 0.0..=1.0, 0.7, "LEVEL");
        });
    });
}

#[derive(Clone, Copy)]
struct Voice {
    note: u8,
    velocity: f32,
    gate: bool,
    age: u64,
    /// Current (glided) fundamental in Hz; approaches the note's frequency.
    freq: f64,
    phase1: f64,
    phase2: f64,
    amp_env: Adsr,
    filt_env: Adsr,
    svf: Svf,
}

impl Voice {
    fn new() -> Self {
        Self {
            note: 0,
            velocity: 1.0,
            gate: false,
            age: 0,
            freq: 440.0,
            phase1: 0.0,
            phase2: 0.0,
            amp_env: Adsr::new(),
            filt_env: Adsr::new(),
            svf: Svf::new(),
        }
    }

    fn active(&self) -> bool {
        self.amp_env.stage != EnvStage::Idle
    }

    fn trigger(&mut self, note: u8, velocity: f32, counter: u64, reset_phase: bool) {
        self.note = note;
        self.velocity = velocity.clamp(0.0, 1.0);
        self.gate = true;
        self.age = counter;
        self.amp_env.stage = EnvStage::Attack;
        self.filt_env.stage = EnvStage::Attack;
        self.filt_env.value = 0.0;
        if reset_phase {
            self.phase1 = 0.0;
            self.phase2 = 0.0;
        }
    }

    fn release(&mut self) {
        self.gate = false;
        self.amp_env.stage = EnvStage::Release;
        self.filt_env.stage = EnvStage::Release;
    }
}

#[derive(Clone, Copy)]
struct HeldNote {
    note: u8,
    velocity: f32,
}

/// Simple stereo chorus: one mono-in delay line, two LFO-modulated taps.
struct Chorus {
    buf: Vec<f32>,
    write: usize,
    phase: f64,
}

impl Chorus {
    fn new(sample_rate: f64) -> Self {
        Self {
            buf: vec![0.0; (0.06 * sample_rate) as usize + 4],
            write: 0,
            phase: 0.0,
        }
    }

    #[inline]
    fn tap(&self, delay_samples: f64) -> f32 {
        let len = self.buf.len();
        let pos = self.write as f64 + len as f64 - delay_samples;
        let i = pos as usize % len;
        let frac = (pos - pos.floor()) as f32;
        let a = self.buf[i];
        let b = self.buf[(i + 1) % len];
        a + (b - a) * frac
    }

    #[inline]
    fn process(&mut self, dry: f32, amount: f32, sr: f64) -> (f32, f32) {
        self.buf[self.write] = dry;
        self.write = (self.write + 1) % self.buf.len();
        self.phase += 0.6 / sr;
        if self.phase >= 1.0 {
            self.phase -= 1.0;
        }
        let sweep = (self.phase * std::f64::consts::TAU).sin();
        let d1 = (0.016 + 0.007 * sweep) * sr;
        let d2 = (0.022 - 0.007 * sweep) * sr;
        let wet = amount * 0.7;
        (
            dry * (1.0 - wet * 0.5) + self.tap(d1) * wet,
            dry * (1.0 - wet * 0.5) + self.tap(d2) * wet,
        )
    }
}

pub struct Dsp {
    params: [f32; PARAMS],
    voices: [Voice; VOICES],
    counter: u64,
    level: Smoothed,
    lfo_phase: f64,
    chorus: Chorus,
    /// Held-note stack for mono last-note priority.
    held: [HeldNote; 16],
    held_len: usize,
    /// Rear SEQ CV/GATE input edge-detection: was the gate high last sample,
    /// and which note did it trigger (so a falling edge releases the right
    /// note even if CV has drifted since).
    seq_gate_on: bool,
    seq_gate_note: u8,
    /// Live pitch bend in semitones (bipolar, 0 = center) and mod-wheel
    /// position 0..1 - performance state, not params: never saved, reset
    /// with the DSP. Mod wheel adds vibrato (up to ±50 cents at the LFO's
    /// set rate) on top of the panel's own LFO->pitch depth.
    bend: f32,
    mod_wheel: f32,
}

impl Dsp {
    pub fn new(params: &[f32], sample_rate: f64) -> Self {
        let mut p = [0.0; PARAMS];
        let n = params.len().min(PARAMS);
        p[..n].copy_from_slice(&params[..n]);
        // Old projects lack the appended params; fill from defaults.
        let defaults = default_params();
        p[n..PARAMS].copy_from_slice(&defaults[n..PARAMS]);
        // Compatibility: old param 15 mono behaved as legato mono.
        if n <= 28 && p[15] >= 0.5 {
            p[28] = 2.0;
        }
        Self {
            params: p,
            voices: [Voice::new(); VOICES],
            counter: 0,
            level: Smoothed::new(p[10]),
            lfo_phase: 0.0,
            chorus: Chorus::new(sample_rate),
            held: [HeldNote { note: 0, velocity: 1.0 }; 16],
            held_len: 0,
            seq_gate_on: false,
            seq_gate_note: 0,
            bend: 0.0,
            mod_wheel: 0.0,
        }
    }

    fn play_mode(&self) -> usize {
        self.params[28].round().clamp(0.0, 2.0) as usize
    }

    fn mono(&self) -> bool {
        self.play_mode() != 0 || self.params[15] >= 0.5
    }

    fn reset_phase(&self) -> bool {
        self.params[27] >= 0.5
    }
}

#[inline]
fn osc(wave: usize, phase: f64, dt: f64) -> f64 {
    match wave {
        0 => 2.0 * phase - 1.0 - polyblep(phase, dt),
        1 => {
            let a = if phase < 0.5 { 1.0 } else { -1.0 };
            a - polyblep(phase, dt) + polyblep((phase + 0.5).fract(), dt)
        }
        _ => (phase * std::f64::consts::TAU).sin(),
    }
}

impl DeviceDsp for Dsp {
    fn set_param(&mut self, index: usize, value: f32) {
        if index < PARAMS {
            self.params[index] = value;
        }
        if index == 10 {
            self.level.target = value;
        }
        if (index == 15 || index == 28) && value >= 0.5 {
            // Entering mono/legato: silence everything except the newest voice.
            let newest = self
                .voices
                .iter()
                .enumerate()
                .filter(|(_, v)| v.active())
                .max_by_key(|(_, v)| v.age)
                .map(|(i, _)| i);
            for (i, v) in self.voices.iter_mut().enumerate() {
                if Some(i) != newest && v.active() {
                    v.release();
                }
            }
        }
        if index == 28 {
            // Mirror the new play mode back to the old mono flag so other parts
            // of the app that still inspect param 15 keep working.
            self.params[15] = if value >= 0.5 { 1.0 } else { 0.0 };
        }
    }

    fn pitch_bend(&mut self, semitones: f32) {
        self.bend = semitones;
    }

    fn control(&mut self, cc: u8, value: f32) {
        if cc == 1 {
            self.mod_wheel = value.clamp(0.0, 1.0);
        }
    }

    fn note_on(&mut self, note: u8, velocity: f32) {
        self.counter += 1;
        let reset_phase = self.reset_phase();
        if self.mono() {
            if self.held_len < self.held.len() {
                self.held[self.held_len] = HeldNote { note, velocity };
                self.held_len += 1;
            }
            let mode = self.play_mode();
            let voice = &mut self.voices[0];
            let was_gated = voice.gate;
            voice.note = note;
            voice.velocity = velocity.clamp(0.0, 1.0);
            voice.age = self.counter;
            voice.gate = true;

            // First mono note should start at its own pitch, not glide from the
            // voice's previous/default frequency. Retrigger mono also restarts.
            if !was_gated || mode == 1 {
                voice.freq = note_freq(note);
                voice.amp_env.stage = EnvStage::Attack;
                voice.filt_env.stage = EnvStage::Attack;
                voice.filt_env.value = 0.0;
                if reset_phase {
                    voice.phase1 = 0.0;
                    voice.phase2 = 0.0;
                }
            }
            // Legato mono keeps the envelopes running when another key is held.
            return;
        }
        // Poly: reuse same-note voice, else an idle one, else steal oldest.
        let voice = if let Some(v) = self.voices.iter_mut().find(|v| v.gate && v.note == note) {
            v
        } else if let Some(v) = self.voices.iter_mut().find(|v| !v.active()) {
            v
        } else {
            self.voices.iter_mut().min_by_key(|v| v.age).unwrap()
        };
        let counter = self.counter;
        voice.trigger(note, velocity, counter, reset_phase);
        voice.freq = note_freq(note); // no glide across steals in poly
    }

    fn note_off(&mut self, note: u8) {
        if self.mono() {
            // Remove from the held stack; fall back to the previous note.
            if let Some(pos) = self.held[..self.held_len].iter().rposition(|&n| n.note == note) {
                self.held.copy_within(pos + 1..self.held_len, pos);
                self.held_len -= 1;
            }
            let voice = &mut self.voices[0];
            if voice.gate && voice.note == note {
                if self.held_len > 0 {
                    let previous = self.held[self.held_len - 1];
                    voice.note = previous.note; // legato return
                    voice.velocity = previous.velocity.clamp(0.0, 1.0);
                } else {
                    voice.release();
                }
            }
            return;
        }
        for v in self.voices.iter_mut() {
            if v.gate && v.note == note {
                v.release();
            }
        }
    }

    fn all_notes_off(&mut self) {
        self.held_len = 0;
        for v in self.voices.iter_mut() {
            if v.gate {
                v.release();
            }
        }
    }

    fn process(
        &mut self,
        inputs: &[Vec<f32>],
        outputs: &mut [Vec<f32>],
        frames: usize,
        ctx: &ProcessCtx,
    ) {
        if outputs.len() < 2 {
            return;
        }
        let has_seq_input = inputs.len() >= 2;

        let sr = ctx.sample_rate;
        let p = &self.params;
        let (wave1, wave2) = (p[0].round() as usize % 3, p[18].round() as usize % 3);
        let (cutoff, res, fenv_amt) = (p[1], p[2], p[3]);
        let (f_atk, f_dec, f_sus, f_rel) = (p[4], p[5], p[13], p[14]);
        let (a_atk, a_dec, a_sus, a_rel) = (p[6], p[7], p[8], p[9]);
        let osc1_mult = 2f64.powf((p[11].round() as f64 * 1200.0 + p[12] as f64) / 1200.0);
        let osc2_mult = 2f64.powf((p[19].round() as f64 * 1200.0 + p[20] as f64) / 1200.0);
        let mix = p[21].clamp(0.0, 1.0);
        let glide_coeff = 1.0 - (-1.0 / (p[16].max(0.001) as f64 * sr)).exp();
        let vel_filter = p[17].clamp(0.0, 1.0);
        let key_track = p[26].clamp(0.0, 1.0) as f64;
        let vel_amp_amt = p[29].clamp(0.0, 1.0);
        let (lfo_rate, lfo_pitch, lfo_cut) = (p[22] as f64, p[23] as f64, p[24] as f64);
        let chorus_amt = p[25].clamp(0.0, 1.0);

        // Mono buffer first; chorus spreads to stereo at the end.
        let (left, right) = outputs.split_at_mut(1);
        left[0][..frames].fill(0.0);
        right[0][..frames].fill(0.0);

        for i in 0..frames {
            if has_seq_input {
                let gate = inputs[1][i];
                let gate_on = gate >= 0.5;
                if gate_on && !self.seq_gate_on {
                    let note = cv_to_note(inputs[0][i]);
                    self.seq_gate_note = note;
                    self.note_on(note, gate.clamp(0.0, 1.0));
                } else if !gate_on && self.seq_gate_on {
                    self.note_off(self.seq_gate_note);
                }
                self.seq_gate_on = gate_on;
            }

            self.lfo_phase += lfo_rate / sr;
            if self.lfo_phase >= 1.0 {
                self.lfo_phase -= 1.0;
            }
            let lfo = (self.lfo_phase * std::f64::consts::TAU).sin();
            // Panel LFO->pitch depth (up to ±100 cents) plus mod-wheel
            // vibrato (up to ±50 cents) share the LFO; pitch bend adds a
            // static offset in semitones on top.
            let vibrato_cents = lfo * (lfo_pitch * 100.0 + self.mod_wheel as f64 * 50.0);
            let pitch_lfo_mult = 2f64.powf(vibrato_cents / 1200.0 + self.bend as f64 / 12.0);

            let mut sum = 0.0f32;
            for v in self.voices.iter_mut() {
                if !v.active() {
                    continue;
                }
                let target = note_freq(v.note);
                v.freq += (target - v.freq) * glide_coeff;
                let base = v.freq * pitch_lfo_mult;

                let dt1 = (base * osc1_mult / sr).min(0.49);
                let dt2 = (base * osc2_mult / sr).min(0.49);
                let raw = (osc(wave1, v.phase1, dt1) * (1.0 - mix as f64)
                    + osc(wave2, v.phase2, dt2) * mix as f64) as f32;
                v.phase1 += dt1;
                if v.phase1 >= 1.0 {
                    v.phase1 -= 1.0;
                }
                v.phase2 += dt2;
                if v.phase2 >= 1.0 {
                    v.phase2 -= 1.0;
                }

                let amp = v.amp_env.next(a_atk, a_dec, a_sus, a_rel, sr);
                let fenv = v.filt_env.next(f_atk, f_dec, f_sus, f_rel, sr);
                let vel_mult = 2f64.powf((vel_filter * (v.velocity - 1.0) * 4.0) as f64);
                let key_mult = 2f64.powf(((v.note as f64 - 60.0) / 12.0) * key_track);
                let fc = (cutoff as f64
                    * 2f64.powf((fenv * fenv_amt * 5.0) as f64)
                    * vel_mult
                    * key_mult
                    * 2f64.powf(lfo * lfo_cut * 2.0))
                    .clamp(20.0, sr * 0.45);
                let vel_amp = 1.0 - vel_amp_amt + vel_amp_amt * v.velocity;
                sum += v.svf.lowpass(raw, fc, res, sr) * amp * vel_amp;
            }

            let level = self.level.next(sr) * 0.35;
            let mono_out = sum * level;
            let (l, r) = if chorus_amt > 0.001 {
                self.chorus.process(mono_out, chorus_amt, sr)
            } else {
                // Keep the delay line warm so enabling chorus is click-free.
                self.chorus.buf[self.chorus.write] = mono_out;
                self.chorus.write = (self.chorus.write + 1) % self.chorus.buf.len();
                (mono_out, mono_out)
            };
            left[0][i] = l;
            right[0][i] = r;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx() -> ProcessCtx {
        ProcessCtx { sample_rate: 44100.0, tempo_bpm: 120.0, playing: true, start_beats: 0.0 }
    }

    /// Renders `blocks` x 512 frames and estimates the fundamental from
    /// rising zero crossings on the left channel.
    fn measured_freq(dsp: &mut Dsp, blocks: usize) -> f64 {
        let frames = 512;
        let inputs = vec![vec![0.0f32; frames], vec![0.0f32; frames]];
        let mut rising = 0usize;
        let mut last = 0.0f32;
        for _ in 0..blocks {
            let mut outputs = vec![vec![0.0f32; frames], vec![0.0f32; frames]];
            dsp.process(&inputs, &mut outputs, frames, &ctx());
            for &s in &outputs[0][..frames] {
                if last <= 0.0 && s > 0.0 {
                    rising += 1;
                }
                last = s;
            }
        }
        rising as f64 / (blocks * frames) as f64 * 44100.0
    }

    /// A sine-configured patch with the LFO and chorus out of the way, so
    /// zero-crossing pitch estimates are clean.
    fn plain_sine_params() -> Vec<f32> {
        let mut p = default_params();
        p[0] = 2.0; // osc1 sine
        p[21] = 0.0; // osc1 only
        p[1] = 15000.0; // filter wide open
        p[3] = 0.0; // no filter env
        p[6] = 0.001; // instant attack
        p[8] = 1.0; // full sustain
        p[22] = 5.0; // lfo rate (harmless while depths are 0)
        p[23] = 0.0; // no panel vibrato
        p[25] = 0.0; // no chorus
        p
    }

    #[test]
    fn pitch_bend_shifts_the_fundamental_and_recenters() {
        let mut dsp = Dsp::new(&plain_sine_params(), 44100.0);
        dsp.note_on(69, 1.0); // A4 = 440 Hz
        let _ = measured_freq(&mut dsp, 4); // settle attack/glide
        let base = measured_freq(&mut dsp, 16);
        assert!((base - 440.0).abs() < 8.0, "baseline {base} != ~440");

        dsp.pitch_bend(2.0); // full wheel up at the +-2 range
        let _ = measured_freq(&mut dsp, 2);
        let bent = measured_freq(&mut dsp, 16);
        let expected = 440.0 * 2f64.powf(2.0 / 12.0);
        assert!(
            (bent - expected).abs() < 10.0,
            "bent {bent} != ~{expected} (+2 semitones)"
        );

        dsp.pitch_bend(0.0);
        let _ = measured_freq(&mut dsp, 2);
        let back = measured_freq(&mut dsp, 16);
        assert!((back - 440.0).abs() < 8.0, "recentered {back} != ~440");
    }

    #[test]
    fn mod_wheel_adds_vibrato_that_zero_wheel_does_not_have() {
        let params = plain_sine_params();
        let mut plain = Dsp::new(&params, 44100.0);
        let mut wheeled = Dsp::new(&params, 44100.0);
        plain.note_on(69, 1.0);
        wheeled.note_on(69, 1.0);
        wheeled.control(1, 1.0);

        let frames = 512;
        let inputs = vec![vec![0.0f32; frames], vec![0.0f32; frames]];
        let mut differs = false;
        for _ in 0..8 {
            let mut out_a = vec![vec![0.0f32; frames], vec![0.0f32; frames]];
            let mut out_b = vec![vec![0.0f32; frames], vec![0.0f32; frames]];
            plain.process(&inputs, &mut out_a, frames, &ctx());
            wheeled.process(&inputs, &mut out_b, frames, &ctx());
            if out_a[0]
                .iter()
                .zip(out_b[0].iter())
                .any(|(a, b)| (a - b).abs() > 1e-4)
            {
                differs = true;
            }
        }
        assert!(differs, "full mod wheel must audibly modulate pitch vs an untouched wheel");
        // And an unrelated CC must not engage it.
        let mut cc_other = Dsp::new(&params, 44100.0);
        cc_other.control(7, 1.0);
        assert!((cc_other.mod_wheel - 0.0).abs() < 1e-9);
    }

    #[test]
    fn an_unpatched_seq_input_never_triggers_a_note() {
        let params = default_params();
        let mut dsp = Dsp::new(&params, 44100.0);
        let frames = 512;
        // Two rows of pure silence - exactly what the engine feeds an
        // unconnected input pair.
        let inputs = vec![vec![0.0f32; frames], vec![0.0f32; frames]];
        let mut outputs = vec![vec![0.0f32; frames], vec![0.0f32; frames]];
        dsp.process(&inputs, &mut outputs, frames, &ctx());
        assert!(!dsp.voices.iter().any(|v| v.gate), "silence on SEQ GATE must never trigger a voice");
    }

    #[test]
    fn a_rising_gate_edge_triggers_a_note_at_the_cv_pitch_with_gate_level_as_velocity() {
        let params = default_params();
        let mut dsp = Dsp::new(&params, 44100.0);
        let frames = 256;
        let mut inputs = vec![vec![0.0f32; frames], vec![0.0f32; frames]];
        // CV 0.5 -> note 90; gate rises to 0.8 partway through the block.
        for s in &mut inputs[0] {
            *s = 0.5;
        }
        for i in 128..frames {
            inputs[1][i] = 0.8;
        }
        let mut outputs = vec![vec![0.0f32; frames], vec![0.0f32; frames]];
        dsp.process(&inputs, &mut outputs, frames, &ctx());
        let voice = dsp.voices.iter().find(|v| v.gate).expect("gate rising edge should have triggered a voice");
        assert_eq!(voice.note, cv_to_note(0.5));
        assert!((voice.velocity - 0.8).abs() < 1e-6, "gate level should set velocity, got {}", voice.velocity);
    }

    #[test]
    fn a_falling_gate_edge_releases_the_note_it_triggered() {
        let params = default_params();
        let mut dsp = Dsp::new(&params, 44100.0);
        let frames = 256;
        let mut inputs = vec![vec![0.0f32; frames], vec![0.0f32; frames]];
        for s in &mut inputs[0] {
            *s = 0.0; // note 60
        }
        for i in 0..200 {
            inputs[1][i] = 1.0; // gate high for most of the block
        }
        let mut outputs = vec![vec![0.0f32; frames], vec![0.0f32; frames]];
        dsp.process(&inputs, &mut outputs, frames, &ctx());
        let voice = dsp.voices.iter().find(|v| v.note == 60).expect("should have triggered note 60");
        assert!(!voice.gate, "gate falling edge should have released the voice");
    }

    #[test]
    fn direct_note_on_still_works_unaffected_by_an_idle_seq_input() {
        let params = default_params();
        let mut dsp = Dsp::new(&params, 44100.0);
        dsp.note_on(64, 1.0); // keyboard/sequencer path, unrelated to SEQ CV
        let frames = 64;
        let inputs = vec![vec![0.0f32; frames], vec![0.0f32; frames]];
        let mut outputs = vec![vec![0.0f32; frames], vec![0.0f32; frames]];
        dsp.process(&inputs, &mut outputs, frames, &ctx());
        assert!(dsp.voices.iter().any(|v| v.gate && v.note == 64), "direct note_on must still work with an idle SEQ input present");
    }
}
