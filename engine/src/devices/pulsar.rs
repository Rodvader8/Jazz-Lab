use super::{Noise, PortKind, PortSpec};
use crate::graph::{DeviceDsp, ProcessCtx};
use crate::widgets;
use egui::{RichText, Ui};

// Pulsar - Dual LFO: two independent low-frequency oscillators, each with
// its own CV output (no audio in/out at all - a pure modulation utility,
// cable it into any device's CV input, e.g. Tone Generator's PITCH CV).
// Params, per LFO (0 = LFO1 base index, 5 = LFO2 base index):
//   +0 wave (0 sine / 1 triangle / 2 square / 3 random S&H)
//   +1 rate Hz 0.02..20 (ignored when synced)
//   +2 tempo sync (0/1)
//   +3 sync division (index into seq_ui::GRID_OPTIONS)
//   +4 depth 0..1 (output amplitude, CV range is -depth..depth)

const LFO_BASE: [usize; 2] = [0, 5];

pub static OUTPUTS: [PortSpec; 2] = [
    PortSpec { name: "LFO 1", kind: PortKind::Cv },
    PortSpec { name: "LFO 2", kind: PortKind::Cv },
];

pub fn default_params() -> Vec<f32> {
    vec![0.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0, 0.0, 1.0, 1.0]
}

fn lfo_ui(params: &mut [f32], base: usize, label: &str, ui: &mut Ui, changes: &mut Vec<(usize, f32)>) {
    ui.vertical(|ui| {
        ui.label(RichText::new(label).size(9.0).strong().color(crate::theme::TEXT));
        ui.horizontal(|ui| {
            let mut wave = params[base].round() as usize;
            egui::ComboBox::from_id_salt(("pulsar_wave", base))
                .selected_text(["SINE", "TRI", "SQUARE", "S&H"][wave.min(3)])
                .width(58.0)
                .show_ui(ui, |ui| {
                    for (i, name) in ["SINE", "TRI", "SQUARE", "S&H"].iter().enumerate() {
                        ui.selectable_value(&mut wave, i, *name);
                    }
                });
            if wave != params[base].round() as usize {
                params[base] = wave as f32;
                changes.push((base, params[base]));
            }
            if widgets::knob(ui, &mut params[base + 1], 0.02..=20.0, 1.0, true, "RATE").changed() {
                changes.push((base + 1, params[base + 1]));
            }
            let mut sync = params[base + 2] >= 0.5;
            if widgets::toggle_button(ui, &mut sync, "SYNC").changed() {
                params[base + 2] = if sync { 1.0 } else { 0.0 };
                changes.push((base + 2, params[base + 2]));
            }
            let mut div = params[base + 3].round() as usize;
            egui::ComboBox::from_id_salt(("pulsar_div", base))
                .selected_text(crate::seq_ui::GRID_OPTIONS[div.min(crate::seq_ui::GRID_OPTIONS.len() - 1)].0)
                .width(56.0)
                .show_ui(ui, |ui| {
                    for (i, (name, _)) in crate::seq_ui::GRID_OPTIONS.iter().enumerate() {
                        ui.selectable_value(&mut div, i, *name);
                    }
                });
            if div != params[base + 3].round() as usize {
                params[base + 3] = div as f32;
                changes.push((base + 3, params[base + 3]));
            }
            if widgets::knob(ui, &mut params[base + 4], 0.0..=1.0, 1.0, false, "DEPTH").changed() {
                changes.push((base + 4, params[base + 4]));
            }
        });
    });
}

pub fn front_ui(params: &mut [f32], ui: &mut Ui, changes: &mut Vec<(usize, f32)>) {
    ui.horizontal_centered(|ui| {
        lfo_ui(params, LFO_BASE[0], "LFO 1", ui, changes);
        widgets::divider_v(ui, 62.0);
        lfo_ui(params, LFO_BASE[1], "LFO 2", ui, changes);
    });
}

struct LfoDsp {
    phase: f64,
    sh_value: f32,
    noise: Noise,
}

impl LfoDsp {
    fn new() -> Self {
        Self { phase: 0.0, sh_value: 0.0, noise: Noise::new() }
    }

    fn next(&mut self, wave: usize, hz: f64, sample_rate: f64) -> f32 {
        let v = match wave {
            1 => (1.0 - 4.0 * (self.phase - 0.5).abs()) as f32, // triangle, -1..1
            2 => if self.phase < 0.5 { 1.0 } else { -1.0 },
            3 => self.sh_value,
            _ => (self.phase * std::f64::consts::TAU).sin() as f32,
        };
        self.phase += hz / sample_rate;
        if self.phase >= 1.0 {
            self.phase -= 1.0;
            self.sh_value = self.noise.next();
        }
        v
    }
}

pub struct Dsp {
    params: [f32; 10],
    lfos: [LfoDsp; 2],
}

impl Dsp {
    pub fn new(params: &[f32]) -> Self {
        let mut p = [0.0; 10];
        for (i, slot) in p.iter_mut().enumerate() {
            *slot = params.get(i).copied().unwrap_or(0.0);
        }
        Self {
            params: p,
            lfos: [LfoDsp::new(), LfoDsp::new()],
        }
    }
}

impl DeviceDsp for Dsp {
    fn set_param(&mut self, index: usize, value: f32) {
        if index < 10 {
            self.params[index] = value;
        }
    }

    fn process(
        &mut self,
        _inputs: &[Vec<f32>],
        outputs: &mut [Vec<f32>],
        frames: usize,
        ctx: &ProcessCtx,
    ) {
        for (out_ch, &base) in LFO_BASE.iter().enumerate() {
            let wave = self.params[base].round() as usize;
            let sync = self.params[base + 2] >= 0.5;
            let div_idx = self.params[base + 3].round() as usize;
            let depth = self.params[base + 4];
            for out in outputs[out_ch][..frames].iter_mut() {
                let hz = if sync {
                    let beats = crate::seq_ui::GRID_OPTIONS
                        .get(div_idx)
                        .map(|&(_, b)| b)
                        .unwrap_or(1.0);
                    let period_seconds = beats * 60.0 / ctx.tempo_bpm.max(1.0);
                    1.0 / period_seconds.max(0.001)
                } else {
                    self.params[base + 1] as f64
                };
                *out = self.lfos[out_ch].next(wave, hz, ctx.sample_rate) * depth;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(tempo_bpm: f64) -> ProcessCtx {
        ProcessCtx { sample_rate: 44100.0, tempo_bpm, playing: true, start_beats: 0.0 }
    }

    #[test]
    fn free_running_sine_completes_one_cycle_in_the_expected_time() {
        let mut params = default_params();
        params[1] = 2.0; // LFO1 rate 2Hz -> 0.5s period
        let mut dsp = Dsp::new(&params);
        let frames = (44100.0 * 0.5) as usize; // exactly one period
        let mut outputs = vec![vec![0.0f32; frames], vec![0.0f32; frames]];
        dsp.process(&[], &mut outputs, frames, &ctx(120.0));
        // A full sine cycle returns close to its starting value (0.0, rising).
        assert!(outputs[0][frames - 1].abs() < 0.05, "sine should be back near zero after one full period");
    }

    #[test]
    fn depth_scales_output_amplitude() {
        let mut params = default_params();
        params[0] = 2.0; // square wave, easy peak to measure
        params[1] = 4.0;
        params[4] = 0.3; // depth
        let mut dsp = Dsp::new(&params);
        let frames = 2048;
        let mut outputs = vec![vec![0.0f32; frames], vec![0.0f32; frames]];
        dsp.process(&[], &mut outputs, frames, &ctx(120.0));
        let peak = outputs[0].iter().fold(0.0f32, |m, &s| m.max(s.abs()));
        assert!((peak - 0.3).abs() < 1e-4, "square wave at depth 0.3 should peak at exactly 0.3, got {peak}");
    }

    #[test]
    fn sync_locks_rate_to_tempo_and_division() {
        let mut params = default_params();
        params[0] = 2.0; // square wave for a clean edge to find
        params[2] = 1.0; // sync on
        params[3] = 0.0; // GRID_OPTIONS[0] = "1/4" = 1.0 beat
        let mut dsp = Dsp::new(&params);
        // At 120 BPM a quarter note is 0.5s = 22050 samples; a square wave
        // should flip from + to - exactly halfway through that period.
        let frames = 22_050;
        let mut outputs = vec![vec![0.0f32; frames], vec![0.0f32; frames]];
        dsp.process(&[], &mut outputs, frames, &ctx(120.0));
        assert!(outputs[0][100] > 0.0, "should start high");
        assert!(outputs[0][frames / 2 + 100] < 0.0, "should have flipped low by the second half of the period");
    }

    #[test]
    fn the_two_lfos_are_independent() {
        let mut params = default_params();
        params[1] = 1.0; // LFO1 1Hz
        params[6] = 5.0; // LFO2 5Hz
        let mut dsp = Dsp::new(&params);
        let frames = 4096;
        let mut outputs = vec![vec![0.0f32; frames], vec![0.0f32; frames]];
        dsp.process(&[], &mut outputs, frames, &ctx(120.0));
        // Different rates must produce different waveforms on each channel.
        assert_ne!(outputs[0][..100], outputs[1][..100]);
    }
}
