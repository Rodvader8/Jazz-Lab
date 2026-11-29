use super::{PortSpec, STEREO_IN, Smoothed};
use crate::graph::{DeviceDsp, ProcessCtx};
use crate::widgets;
use egui::{RichText, Ui};

// Line Mixer 12:2 - twelve stereo channels with level, pan and mute, plus a
// master level, summed to stereo. A bigger sibling of Line Mixer 6:2
// (`mixer6.rs`) rather than that device resized in place - inserting more
// channels into an existing device's param layout would shift where its
// master param lives, silently corrupting every already-saved project's
// interpretation of that value (same reasoning as Dr. Octo Rex not just
// bumping Multi Sampler's ZONES). Level is a sliding fader here (Reason's
// own mixer devices use faders, not knobs, for level) instead of the 6:2's
// knob - per-channel layout is stacked vertically (label/pan/fader/mute) to
// match the Main Mixer's own channel-strip convention, which also keeps
// each channel column narrow enough that 12 of them plus master comfortably
// fit the rack's width without a horizontal scrollbar.
// Params: ch*3+0 level, ch*3+1 pan (-1..1), ch*3+2 mute (0/1); 36 master

pub const CHANNELS: usize = 12;
const FADER_H: f32 = 90.0;

pub static INPUTS: [PortSpec; CHANNELS * 2] = [
    PortSpec { name: "1 L", kind: STEREO_IN[0].kind },
    PortSpec { name: "1 R", kind: STEREO_IN[0].kind },
    PortSpec { name: "2 L", kind: STEREO_IN[0].kind },
    PortSpec { name: "2 R", kind: STEREO_IN[0].kind },
    PortSpec { name: "3 L", kind: STEREO_IN[0].kind },
    PortSpec { name: "3 R", kind: STEREO_IN[0].kind },
    PortSpec { name: "4 L", kind: STEREO_IN[0].kind },
    PortSpec { name: "4 R", kind: STEREO_IN[0].kind },
    PortSpec { name: "5 L", kind: STEREO_IN[0].kind },
    PortSpec { name: "5 R", kind: STEREO_IN[0].kind },
    PortSpec { name: "6 L", kind: STEREO_IN[0].kind },
    PortSpec { name: "6 R", kind: STEREO_IN[0].kind },
    PortSpec { name: "7 L", kind: STEREO_IN[0].kind },
    PortSpec { name: "7 R", kind: STEREO_IN[0].kind },
    PortSpec { name: "8 L", kind: STEREO_IN[0].kind },
    PortSpec { name: "8 R", kind: STEREO_IN[0].kind },
    PortSpec { name: "9 L", kind: STEREO_IN[0].kind },
    PortSpec { name: "9 R", kind: STEREO_IN[0].kind },
    PortSpec { name: "10 L", kind: STEREO_IN[0].kind },
    PortSpec { name: "10 R", kind: STEREO_IN[0].kind },
    PortSpec { name: "11 L", kind: STEREO_IN[0].kind },
    PortSpec { name: "11 R", kind: STEREO_IN[0].kind },
    PortSpec { name: "12 L", kind: STEREO_IN[0].kind },
    PortSpec { name: "12 R", kind: STEREO_IN[0].kind },
];

pub fn default_params() -> Vec<f32> {
    let mut p = Vec::with_capacity(CHANNELS * 3 + 1);
    for _ in 0..CHANNELS {
        p.extend([0.8, 0.0, 0.0]);
    }
    p.push(0.8);
    p
}

pub fn front_ui(params: &mut [f32], ui: &mut Ui, changes: &mut Vec<(usize, f32)>) {
    ui.horizontal(|ui| {
        for ch in 0..CHANNELS {
            ui.vertical(|ui| {
                ui.label(
                    RichText::new(format!("CH {}", ch + 1))
                        .size(9.0)
                        .strong()
                        .color(crate::theme::TEXT),
                );
                let idx = ch * 3;
                if widgets::knob_small(ui, &mut params[idx + 1], -1.0..=1.0, 0.0, "PAN")
                    .changed()
                {
                    changes.push((idx + 1, params[idx + 1]));
                }
                if widgets::fader(ui, &mut params[idx], FADER_H).changed() {
                    changes.push((idx, params[idx]));
                }
                let mute_idx = ch * 3 + 2;
                let mut muted = params[mute_idx] >= 0.5;
                if widgets::toggle_button(ui, &mut muted, "MUTE").changed() {
                    params[mute_idx] = if muted { 1.0 } else { 0.0 };
                    changes.push((mute_idx, params[mute_idx]));
                }
            });
            widgets::divider_v(ui, FADER_H + 60.0);
        }
        let master_idx = CHANNELS * 3;
        if widgets::knob(ui, &mut params[master_idx], 0.0..=1.0, 0.8, false, "MASTER").changed() {
            changes.push((master_idx, params[master_idx]));
        }
    });
}

pub struct Dsp {
    levels: [Smoothed; CHANNELS],
    pans: [f32; CHANNELS],
    mutes: [f32; CHANNELS],
    master: Smoothed,
}

impl Dsp {
    pub fn new(params: &[f32]) -> Self {
        Self {
            levels: std::array::from_fn(|ch| Smoothed::new(params[ch * 3])),
            pans: std::array::from_fn(|ch| params[ch * 3 + 1]),
            mutes: std::array::from_fn(|ch| params[ch * 3 + 2]),
            master: Smoothed::new(params[CHANNELS * 3]),
        }
    }
}

impl DeviceDsp for Dsp {
    fn set_param(&mut self, index: usize, value: f32) {
        if index == CHANNELS * 3 {
            self.master.target = value;
        } else {
            let (ch, what) = (index / 3, index % 3);
            match what {
                0 => self.levels[ch].target = value,
                1 => self.pans[ch] = value,
                _ => self.mutes[ch] = value,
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
        for i in 0..frames {
            let master = self.master.next(ctx.sample_rate);
            let mut sum = [0.0f32; 2];
            for ch in 0..CHANNELS {
                if self.mutes[ch] >= 0.5 {
                    self.levels[ch].next(ctx.sample_rate);
                    continue;
                }
                let level = self.levels[ch].next(ctx.sample_rate);
                // Equal-power pan.
                let angle = (self.pans[ch] + 1.0) * std::f32::consts::FRAC_PI_4;
                sum[0] += inputs[ch * 2][i] * level * angle.cos();
                sum[1] += inputs[ch * 2 + 1][i] * level * angle.sin();
            }
            outputs[0][i] = sum[0] * master;
            outputs[1][i] = sum[1] * master;
        }
    }
}
