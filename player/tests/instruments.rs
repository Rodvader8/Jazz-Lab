//! The instruments and generated projects, checked against the engine's own
//! loader and decoder. A patch is JSON we wrote, so it is a claim until the
//! engine accepts it: Python can open WAVs that symphonia rejects, which is how
//! an unplayable bass once passed our own checks.
//!
//! Sample paths are relative to instruments/, which is the player's working
//! directory at runtime, so the tests run from there too.

use std::path::{Path, PathBuf};

use pengo::devices::{self, DeviceKind};
use pengo::graph::{HARDWARE_ID, Rack};
use pengo::project::{KIT_EXTENSION, PATCH_EXTENSION, Project, apply_patch, load_kit, load_patch};
use pengo::sample::SampleCache;

fn app_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

/// Every test sets the same directory, so running them in parallel is safe.
fn enter_instruments() -> PathBuf {
    let dir = app_root().join("instruments");
    std::env::set_current_dir(&dir).expect("instruments/ exists");
    dir
}

#[test]
fn instrument_patches_load_and_decode() {
    let root = enter_instruments();
    let mut cache = SampleCache::default();
    let mut checked = 0;

    for (slug, kind) in [
        ("multi_sampler", DeviceKind::MultiSampler),
        ("drum_sampler", DeviceKind::DrumSampler),
    ] {
        let Ok(dir) = std::fs::read_dir(root.join(slug)) else { continue };
        for entry in dir {
            let path = entry.unwrap().path();
            let ext = path.extension().map(|e| e.to_string_lossy().to_string());

            // Drumsets carry only the channel block, so they are checked
            // through load_kit rather than as a whole patch.
            if ext.as_deref() == Some(KIT_EXTENSION) {
                let kit = load_kit(&path).expect("drumset parses");
                assert_eq!(kit.kind, kind);
                let (offset, len) = devices::kit_params(kind).unwrap();
                assert_eq!(kit.params_offset, offset, "drumset block offset");
                assert_eq!(kit.params.len(), len, "drumset block length");
                checked += 1;
                continue;
            }
            if ext.as_deref() != Some(PATCH_EXTENSION) {
                continue;
            }

            let patch = load_patch(&path).expect("patch parses");
            assert_eq!(patch.kind, kind, "patch is in the wrong device folder");

            let mut rack = Rack::new();
            let id = rack.add_device(kind);
            let device = rack.devices.iter_mut().find(|d| d.id == id).unwrap();
            apply_patch(device, patch).expect("patch applies");

            assert_eq!(device.params.len(), devices::default_params(kind).len());
            assert_eq!(device.samples.len(), devices::sample_slots(kind));

            let mut loaded = 0;
            for (slot, sample) in device.samples.iter().enumerate() {
                let Some(sample_path) = sample else { continue };
                assert!(
                    sample_path.is_relative(),
                    "{} slot {slot} points outside the app: {}",
                    path.display(),
                    sample_path.display()
                );
                let data = cache.get_or_load(sample_path.as_ref()).unwrap_or_else(|| {
                    panic!("slot {slot} would not decode: {}", sample_path.display())
                });
                assert!(data.frames() > 0, "slot {slot} decoded to nothing");
                loaded += 1;
            }
            assert!(loaded > 0, "patch references no playable samples");

            if kind == DeviceKind::MultiSampler {
                for zone in 0..loaded {
                    let base = zone * 6;
                    assert!(
                        device.params[base] <= device.params[base + 1],
                        "zone {zone} has an inverted key range"
                    );
                }
            }
            checked += 1;
        }
    }
    assert!(checked > 0, "no patches found to check");
}

/// Loads every generated project and checks it would actually play: devices
/// restore, samples decode, notes sit inside their clips. Projects are built
/// on demand, so an empty folder is not a failure.
#[test]
fn generated_projects_load_and_play() {
    enter_instruments();
    let Ok(entries) = std::fs::read_dir(app_root().join("projects")) else { return };
    let mut cache = SampleCache::default();

    for entry in entries {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "orsn") {
            continue;
        }
        let project = Project::load(&path).expect("project loads");
        let name = path.file_stem().unwrap().to_string_lossy();

        assert!(project.tempo_bpm > 0.0, "{name}: tempo must be positive");
        assert!(project.time_sig_num > 0);
        assert!(
            project.loop_end_beats > project.loop_start_beats,
            "{name}: loop region is empty, nothing would repeat"
        );

        for track in &project.song.tracks {
            let device = project.rack.device(track.device).expect("track points at a real device");
            assert!(devices::playable(device.kind), "{name}: track targets an unplayable device");
            for clip in &track.clips {
                for note in &clip.notes {
                    assert!(
                        note.start >= 0.0 && note.start < clip.length,
                        "{name}: note starts outside its clip and would never sound"
                    );
                    assert!(note.length > 0.0 && note.velocity > 0.0);
                }
            }
        }

        // Every device reaches the mixer, or it is inaudible.
        for device in &project.rack.devices {
            let wired = project
                .rack
                .connections
                .iter()
                .any(|c| c.from.device == device.id && c.to.device == HARDWARE_ID);
            assert!(wired, "{name}: {} is not connected to the mixer", device.display_name());
            assert_eq!(device.params.len(), devices::default_params(device.kind).len());
            for sample in device.samples.iter().flatten() {
                assert!(sample.is_relative(), "{name}: sample outside the app: {}", sample.display());
                let data = cache
                    .get_or_load(sample.as_ref())
                    .unwrap_or_else(|| panic!("{name}: sample would not decode: {}", sample.display()));
                assert!(data.frames() > 0);
            }
        }

        let compiled = project.song.compile();
        assert!(!compiled.events.is_empty(), "{name}: compiles to no note events");
    }
}
