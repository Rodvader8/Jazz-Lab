use crate::graph::DeviceDsp;
use crate::sample::SampleCache;
use egui::{Color32, Ui};
use std::path::PathBuf;

// Device catalogue. One module per device; this file only dispatches.

mod comp;
mod delay;
mod drum_sampler;
mod drums;
mod eq;
mod gain;
mod matrix;
mod mixer12;
mod mixer6;
mod multi_sampler;
mod octo_rex;
mod plugin;
mod pulsar;
mod reverb;
mod rex;
mod sampler;
mod spider_cv;
mod synth;
mod tone;

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum DeviceKind {
    Synth,
    Sampler,
    MultiSampler,
    DrumSampler,
    Rex,
    OctoRex,
    PluginHost,
    DrumMachine,
    ToneGen,
    Delay,
    Reverb,
    Eq2,
    Compressor,
    LineMixer,
    LineMixer12,
    GainTool,
    Pulsar,
    SpiderCv,
    Matrix,
}

/// Order shown in the CREATE palette.
pub const ALL_KINDS: &[DeviceKind] = &[
    DeviceKind::Synth,
    DeviceKind::Sampler,
    DeviceKind::MultiSampler,
    DeviceKind::DrumSampler,
    DeviceKind::Rex,
    DeviceKind::OctoRex,
    DeviceKind::PluginHost,
    DeviceKind::DrumMachine,
    DeviceKind::ToneGen,
    DeviceKind::Delay,
    DeviceKind::Reverb,
    DeviceKind::Eq2,
    DeviceKind::Compressor,
    DeviceKind::LineMixer,
    DeviceKind::LineMixer12,
    DeviceKind::GainTool,
    DeviceKind::Pulsar,
    DeviceKind::SpiderCv,
    DeviceKind::Matrix,
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PortKind {
    Audio,
    Cv,
}

pub struct PortSpec {
    pub name: &'static str,
    pub kind: PortKind,
}

/// Convenience for stereo audio port pairs.
const fn audio2(l: &'static str, r: &'static str) -> [PortSpec; 2] {
    [
        PortSpec {
            name: l,
            kind: PortKind::Audio,
        },
        PortSpec {
            name: r,
            kind: PortKind::Audio,
        },
    ]
}

pub const STEREO_IN: [PortSpec; 2] = audio2("IN L", "IN R");
pub const STEREO_OUT: [PortSpec; 2] = audio2("OUT L", "OUT R");

pub fn name(kind: DeviceKind) -> &'static str {
    match kind {
        DeviceKind::Synth => "Poly Synth",
        DeviceKind::Sampler => "Sampler",
        DeviceKind::MultiSampler => "Multi Sampler",
        DeviceKind::DrumSampler => "Drum Sampler",
        DeviceKind::Rex => "Loop Slicer",
        DeviceKind::OctoRex => "Octo Slicer",
        DeviceKind::PluginHost => "Plugin Host (VST3)",
        DeviceKind::DrumMachine => "Drum Machine",
        DeviceKind::ToneGen => "Tone Generator",
        DeviceKind::Delay => "Digital Delay",
        DeviceKind::Reverb => "Reverb",
        DeviceKind::Eq2 => "4-Band EQ",
        DeviceKind::Compressor => "Compressor",
        DeviceKind::LineMixer => "Line Mixer 6:2",
        DeviceKind::LineMixer12 => "Line Mixer 12:2",
        DeviceKind::GainTool => "Gain Tool",
        DeviceKind::Pulsar => "Dual LFO",
        DeviceKind::SpiderCv => "CV Merger & Splitter",
        DeviceKind::Matrix => "Step Sequencer",
    }
}

/// Folder name under `presets/` this device kind's preset browser scans -
/// one dedicated, always-the-same folder per kind, so it can exist (and be
/// pointed at) long before it has anything in it. `Synth` keeps the
/// pre-existing `poly_synth` name (see the 80s preset bank); the rest are a
/// plain snake_case of the kind. Devices with sample/plugin slots
/// (`sample_slots(kind) > 0`) have their folder gitignored in the repo,
/// same reasoning as `presets/pianos/` - those patches reference absolute
/// paths outside the repo (a personal sample library, or a VST3 install
/// path) and won't resolve on another machine.
pub fn preset_slug(kind: DeviceKind) -> &'static str {
    match kind {
        DeviceKind::Synth => "poly_synth",
        DeviceKind::Sampler => "sampler",
        DeviceKind::MultiSampler => "multi_sampler",
        DeviceKind::DrumSampler => "drum_sampler",
        DeviceKind::Rex => "rex",
        DeviceKind::OctoRex => "octo_rex",
        DeviceKind::PluginHost => "plugin_host",
        DeviceKind::DrumMachine => "drum_machine",
        DeviceKind::ToneGen => "tone_gen",
        DeviceKind::Delay => "delay",
        DeviceKind::Reverb => "reverb",
        DeviceKind::Eq2 => "eq",
        DeviceKind::Compressor => "compressor",
        DeviceKind::LineMixer => "line_mixer",
        DeviceKind::LineMixer12 => "line_mixer_12",
        DeviceKind::GainTool => "gain_tool",
        DeviceKind::Pulsar => "pulsar",
        DeviceKind::SpiderCv => "spider_cv",
        DeviceKind::Matrix => "matrix",
    }
}

/// Can the user play this device with the keyboard (notes routed to it)?
pub fn playable(kind: DeviceKind) -> bool {
    matches!(
        kind,
        DeviceKind::Synth
            | DeviceKind::Sampler
            | DeviceKind::MultiSampler
            | DeviceKind::DrumSampler
            | DeviceKind::Rex
            | DeviceKind::OctoRex
            | DeviceKind::PluginHost
            | DeviceKind::DrumMachine
    )
}

/// Number of sample file slots the device exposes. (The Plugin Host reuses
/// slot 0 to persist its .vst3 path.)
pub fn sample_slots(kind: DeviceKind) -> usize {
    match kind {
        DeviceKind::Sampler => sampler::SLOTS,
        DeviceKind::MultiSampler => multi_sampler::SLOTS,
        DeviceKind::DrumSampler => drum_sampler::SLOTS,
        DeviceKind::Rex => 1,
        DeviceKind::OctoRex => octo_rex::SLOTS,
        DeviceKind::PluginHost => 1,
        _ => 0,
    }
}

/// The (offset, length) of the parameter block that belongs to a "drumset"
/// (channel sounds and shaping, NOT the step pattern), for devices that
/// have one. Used by project::save_kit/apply_kit.
pub fn kit_params(kind: DeviceKind) -> Option<(usize, usize)> {
    match kind {
        // Channel levels (steps live at 0..64).
        DeviceKind::DrumMachine => Some((64, 4)),
        // Channel level/pitch/decay/choke block (steps at 0..256).
        DeviceKind::DrumSampler => Some((256, 32)),
        _ => None,
    }
}

/// Devices whose param list is determined at runtime (plugins). Called by
/// the rack UI each frame to keep `RackDevice::params` sized to the plugin.
pub fn sync_dynamic_params(device: &mut crate::graph::RackDevice) {
    if device.kind != DeviceKind::PluginHost {
        return;
    }
    let Some(info) = device.samples[0]
        .as_ref()
        .and_then(|p| crate::plugin_host::param_info(p))
    else {
        return;
    };
    if device.params.len() != info.len() {
        device.params = info.iter().map(|p| p.default).collect();
    }
}

pub fn inputs(kind: DeviceKind) -> &'static [PortSpec] {
    match kind {
        // Notes as CV+Gate cables (see devices::cv_to_note) - rolled out to
        // every playable instrument now (started as a Synth-only proof of
        // concept). Pulsar/Matrix/SpiderCv are pure CV utilities, not
        // instruments, so they stay input-less/CV-only as before.
        DeviceKind::Synth => &synth::INPUTS,
        DeviceKind::Sampler => &sampler::INPUTS,
        DeviceKind::MultiSampler => &multi_sampler::INPUTS,
        DeviceKind::DrumSampler => &drum_sampler::INPUTS,
        DeviceKind::Rex => &rex::INPUTS,
        DeviceKind::OctoRex => &octo_rex::INPUTS,
        DeviceKind::PluginHost => &plugin::INPUTS,
        DeviceKind::DrumMachine => &drums::INPUTS,
        DeviceKind::Pulsar => &[],
        DeviceKind::ToneGen => tone::INPUTS,
        DeviceKind::LineMixer => &mixer6::INPUTS,
        DeviceKind::LineMixer12 => &mixer12::INPUTS,
        DeviceKind::Compressor => &comp::INPUTS,
        DeviceKind::SpiderCv => &spider_cv::INPUTS,
        DeviceKind::Matrix => &[],
        DeviceKind::Delay | DeviceKind::Reverb | DeviceKind::Eq2 | DeviceKind::GainTool => {
            &STEREO_IN
        }
    }
}

pub fn outputs(kind: DeviceKind) -> &'static [PortSpec] {
    match kind {
        // Pulsar/Matrix are pure CV sources - no audio output pair, so
        // they're correctly excluded from `add_device`'s auto-route-to-
        // Hardware-Interface logic (that check requires two Audio-kind
        // outputs). Spider CV has no audio ports on either side.
        DeviceKind::Pulsar => &pulsar::OUTPUTS,
        DeviceKind::Matrix => &matrix::OUTPUTS,
        DeviceKind::SpiderCv => &spider_cv::OUTPUTS,
        _ => &STEREO_OUT,
    }
}

pub fn default_params(kind: DeviceKind) -> Vec<f32> {
    match kind {
        DeviceKind::Synth => synth::default_params(),
        DeviceKind::Sampler => sampler::default_params(),
        DeviceKind::MultiSampler => multi_sampler::default_params(),
        DeviceKind::DrumSampler => drum_sampler::default_params(),
        DeviceKind::Rex => rex::default_params(),
        DeviceKind::OctoRex => octo_rex::default_params(),
        DeviceKind::PluginHost => plugin::default_params(),
        DeviceKind::DrumMachine => drums::default_params(),
        DeviceKind::ToneGen => tone::default_params(),
        DeviceKind::Delay => delay::default_params(),
        DeviceKind::Reverb => reverb::default_params(),
        DeviceKind::Eq2 => eq::default_params(),
        DeviceKind::Compressor => comp::default_params(),
        DeviceKind::LineMixer => mixer6::default_params(),
        DeviceKind::LineMixer12 => mixer12::default_params(),
        DeviceKind::GainTool => gain::default_params(),
        DeviceKind::Pulsar => pulsar::default_params(),
        DeviceKind::SpiderCv => spider_cv::default_params(),
        DeviceKind::Matrix => matrix::default_params(),
    }
}

/// Height in rack units (1U = 70 px).
pub fn height_units(kind: DeviceKind) -> u32 {
    match kind {
        DeviceKind::Synth => 3,
        DeviceKind::Sampler => 2,
        DeviceKind::MultiSampler => 6,
        DeviceKind::DrumSampler => 6,
        DeviceKind::Rex => 2,
        DeviceKind::OctoRex => 7,
        DeviceKind::PluginHost => 5,
        DeviceKind::DrumMachine => 3,
        DeviceKind::LineMixer => 2,
        DeviceKind::LineMixer12 => 3,
        DeviceKind::ToneGen => 2,
        // A plain `widgets::knob` is 62px tall; 1U's content height (70px
        // rack unit minus the faceplate's 12px top+bottom margin = 58px)
        // is already 4px too short for a SINGLE knob row, before either
        // device's item-41 additions widened the row further. Two adjacent
        // 1U devices showed this as the second one's opaque panel fill
        // covering the first one's overflowing bottom edge (paint-order,
        // same class of bug as item 36/37) - bumped to 2U for real
        // headroom rather than chasing the exact pixel-level cause further.
        DeviceKind::Delay => 2,
        DeviceKind::Reverb => 2,
        DeviceKind::Eq2 => 2,
        DeviceKind::Compressor => 2,
        DeviceKind::Pulsar => 2,
        DeviceKind::Matrix => 2,
        _ => 1,
    }
}

pub fn panel_color(kind: DeviceKind) -> Color32 {
    match kind {
        DeviceKind::Synth => Color32::from_rgb(50, 68, 76),
        DeviceKind::Sampler => Color32::from_rgb(66, 60, 72),
        DeviceKind::MultiSampler => Color32::from_rgb(58, 56, 76),
        DeviceKind::DrumSampler => Color32::from_rgb(70, 56, 48),
        DeviceKind::Rex => Color32::from_rgb(82, 66, 40),
        DeviceKind::OctoRex => Color32::from_rgb(86, 60, 34),
        DeviceKind::PluginHost => Color32::from_rgb(48, 62, 54),
        DeviceKind::DrumMachine => Color32::from_rgb(74, 52, 54),
        DeviceKind::ToneGen => Color32::from_rgb(58, 62, 70),
        DeviceKind::Delay => Color32::from_rgb(48, 56, 72),
        DeviceKind::Reverb => Color32::from_rgb(56, 62, 58),
        DeviceKind::Eq2 => Color32::from_rgb(70, 66, 50),
        DeviceKind::Compressor => Color32::from_rgb(60, 54, 68),
        DeviceKind::LineMixer => Color32::from_rgb(50, 60, 66),
        DeviceKind::LineMixer12 => Color32::from_rgb(56, 68, 76),
        DeviceKind::GainTool => Color32::from_rgb(64, 58, 52),
        DeviceKind::Pulsar => Color32::from_rgb(54, 50, 70),
        DeviceKind::SpiderCv => Color32::from_rgb(46, 54, 58),
        DeviceKind::Matrix => Color32::from_rgb(58, 46, 62),
    }
}

/// Paints the front-panel controls. Returns changed params as
/// (param index, new value) plus whether any sample slot changed (which
/// requires a graph recompile).
pub fn front_ui(
    kind: DeviceKind,
    id: crate::graph::DeviceId,
    custom_label: Option<&str>,
    params: &mut [f32],
    samples: &mut [Option<PathBuf>],
    cache: &mut SampleCache,
    ui: &mut Ui,
) -> (Vec<(usize, f32)>, bool) {
    let mut changes = Vec::new();
    let mut samples_changed = false;
    match kind {
        DeviceKind::Synth => synth::front_ui(params, ui, &mut changes),
        DeviceKind::Sampler => {
            samples_changed = sampler::front_ui(params, samples, cache, ui, &mut changes);
        }
        DeviceKind::MultiSampler => {
            samples_changed = multi_sampler::front_ui(params, samples, cache, ui, &mut changes);
        }
        DeviceKind::DrumSampler => {
            samples_changed = drum_sampler::front_ui(params, samples, cache, ui, &mut changes);
        }
        DeviceKind::Rex => {
            samples_changed = rex::front_ui(params, samples, cache, ui, &mut changes);
        }
        DeviceKind::OctoRex => {
            samples_changed = octo_rex::front_ui(params, samples, cache, ui, &mut changes);
        }
        DeviceKind::PluginHost => {
            samples_changed = plugin::front_ui(id, custom_label, params, samples, ui, &mut changes);
        }
        DeviceKind::DrumMachine => drums::front_ui(params, ui, &mut changes),
        DeviceKind::ToneGen => tone::front_ui(params, ui, &mut changes),
        DeviceKind::Delay => delay::front_ui(params, ui, &mut changes),
        DeviceKind::Reverb => reverb::front_ui(params, ui, &mut changes),
        DeviceKind::Eq2 => eq::front_ui(params, ui, &mut changes),
        DeviceKind::Compressor => comp::front_ui(params, ui, &mut changes),
        DeviceKind::LineMixer => mixer6::front_ui(params, ui, &mut changes),
        DeviceKind::LineMixer12 => mixer12::front_ui(params, ui, &mut changes),
        DeviceKind::GainTool => gain::front_ui(params, ui, &mut changes),
        DeviceKind::Pulsar => pulsar::front_ui(params, ui, &mut changes),
        DeviceKind::SpiderCv => spider_cv::front_ui(ui),
        DeviceKind::Matrix => matrix::front_ui(params, ui, &mut changes),
    }
    (changes, samples_changed)
}

pub fn make_dsp(
    kind: DeviceKind,
    id: crate::graph::DeviceId,
    params: &[f32],
    samples: &[Option<PathBuf>],
    plugin_state: Option<&str>,
    cache: &mut SampleCache,
    sample_rate: f64,
) -> Box<dyn DeviceDsp> {
    let mut resolve = |slot: usize| {
        samples
            .get(slot)
            .and_then(|p| p.as_ref())
            .and_then(|p| cache.get_or_load(p))
    };
    match kind {
        DeviceKind::Synth => Box::new(synth::Dsp::new(params, sample_rate)),
        DeviceKind::Sampler => Box::new(sampler::Dsp::new(
            params,
            std::array::from_fn(&mut resolve),
        )),
        DeviceKind::MultiSampler => Box::new(multi_sampler::Dsp::new(
            params,
            std::array::from_fn(&mut resolve),
        )),
        DeviceKind::DrumSampler => Box::new(drum_sampler::Dsp::new(
            params,
            std::array::from_fn(&mut resolve),
        )),
        DeviceKind::Rex => Box::new(rex::Dsp::new(params, resolve(0), sample_rate)),
        DeviceKind::OctoRex => Box::new(octo_rex::Dsp::new(
            params,
            std::array::from_fn(&mut resolve),
            sample_rate,
        )),
        DeviceKind::PluginHost => Box::new(plugin::Dsp::new(
            id,
            params,
            samples.first().and_then(|p| p.as_ref()),
            plugin_state,
            sample_rate,
        )),
        DeviceKind::DrumMachine => Box::new(drums::Dsp::new(params)),
        DeviceKind::ToneGen => Box::new(tone::Dsp::new(params)),
        DeviceKind::Delay => Box::new(delay::Dsp::new(params, sample_rate)),
        DeviceKind::Reverb => Box::new(reverb::Dsp::new(params, sample_rate)),
        DeviceKind::Eq2 => Box::new(eq::Dsp::new(params)),
        DeviceKind::Compressor => Box::new(comp::Dsp::new(params)),
        DeviceKind::LineMixer => Box::new(mixer6::Dsp::new(params)),
        DeviceKind::LineMixer12 => Box::new(mixer12::Dsp::new(params)),
        DeviceKind::GainTool => Box::new(gain::Dsp::new(params)),
        DeviceKind::Pulsar => Box::new(pulsar::Dsp::new(params)),
        DeviceKind::SpiderCv => Box::new(spider_cv::Dsp::new()),
        DeviceKind::Matrix => Box::new(matrix::Dsp::new(params)),
    }
}

// --- Shared DSP helpers ---------------------------------------------------

/// One-pole parameter smoother (~10 ms) to avoid zipper noise.
pub(crate) struct Smoothed {
    pub current: f32,
    pub target: f32,
}

impl Smoothed {
    pub fn new(v: f32) -> Self {
        Self {
            current: v,
            target: v,
        }
    }

    #[inline]
    pub fn next(&mut self, sample_rate: f64) -> f32 {
        let coeff = 1.0 - (-1.0 / (0.010 * sample_rate)).exp() as f32;
        self.current += (self.target - self.current) * coeff;
        self.current
    }
}

/// PolyBLEP residual to anti-alias sawtooth/square discontinuities.
#[inline]
pub(crate) fn polyblep(t: f64, dt: f64) -> f64 {
    if t < dt {
        let t = t / dt;
        2.0 * t - t * t - 1.0
    } else if t > 1.0 - dt {
        let t = (t - 1.0) / dt;
        t * t + 2.0 * t + 1.0
    } else {
        0.0
    }
}

#[inline]
pub(crate) fn note_freq(note: u8) -> f64 {
    440.0 * 2f64.powf((note as f64 - 69.0) / 12.0)
}

/// Converts a "SEQ CV" input (bipolar -1..1) to a MIDI-range note number, for
/// instruments' Sequencer Control input (Reason's term - see the reference
/// doc's "Back of the Rack" section: audio/CV/gate/sequencer-control inputs
/// are all the same family of jack, notes are just another CV+Gate signal).
/// 0.0 = note 60 (middle C), -1.0/+1.0 = notes 0/120 - a full-range bipolar
/// mapping, deliberately a different convention from a *modulation* CV like
/// Tone Generator's PITCH CV (which multiplies an existing frequency by
/// 2^cv) - this one encodes an absolute pitch, not a relative shift.
#[inline]
pub(crate) fn cv_to_note(cv: f32) -> u8 {
    (60.0 + cv.clamp(-1.0, 1.0) * 60.0).round().clamp(0.0, 127.0) as u8
}

/// Inverse of `cv_to_note` - used by the engine to inject a sequencer/
/// keyboard note as a SEQ CV/GATE signal (`Track::via_cv`) instead of
/// calling `note_on` directly.
#[inline]
pub(crate) fn note_to_cv(note: u8) -> f32 {
    (note as f32 - 60.0) / 60.0
}

/// Shared LOAD-sample button: shows the current file name, opens a native
/// picker on click, right-click clears. Returns true if the slot changed.
pub(crate) fn sample_slot_button(
    ui: &mut Ui,
    slot: &mut Option<PathBuf>,
    cache: &mut SampleCache,
    width: f32,
) -> bool {
    let label = slot
        .as_ref()
        .and_then(|p| p.file_stem())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "LOAD...".into());
    // Explicit light fill + dark text: egui's default button fill is a flat
    // dark grey that measured within ~1.1:1 contrast of these panel colours
    // (functionally invisible - the same problem the knobs had; see
    // widgets::knob). Same light brushed-metal tone as knobs/toggle_button.
    let response = ui.add(
        egui::Button::new(
            egui::RichText::new(label)
                .size(9.0)
                .color(egui::Color32::from_rgb(10, 10, 12)),
        )
        .fill(egui::Color32::from_rgb(176, 179, 184))
        .min_size(egui::vec2(width, 20.0))
        .truncate(),
    );
    let mut changed = false;
    if response.clicked() {
        let mut dialog = rfd::FileDialog::new().add_filter("Audio", crate::sample::AUDIO_EXTENSIONS);
        if let Some(dir) = slot.as_ref().and_then(|p| p.parent()) {
            dialog = dialog.set_directory(dir);
        }
        if let Some(path) = dialog.pick_file() {
            if cache.get_or_load(&path).is_some() {
                *slot = Some(path);
                changed = true;
            } else {
                crate::widgets::error_box(
                    "Sample load failed",
                    &format!(
                        "{}\nUnsupported or corrupt audio file (details in the terminal).",
                        path.display()
                    ),
                );
            }
        }
    }
    if response.secondary_clicked() && slot.is_some() {
        *slot = None;
        changed = true;
    }
    response.on_hover_text("Load audio file (right-click clears)");
    changed
}

/// Strict-cycle round-robin (NN-XT style): advances `counter` and returns
/// which of the 3 alternate slots plays next, skipping unloaded slots.
/// None when nothing is loaded. RT-safe (no allocation).
pub(crate) fn next_rr(loaded: [bool; 3], counter: &mut usize) -> Option<usize> {
    let n = loaded.iter().filter(|&&b| b).count();
    if n == 0 {
        return None;
    }
    let pick = *counter % n;
    *counter += 1;
    loaded
        .iter()
        .enumerate()
        .filter(|&(_, &b)| b)
        .nth(pick)
        .map(|(i, _)| i)
}

/// Exponential-segment ADSR (per-sample state machine). Sustain 0 with
/// matching decay/release gives an AD percussion shape.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum EnvStage {
    Idle,
    Attack,
    Decay,
    Release,
}

#[derive(Clone, Copy)]
pub(crate) struct Adsr {
    pub stage: EnvStage,
    pub value: f32,
}

impl Adsr {
    pub fn new() -> Self {
        Self {
            stage: EnvStage::Idle,
            value: 0.0,
        }
    }

    #[inline]
    fn coeff(seconds: f32, sample_rate: f64) -> f32 {
        1.0 - (-1.0 / (seconds.max(0.0005) as f64 * sample_rate)).exp() as f32
    }

    #[inline]
    pub fn next(&mut self, attack: f32, decay: f32, sustain: f32, release: f32, sr: f64) -> f32 {
        match self.stage {
            EnvStage::Idle => {}
            EnvStage::Attack => {
                // Overshoot target so the attack actually reaches 1.0.
                self.value += (1.25 - self.value) * Self::coeff(attack, sr);
                if self.value >= 1.0 {
                    self.value = 1.0;
                    self.stage = EnvStage::Decay;
                }
            }
            EnvStage::Decay => {
                self.value += (sustain - self.value) * Self::coeff(decay, sr);
            }
            EnvStage::Release => {
                self.value += (0.0 - self.value) * Self::coeff(release, sr);
                if self.value < 1e-4 {
                    self.value = 0.0;
                    self.stage = EnvStage::Idle;
                }
            }
        }
        self.value
    }
}

/// TPT (Zavalishin) state-variable filter, lowpass output.
#[derive(Clone, Copy)]
pub(crate) struct Svf {
    ic1: f32,
    ic2: f32,
}

impl Svf {
    pub fn new() -> Self {
        Self { ic1: 0.0, ic2: 0.0 }
    }

    #[inline]
    pub fn lowpass(&mut self, x: f32, cutoff: f64, res: f32, sr: f64) -> f32 {
        let g = (std::f64::consts::PI * (cutoff.clamp(20.0, sr * 0.45)) / sr).tan() as f32;
        let k = 2.0 - 1.9 * res.clamp(0.0, 1.0);
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;
        let v3 = x - self.ic2;
        let v1 = a1 * self.ic1 + a2 * v3;
        let v2 = self.ic2 + a2 * self.ic1 + a3 * v3;
        self.ic1 = 2.0 * v1 - self.ic1;
        self.ic2 = 2.0 * v2 - self.ic2;
        v2
    }
}

/// Tiny xorshift noise source (RT-safe, no rand crate).
pub(crate) struct Noise(u32);

impl Noise {
    pub fn new() -> Self {
        Self(0x9E3779B9)
    }

    /// White noise in -1..1.
    #[inline]
    pub fn next(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        (x as f32 / u32::MAX as f32) * 2.0 - 1.0
    }
}

#[cfg(test)]
mod tests {
    use super::next_rr;

    #[test]
    fn rr_cycles_and_skips_empty_slots() {
        // Full cycle 0 -> 1 -> 2 -> 0.
        let mut c = 0;
        let all = [true, true, true];
        assert_eq!(next_rr(all, &mut c), Some(0));
        assert_eq!(next_rr(all, &mut c), Some(1));
        assert_eq!(next_rr(all, &mut c), Some(2));
        assert_eq!(next_rr(all, &mut c), Some(0));

        // Empty slot 1 is skipped: 0 -> 2 -> 0.
        let mut c = 0;
        let gap = [true, false, true];
        assert_eq!(next_rr(gap, &mut c), Some(0));
        assert_eq!(next_rr(gap, &mut c), Some(2));
        assert_eq!(next_rr(gap, &mut c), Some(0));

        // Nothing loaded.
        let mut c = 0;
        assert_eq!(next_rr([false; 3], &mut c), None);
    }
}
