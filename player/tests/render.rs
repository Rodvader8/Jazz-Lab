//! The offline render, run the way a measuring tool runs it: the real binary,
//! `--render`, no audio device. A known chord goes in, and the WAV has to come
//! out the right length, audible, and starting where the note was written.
//!
//! Files go in Cargo's own scratch directory under target/, not /tmp.

use std::path::{Path, PathBuf};
use std::process::Command;

use pengo::devices::DeviceKind;
use pengo::graph::{MIXER_CHANNELS, Rack};
use pengo::project::{ProjectRef, apply_patch, load_patch};
use pengo::song::{Clip, Note, Song, Track, default_snap};

const TEMPO: f64 = 120.0;
const ONSET_BEATS: f64 = 1.0; // half a second of silence first
const CHORD: [u8; 4] = [57, 60, 64, 67]; // A C E G, a C6 shape

fn instruments() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().join("instruments")
}

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("render");
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

/// One Rhodes, one chord, saved through Pengo's own serialiser.
fn chord_project(name: &str) -> PathBuf {
    let mut rack = Rack::new();
    let id = rack.add_device(DeviceKind::MultiSampler);
    let patch = load_patch(&instruments().join("multi_sampler/Fender Rhodes - Stage.orpt"))
        .expect("Rhodes patch loads");
    let device = rack.devices.iter_mut().find(|d| d.id == id).unwrap();
    apply_patch(device, patch).expect("patch applies");

    let mut song = Song::default();
    song.tracks.push(Track {
        device: id,
        clips: vec![Clip {
            start: 0.0,
            length: 4.0,
            notes: CHORD
                .iter()
                .map(|&key| Note { key, start: ONSET_BEATS, length: 1.0, velocity: 0.6 })
                .collect(),
        }],
        snap: default_snap(),
        via_cv: false,
    });

    let path = scratch(name);
    ProjectRef {
        version: 1,
        rack: &rack,
        song: &song,
        tempo_bpm: TEMPO,
        time_sig_num: 4,
        time_sig_denom: 4,
        loop_enabled: false,
        loop_start_beats: 0.0,
        loop_end_beats: 4.0,
        click_enabled: false,
        mixer_levels: [0.8; MIXER_CHANNELS],
        mixer_pans: [0.0; MIXER_CHANNELS],
        mixer_mutes: [false; MIXER_CHANNELS],
        mixer_solos: [false; MIXER_CHANNELS],
        mixer_master: 0.8,
    }
    .save(&path)
    .expect("project saves");
    path
}

/// 16-bit PCM WAV: (channels, rate, interleaved samples).
fn read_wav(path: &Path) -> (u16, u32, Vec<i16>) {
    let bytes = std::fs::read(path).expect("wav written");
    assert_eq!(&bytes[0..4], b"RIFF");
    let (mut at, mut channels, mut rate) = (12, 0, 0);
    while at + 8 <= bytes.len() {
        let id = &bytes[at..at + 4];
        let size = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().unwrap()) as usize;
        let body = &bytes[at + 8..at + 8 + size];
        if id == b"fmt " {
            channels = u16::from_le_bytes(body[2..4].try_into().unwrap());
            rate = u32::from_le_bytes(body[4..8].try_into().unwrap());
            assert_eq!(u16::from_le_bytes(body[14..16].try_into().unwrap()), 16);
        } else if id == b"data" {
            let samples = body.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
            return (channels, rate, samples);
        }
        at += 8 + size + (size & 1);
    }
    panic!("no data chunk");
}

fn player() -> Command {
    Command::new(env!("CARGO_BIN_EXE_jazz-lab-player"))
}

#[test]
fn render_writes_the_chord_where_it_was_written() {
    let project = chord_project("chord.orsn");
    let out = scratch("chord.wav");
    let run = player()
        .current_dir(instruments())
        .arg("--render")
        .arg(&project)
        .arg(&out)
        .arg("1")
        .output()
        .unwrap();
    let reply = String::from_utf8_lossy(&run.stdout);
    assert!(run.status.success(), "render failed: {reply}");
    assert!(reply.contains(r#""ok":true"#), "{reply}");

    let (channels, rate, samples) = read_wav(&out);
    assert_eq!((channels, rate), (2, 44100));
    // One bar of 4/4 at 120 is two seconds, and the exporter adds a two-second tail.
    let frames = samples.len() / 2;
    assert_eq!(frames, 4 * 44100, "one bar plus the tail");

    let peak = samples.iter().map(|s| s.unsigned_abs()).max().unwrap();
    assert!(peak > 2000, "nearly silent, peak {peak}");

    // Silent before the note, sounding just after it. The exporter fires
    // events at the start of the 512-frame block they fall in, and a sample
    // may carry a little lead-in, so allow a block early and 30ms late.
    let written = (ONSET_BEATS * 60.0 / TEMPO * 44100.0) as usize;
    let first = samples.iter().position(|s| s.unsigned_abs() > peak / 20).unwrap() / 2;
    assert!(
        first + 512 >= written && first <= written + 1323,
        "first sound at frame {first}, note written at {written}"
    );
}

#[test]
fn render_refuses_when_samples_cannot_be_found() {
    // Run from outside instruments/: every sample path is relative, so none
    // resolve. That must fail loudly, not render a silent file.
    let project = chord_project("missing.orsn");
    let out = scratch("never.wav");
    let run = player()
        .current_dir(env!("CARGO_TARGET_TMPDIR"))
        .arg("--render")
        .arg(&project)
        .arg(&out)
        .output()
        .unwrap();
    assert!(!run.status.success());
    assert!(String::from_utf8_lossy(&run.stdout).contains("would not decode"));
}
