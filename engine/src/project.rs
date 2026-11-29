use crate::graph::{MIXER_CHANNELS, Rack};
use crate::song::Song;
use std::path::Path;

// Project persistence: everything needed to restore a session, as JSON in a
// .orsn file. Bump VERSION on breaking format changes and keep loading old
// versions where practical.

pub const VERSION: u32 = 1;
pub const EXTENSION: &str = "orsn";
pub const PATCH_EXTENSION: &str = "orpt";
pub const KIT_EXTENSION: &str = "orkit";

// --- Drumsets (kits) -------------------------------------------------------
// A kit is a drum device's sounds WITHOUT its pattern: the sample slots plus
// the channel-parameter block (levels/pitch/decay/choke), so kits can be
// swapped under an existing beat. Which params belong to the kit is defined
// per device kind by `devices::kit_params`.

#[derive(serde::Serialize)]
pub struct KitRef<'a> {
    pub version: u32,
    pub kind: crate::devices::DeviceKind,
    pub params_offset: usize,
    pub params: &'a [f32],
    pub samples: &'a [Option<std::path::PathBuf>],
}

#[derive(serde::Deserialize)]
pub struct Kit {
    pub version: u32,
    pub kind: crate::devices::DeviceKind,
    pub params_offset: usize,
    pub params: Vec<f32>,
    #[serde(default)]
    pub samples: Vec<Option<std::path::PathBuf>>,
}

pub fn save_kit(device: &crate::graph::RackDevice, path: &Path) -> Result<(), String> {
    let (offset, len) = crate::devices::kit_params(device.kind)
        .ok_or("this device has no drumset concept")?;
    let kit = KitRef {
        version: VERSION,
        kind: device.kind,
        params_offset: offset,
        params: &device.params[offset..offset + len],
        samples: &device.samples,
    };
    let json = serde_json::to_string_pretty(&kit).map_err(|e| e.to_string())?;
    std::fs::write(path, json).map_err(|e| e.to_string())
}

pub fn load_kit(path: &Path) -> Result<Kit, String> {
    let json = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let kit: Kit = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    if kit.version > VERSION {
        return Err(format!(
            "drumset version {} is newer than this build supports ({})",
            kit.version, VERSION
        ));
    }
    Ok(kit)
}

/// Overlay a kit onto a device: replaces samples and the channel-parameter
/// block, leaves the pattern (steps/resolution/length) alone.
pub fn apply_kit(device: &mut crate::graph::RackDevice, kit: Kit) -> Result<(), String> {
    if kit.kind != device.kind {
        return Err(format!(
            "drumset is for {:?}, device is {:?}",
            kit.kind, device.kind
        ));
    }
    let (offset, len) = crate::devices::kit_params(device.kind)
        .ok_or("this device has no drumset concept")?;
    if kit.params_offset != offset || kit.params.len() != len {
        return Err("drumset layout does not match this device version".into());
    }
    device.params[offset..offset + len].copy_from_slice(&kit.params);
    device.samples = kit.samples;
    device
        .samples
        .resize(crate::devices::sample_slots(device.kind), None);
    device.revision += 1;
    device.patch_dirty = false;
    Ok(())
}

// --- Device patches -------------------------------------------------------
// A patch is one device's settings: params + sample/plugin slots. Any
// device can be saved; loading requires the same device kind.

#[derive(serde::Serialize)]
pub struct PatchRef<'a> {
    pub version: u32,
    pub kind: crate::devices::DeviceKind,
    /// Optional human metadata (hand-authored preset banks fill these in;
    /// in-app saves leave them empty and the filename is the name).
    pub name: String,
    pub category: String,
    pub description: String,
    pub params: &'a [f32],
    pub samples: &'a [Option<std::path::PathBuf>],
    /// Plugin Host only: the plugin's own state blob (base64), fetched from
    /// the live instance at save time. See `RackDevice::plugin_state`.
    pub plugin_state: Option<String>,
}

#[derive(serde::Deserialize)]
pub struct Patch {
    pub version: u32,
    pub kind: crate::devices::DeviceKind,
    // Shown by the rack toolbar's preset browser (rack_ui.rs).
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub description: String,
    pub params: Vec<f32>,
    #[serde(default)]
    pub samples: Vec<Option<std::path::PathBuf>>,
    #[serde(default)]
    pub plugin_state: Option<String>,
}

pub fn save_patch(device: &crate::graph::RackDevice, path: &Path) -> Result<(), String> {
    let patch = PatchRef {
        version: VERSION,
        kind: device.kind,
        name: String::new(),
        category: String::new(),
        description: String::new(),
        params: &device.params,
        samples: &device.samples,
        // Ask the live plugin, not the device field - the field is only
        // refreshed at save points, the instance is always current.
        plugin_state: (device.kind == crate::devices::DeviceKind::PluginHost)
            .then(|| crate::plugin_host::state_b64(device.id))
            .flatten(),
    };
    let json = serde_json::to_string_pretty(&patch).map_err(|e| e.to_string())?;
    std::fs::write(path, json).map_err(|e| e.to_string())
}

pub fn load_patch(path: &Path) -> Result<Patch, String> {
    let json = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let patch: Patch = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    if patch.version > VERSION {
        return Err(format!(
            "patch version {} is newer than this build supports ({})",
            patch.version, VERSION
        ));
    }
    Ok(patch)
}

/// Apply a loaded patch to a device (kinds must match). Pads params for
/// forward compatibility and bumps the revision so the recompile replaces
/// the DSP rather than adopting stale state.
pub fn apply_patch(device: &mut crate::graph::RackDevice, patch: Patch) -> Result<(), String> {
    if patch.kind != device.kind {
        return Err(format!(
            "patch is for {:?}, device is {:?}",
            patch.kind, device.kind
        ));
    }
    device.params = patch.params;
    let defaults = crate::devices::default_params(device.kind);
    if device.params.len() < defaults.len() {
        device.params.extend_from_slice(&defaults[device.params.len()..]);
    }
    device.samples = patch.samples;
    device
        .samples
        .resize(crate::devices::sample_slots(device.kind), None);
    if device.kind == crate::devices::DeviceKind::PluginHost {
        device.plugin_state = patch.plugin_state;
        let path = device.samples.first().cloned().flatten();
        match (&device.plugin_state, &path) {
            // Applying to the live instance switches the sound immediately
            // and an open editor follows; the recompile that comes after
            // then reuses this same instance, state intact.
            (Some(state), Some(path))
                if crate::plugin_host::apply_state_live(
                    device.id,
                    path,
                    state,
                    &mut device.params,
                ) => {}
            // No live instance for this plugin (or it refused the blob):
            // drop the registry entry so the recompile loads fresh with
            // the blob applied.
            _ => crate::plugin_host::release(device.id),
        }
    }
    device.revision += 1;
    device.patch_dirty = false;
    Ok(())
}

/// Borrowed mirror of `Project` for saving without moving app state.
fn default_sig() -> u32 {
    4
}

#[derive(serde::Serialize)]
pub struct ProjectRef<'a> {
    pub version: u32,
    pub rack: &'a Rack,
    pub song: &'a Song,
    pub tempo_bpm: f64,
    pub time_sig_num: u32,
    pub time_sig_denom: u32,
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

impl ProjectRef<'_> {
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(path, json).map_err(|e| e.to_string())
    }
}

#[derive(serde::Deserialize)]
pub struct Project {
    pub version: u32,
    pub rack: Rack,
    pub song: Song,
    pub tempo_bpm: f64,
    #[serde(default = "default_sig")]
    pub time_sig_num: u32,
    #[serde(default = "default_sig")]
    pub time_sig_denom: u32,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::DeviceKind;
    use crate::song::{Clip, Note, Track};

    #[test]
    fn patch_round_trip_and_kind_guard() {
        let mut rack = Rack::new();
        let synth = rack.add_device(DeviceKind::Synth);
        let delay = rack.add_device(DeviceKind::Delay);
        {
            let device = rack.devices.iter_mut().find(|d| d.id == synth).unwrap();
            device.params[1] = 555.0; // cutoff
        }

        let path = std::env::temp_dir().join("pengo_patch_test.orpt");
        save_patch(rack.device(synth).unwrap(), &path).unwrap();
        let patch = load_patch(&path).unwrap();

        // Wrong kind refused.
        let wrong = rack.devices.iter_mut().find(|d| d.id == delay).unwrap();
        assert!(apply_patch(wrong, load_patch(&path).unwrap()).is_err());

        // Right kind applied, revision bumped.
        let device = rack.devices.iter_mut().find(|d| d.id == synth).unwrap();
        device.params[1] = 0.0;
        let rev_before = device.revision;
        apply_patch(device, patch).unwrap();
        assert_eq!(device.params[1], 555.0);
        assert_eq!(device.revision, rev_before + 1);
        std::fs::remove_file(&path).ok();
    }

    /// Every .orpt in the shipped Poly Synth starter bank must actually
    /// load and apply cleanly - same verification standard as the Rhodes
    /// Multi Sampler patches (see the map-samples skill): don't just trust
    /// hand-written/generated JSON, load it through the real loader.
    #[test]
    fn poly_synth_starter_bank_all_load_and_apply() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("presets/poly_synth");
        let entries: Vec<_> = std::fs::read_dir(&dir)
            .unwrap_or_else(|e| panic!("reading {dir:?}: {e}"))
            .filter_map(|e| e.ok())
            .filter(|e| e.path().extension().is_some_and(|ext| ext == "orpt"))
            .collect();
        assert!(!entries.is_empty(), "expected .orpt files in {dir:?}");

        for entry in entries {
            let path = entry.path();
            let patch = load_patch(&path)
                .unwrap_or_else(|e| panic!("{path:?} failed to load: {e}"));
            assert_eq!(
                patch.kind,
                DeviceKind::Synth,
                "{path:?} has kind {:?}, expected Synth",
                patch.kind
            );
            let mut rack = Rack::new();
            let synth = rack.add_device(DeviceKind::Synth);
            let device = rack.devices.iter_mut().find(|d| d.id == synth).unwrap();
            apply_patch(device, patch)
                .unwrap_or_else(|e| panic!("{path:?} failed to apply: {e}"));
            assert_eq!(
                device.params.len(),
                crate::devices::default_params(DeviceKind::Synth).len(),
                "{path:?} didn't pad/land at the full current param count"
            );
        }
    }

    /// Beyond "the JSON parses": every patch must actually produce clean,
    /// audible sound when played, not silence or a NaN/Inf blowup from a
    /// bad param combination (e.g. resonance driving the filter unstable).
    #[test]
    fn poly_synth_starter_bank_all_sound_when_played() {
        use crate::graph::ProcessCtx;
        use crate::sample::SampleCache;

        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("presets/poly_synth");
        let entries: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.path().extension().is_some_and(|ext| ext == "orpt"))
            .collect();

        let ctx = ProcessCtx { sample_rate: 44100.0, tempo_bpm: 120.0, playing: true, start_beats: 0.0 };
        for entry in entries {
            let path = entry.path();
            let patch = load_patch(&path).unwrap();
            let mut cache = SampleCache::default();
            let mut dsp = crate::devices::make_dsp(DeviceKind::Synth, 1, &patch.params, &[], None, &mut cache, 44100.0);
            dsp.note_on(60, 1.0);
            let frames = 4096;
            let mut outputs = vec![vec![0.0f32; frames], vec![0.0f32; frames]];
            dsp.process(&[], &mut outputs, frames, &ctx);
            let tail = &outputs[0][frames / 2..];
            assert!(
                tail.iter().all(|s| s.is_finite()),
                "{path:?} produced a non-finite sample (NaN/Inf) - likely an unstable filter/param combination"
            );
            assert!(
                tail.iter().any(|&s| s.abs() > 1e-4),
                "{path:?} produced no audible sound for note 60 held over {frames} frames"
            );
        }
    }

    #[test]
    fn round_trip() {
        let mut rack = Rack::new();
        let synth = rack.add_device(DeviceKind::Synth);
        rack.add_device(DeviceKind::Delay);
        let mut song = Song::default();
        song.tracks.push(Track {
            device: synth,
            clips: vec![Clip {
                start: 4.0,
                length: 4.0,
                notes: vec![Note {
                    key: 60,
                    start: 0.5,
                    length: 1.0,
                    velocity: 1.0,
                }],
            }],
            snap: 0.5, // non-default: must survive the round trip
            via_cv: true, // non-default: must survive the round trip
        });

        let path = std::env::temp_dir().join("pengo_round_trip.orsn");
        ProjectRef {
            version: VERSION,
            rack: &rack,
            song: &song,
            tempo_bpm: 128.0,
            time_sig_num: 7,
            time_sig_denom: 8,
            loop_enabled: true,
            loop_start_beats: 0.0,
            loop_end_beats: 16.0,
            click_enabled: false,
            mixer_levels: [0.5; MIXER_CHANNELS],
            mixer_pans: [0.1; MIXER_CHANNELS],
            mixer_mutes: [false; MIXER_CHANNELS],
            mixer_solos: [true; MIXER_CHANNELS],
            mixer_master: 0.9,
        }
        .save(&path)
        .unwrap();

        let loaded = Project::load(&path).unwrap();
        std::fs::remove_file(&path).ok();
        assert_eq!(loaded.version, VERSION);
        assert_eq!(loaded.rack.devices.len(), 2);
        assert_eq!(loaded.rack.connections.len(), rack.connections.len());
        assert_eq!(loaded.song.tracks.len(), 1);
        assert_eq!(loaded.song.tracks[0].clips[0].notes[0].key, 60);
        assert_eq!(loaded.song.tracks[0].snap, 0.5);
        assert!(loaded.song.tracks[0].via_cv);
        assert_eq!(loaded.tempo_bpm, 128.0);
        assert_eq!((loaded.time_sig_num, loaded.time_sig_denom), (7, 8));
        assert!(!loaded.click_enabled);
        assert_eq!(loaded.mixer_master, 0.9);
    }
}

impl Project {
    pub fn load(path: &Path) -> Result<Self, String> {
        let json = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let project: Self = serde_json::from_str(&json).map_err(|e| e.to_string())?;
        if project.version > VERSION {
            return Err(format!(
                "project version {} is newer than this build supports ({})",
                project.version, VERSION
            ));
        }
        Ok(project)
    }
}
