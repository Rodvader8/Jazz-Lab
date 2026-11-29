use super::Smoothed;
use crate::graph::{DeviceDsp, ProcessCtx};
use crate::widgets;
use egui::Ui;

// Gain Tool: stereo gain utility.
// Params: 0 gain (linear, 1.0 = unity)

pub fn default_params() -> Vec<f32> {
    vec![1.0]
}

pub fn front_ui(params: &mut [f32], ui: &mut Ui, changes: &mut Vec<(usize, f32)>) {
    ui.horizontal_centered(|ui| {
        if widgets::knob(ui, &mut params[0], 0.0..=2.0, 1.0, false, "GAIN").changed() {
            changes.push((0, params[0]));
        }
    });
}

pub struct Dsp {
    gain: Smoothed,
}

impl Dsp {
    pub fn new(params: &[f32]) -> Self {
        Self {
            gain: Smoothed::new(params[0]),
        }
    }
}

impl DeviceDsp for Dsp {
    fn set_param(&mut self, index: usize, value: f32) {
        if index == 0 {
            self.gain.target = value;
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
            let gain = self.gain.next(ctx.sample_rate);
            outputs[0][i] = inputs[0][i] * gain;
            outputs[1][i] = inputs[1][i] * gain;
        }
    }
}
