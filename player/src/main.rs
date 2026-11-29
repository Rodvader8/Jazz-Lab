//! Jazz Lab Player - the headless half of Jazz Lab.
//!
//! Loads a Pengo project and plays it, taking one command per line on stdin
//! and answering with one JSON object per line on stdout. Jazz Lab runs it as
//! a subprocess, so there is no port to manage and it dies with its parent.
//!
//! Headless here means no window, not no UI code: Pengo's device modules carry
//! their own faceplates, but nothing ever calls `eframe::run_native`, so the
//! only cost is compile time. Audio goes straight to cpal.
//!
//!     load <path>                  open a .orsn and push it to the engine
//!     play | stop | seek <beats>
//!     countin <bars>               0 turns it off
//!     tempo <bpm>
//!     loop <start> <end> | loop off
//!     click on | off
//!     mixer <channel> level|pan|mute|solo <value>
//!     patch <part> <path.orpt>     swap a part's instrument in place
//!     status
//!     render <out.wav> [bars]      offline render of the loaded project
//!     quit
//!
//! It also renders without the stdin protocol, and without opening an audio
//! device at all, so a tool can measure what the engine plays:
//!
//!     jazz-lab-player --render <project.orsn> <out.wav> [bars]
//!
//! Sample paths are relative to instruments/, so run it from there, as the
//! app does.

use std::io::{BufRead, Write};
use std::path::Path;

use pengo::devices::DeviceKind;
use pengo::engine::{self, Command, EngineHandle};
use pengo::export::{ExportSpec, render_wav};
use pengo::graph::{DeviceId, MIXER_CHANNELS, Rack};
use pengo::mixer_ui::MixerState;
use pengo::project::{Project, apply_patch, load_patch};
use pengo::sample::SampleCache;
use pengo::song::Song;

struct Player {
    engine: EngineHandle,
    rack: Rack,
    song: Song,
    mixer: MixerState,
    cache: SampleCache,
    tempo: f64,
    loaded: Option<String>,
    beats_per_bar: u32,
    countin_bars: u32,
}

/// Hi-hat closed on the Jazz Kit: channel 4, and the device answers to
/// TRIGGER_NOTE_BASE + channel.
const COUNTIN_NOTE: u8 = 40;

impl Player {
    fn load(&mut self, path: &Path) -> Result<String, String> {
        let project = Project::load(path)?;
        self.rack = project.rack;
        self.rack.normalize();
        self.song = project.song;
        self.mixer.levels = project.mixer_levels;
        self.mixer.pans = project.mixer_pans;
        self.mixer.mutes = project.mixer_mutes;
        self.mixer.solos = project.mixer_solos;
        self.mixer.master = project.mixer_master;
        self.tempo = project.tempo_bpm;

        self.push();
        self.engine.send(Command::SetTempo(project.tempo_bpm));
        self.engine.send(Command::SetTimeSig {
            num: project.time_sig_num.clamp(1, 16),
            denom: project.time_sig_denom.clamp(2, 16),
        });
        self.engine.send(Command::SetLoop {
            enabled: project.loop_enabled,
            start: project.loop_start_beats,
            end: project.loop_end_beats,
        });
        self.engine.send(Command::SetClick(project.click_enabled));

        let name = path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        self.beats_per_bar = project.time_sig_num.clamp(1, 16);
        self.loaded = Some(name.clone());
        Ok(format!(
            r#""project":"{}","tempo":{},"tracks":{},"devices":{},"loop_end":{}"#,
            escape(&name),
            project.tempo_bpm,
            self.song.tracks.len(),
            self.rack.devices.len(),
            project.loop_end_beats
        ))
    }

    /// Recompile and hand both halves to the audio thread. Mirrors the DAW's
    /// own recompile_and_push, which is the only supported way in.
    fn push(&mut self) {
        let graph = self.rack.compile(self.engine.sample_rate, &mut self.cache);
        let song = self.song.compile();
        self.engine.push_graph(graph);
        self.engine.push_song(song);
        self.mixer.push_all(&mut self.engine);
    }
}

impl Player {
    fn drum_device(&self) -> Option<DeviceId> {
        self.rack
            .devices
            .iter()
            .find(|d| d.kind == DeviceKind::DrumSampler)
            .map(|d| d.id)
    }

    /// Click a bar in before starting, so there is something to come in on.
    ///
    /// Deliberately not part of the project: the loop region covers the form,
    /// so a count-in written into the clip would fire on every repeat. Playing
    /// it live means it happens once, when you press play.
    ///
    /// This blocks, which is why the caller answers first - the count-in is
    /// real time by definition, and any command sent meanwhile simply waits.
    fn count_in(&mut self) {
        let Some(device) = self.drum_device() else { return };
        let beat = std::time::Duration::from_secs_f64(60.0 / self.tempo.max(20.0));
        for bar in 0..self.countin_bars {
            for count in 0..self.beats_per_bar {
                self.engine.send(Command::NoteOn {
                    device,
                    note: COUNTIN_NOTE,
                    // Lean on the downbeat so the bar is audible, not just a
                    // row of identical ticks.
                    velocity: if count == 0 { 0.95 } else { 0.62 },
                });
                let last = bar == self.countin_bars - 1 && count == self.beats_per_bar - 1;
                std::thread::sleep(beat);
                self.engine.send(Command::NoteOff { device, note: COUNTIN_NOTE });
                if last {
                    break;
                }
            }
        }
    }
}

impl Player {
    /// Swap one part's instrument without rebuilding the project.
    ///
    /// The parts sit in the rack in the order the generator wrote them, so a
    /// part index is just a position. Applying a patch bumps the device's
    /// revision, which is what makes the recompile take the new samples rather
    /// than keep the old DSP.
    fn swap_patch(&mut self, part: usize, path: &Path) -> Result<String, String> {
        let id = self
            .rack
            .devices
            .get(part)
            .map(|d| d.id)
            .ok_or_else(|| format!("there is no part {part}"))?;
        let patch = load_patch(path)?;
        let name = patch.name.clone();
        let device = self
            .rack
            .devices
            .iter_mut()
            .find(|d| d.id == id)
            .expect("the device was there a moment ago");
        if patch.kind != device.kind {
            return Err(format!(
                "that patch is for a {:?} and part {part} is a {:?}",
                patch.kind, device.kind
            ));
        }
        apply_patch(device, patch)?;
        device.patch_name = Some(name.clone());
        self.push();
        Ok(format!(r#""part":{part},"patch":"{}""#, escape(&name)))
    }
}

/// Render a project to a WAV offline, through Pengo's own exporter.
///
/// No audio device is involved: the exporter compiles a fresh graph and pulls
/// blocks through it as fast as the CPU allows, so nothing reaches the
/// speakers and the result is the same on every run. It renders from beat 0
/// for `bars` bars, or to the end of the song, plus the exporter's two-second
/// tail. Mixer settings are the project's as loaded; live `mixer` changes go
/// to the engine only and are not seen here.
///
/// A sample that fails to decode compiles to silence rather than an error, so
/// every one is checked first - a silent WAV would otherwise measure as a
/// transcriber that hears nothing.
#[allow(clippy::too_many_arguments)]
fn render(
    rack: &Rack,
    song: &Song,
    mixer: &MixerState,
    tempo_bpm: f64,
    beats_per_bar: u32,
    sample_rate: f64,
    cache: &mut SampleCache,
    out: &Path,
    bars: Option<f64>,
) -> Result<String, String> {
    for device in &rack.devices {
        for sample in device.samples.iter().flatten() {
            if cache.get_or_load(sample).is_none() {
                return Err(format!(
                    "{} would not decode (sample paths are relative to instruments/)",
                    sample.display()
                ));
            }
        }
    }
    let song_end = song
        .tracks
        .iter()
        .flat_map(|t| t.clips.iter())
        .map(|c| c.start + c.length)
        .fold(0.0, f64::max);
    let end_beats = match bars {
        Some(bars) if bars > 0.0 => bars * beats_per_bar as f64,
        Some(_) => return Err("bars must be positive".into()),
        None => song_end,
    };
    if end_beats <= 0.0 {
        return Err("nothing to render: the song is empty".into());
    }
    let spec = ExportSpec {
        rack,
        song,
        mixer,
        tempo_bpm,
        sample_rate,
        end_beats,
    };
    render_wav(&spec, cache, out, false)?;
    Ok(format!(
        r#""wav":"{}","beats":{},"seconds":{:.3},"sample_rate":{}"#,
        escape(&out.to_string_lossy()),
        end_beats,
        end_beats * 60.0 / tempo_bpm,
        sample_rate
    ))
}

/// `--render <project> <out.wav> [bars]`: load, render, answer, exit. Runs
/// before the engine starts, so no audio device is ever opened.
fn render_cli(args: &[String]) -> ! {
    let result = (|| {
        let (project, out) = match args {
            [project, out] | [project, out, _] => (project, out),
            _ => return Err("usage: --render <project.orsn> <out.wav> [bars]".to_string()),
        };
        let bars = args.get(2).map(|b| number(Some(b.as_str()), "bars")).transpose()?;
        let project = Project::load(Path::new(project))?;
        let mut rack = project.rack;
        rack.normalize();
        let mut mixer = MixerState::default();
        mixer.levels = project.mixer_levels;
        mixer.pans = project.mixer_pans;
        mixer.mutes = project.mixer_mutes;
        mixer.solos = project.mixer_solos;
        mixer.master = project.mixer_master;
        render(
            &rack,
            &project.song,
            &mixer,
            project.tempo_bpm,
            project.time_sig_num.clamp(1, 16),
            RENDER_SAMPLE_RATE,
            &mut SampleCache::default(),
            Path::new(out),
            bars,
        )
    })();
    match result {
        Ok(body) => {
            reply(true, &body);
            std::process::exit(0)
        }
        Err(err) => {
            reply(false, &format!(r#""error":"{}""#, escape(&err)));
            std::process::exit(1)
        }
    }
}

/// The command-line render has no device to take a rate from.
const RENDER_SAMPLE_RATE: f64 = 44100.0;

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn reply(ok: bool, body: &str) {
    let mut out = std::io::stdout().lock();
    if body.is_empty() {
        let _ = writeln!(out, r#"{{"ok":{ok}}}"#);
    } else {
        let _ = writeln!(out, r#"{{"ok":{ok},{body}}}"#);
    }
    let _ = out.flush();
}

fn number(word: Option<&str>, what: &str) -> Result<f64, String> {
    word.ok_or_else(|| format!("{what} is missing"))?
        .parse()
        .map_err(|_| format!("{what} is not a number"))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--render") {
        render_cli(&args[1..]);
    }

    let (_engine, handle) = match engine::start() {
        Ok(pair) => pair,
        Err(err) => {
            reply(false, &format!(r#""error":"no audio device: {}""#, escape(&err)));
            std::process::exit(1);
        }
    };
    // `_engine` owns the cpal stream. Dropping it stops the audio, so it has
    // to stay alive for as long as the process does.

    let mut player = Player {
        engine: handle,
        rack: Rack::new(),
        song: Song::default(),
        mixer: MixerState::default(),
        cache: SampleCache::default(),
        tempo: 120.0,
        loaded: None,
        beats_per_bar: 4,
        countin_bars: 1,
    };

    reply(true, &format!(r#""ready":true,"sample_rate":{}"#, player.engine.sample_rate));

    if let Some(path) = std::env::args().nth(1) {
        match player.load(Path::new(&path)) {
            Ok(body) => reply(true, &body),
            Err(err) => reply(false, &format!(r#""error":"{}""#, escape(&err))),
        }
    }

    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let mut words = line.split_whitespace();
        let command = words.next().unwrap_or("");
        // Paths may contain spaces, so take the rest of the line verbatim.
        let rest = line[command.len()..].trim();

        let result: Result<String, String> = match command {
            "load" => {
                if rest.is_empty() {
                    Err("load needs a path".into())
                } else {
                    player.load(Path::new(rest))
                }
            }
            "play" => {
                if player.countin_bars > 0 && player.loaded.is_some() {
                    // Answer before counting in, so the caller is not left
                    // waiting through a bar of real time.
                    reply(true, &format!(r#""counting_in":{}"#, player.countin_bars));
                    player.count_in();
                    player.engine.send(Command::Play);
                    continue;
                }
                player.engine.send(Command::Play);
                Ok(String::new())
            }
            "countin" => number(words.next(), "bars").and_then(|bars| {
                if !(0.0..=4.0).contains(&bars) {
                    return Err("count-in is 0 to 4 bars".into());
                }
                player.countin_bars = bars as u32;
                Ok(format!(r#""countin":{}"#, player.countin_bars))
            }),
            "stop" => {
                player.engine.send(Command::Stop);
                Ok(String::new())
            }
            "seek" => number(words.next(), "position").map(|beats| {
                player.engine.send(Command::SetPosition(beats));
                String::new()
            }),
            "tempo" => number(words.next(), "tempo").and_then(|bpm| {
                if !(20.0..=400.0).contains(&bpm) {
                    return Err("tempo must be between 20 and 400".into());
                }
                player.tempo = bpm;
                player.engine.send(Command::SetTempo(bpm));
                Ok(format!(r#""tempo":{bpm}"#))
            }),
            "loop" => {
                if rest == "off" {
                    player.engine.send(Command::SetLoop {
                        enabled: false,
                        start: 0.0,
                        end: 0.0,
                    });
                    Ok(String::new())
                } else {
                    let start = number(words.next(), "loop start");
                    let end = number(words.next(), "loop end");
                    match (start, end) {
                        (Ok(start), Ok(end)) if end > start => {
                            player.engine.send(Command::SetLoop { enabled: true, start, end });
                            Ok(format!(r#""loop_start":{start},"loop_end":{end}"#))
                        }
                        (Ok(_), Ok(_)) => Err("loop end must be after loop start".into()),
                        (Err(e), _) | (_, Err(e)) => Err(e),
                    }
                }
            }
            "click" => match rest {
                "on" => {
                    player.engine.send(Command::SetClick(true));
                    Ok(String::new())
                }
                "off" => {
                    player.engine.send(Command::SetClick(false));
                    Ok(String::new())
                }
                _ => Err("click takes on or off".into()),
            },
            "mixer" => {
                let channel = words.next().and_then(|w| w.parse::<usize>().ok());
                let field = words.next().unwrap_or("");
                // MIXER_CHANNELS itself addresses the master strip.
                let param = match field {
                    "level" => Some(0),
                    "pan" => Some(1),
                    "mute" => Some(2),
                    "solo" => Some(3),
                    _ => None,
                };
                match (channel, param, number(words.next(), "value")) {
                    (None, _, _) => Err("mixer needs a channel number".into()),
                    (_, None, _) => Err("mixer takes level, pan, mute or solo".into()),
                    (Some(channel), _, _) if channel > MIXER_CHANNELS => {
                        Err(format!("channel must be 0..={MIXER_CHANNELS}"))
                    }
                    (_, _, Err(err)) => Err(err),
                    (Some(channel), Some(param), Ok(value)) => {
                        // Keep the player's own copy in step too: `render`
                        // mixes from it, so without this an export ignores
                        // every mute and fader move made since the load.
                        let m = &mut player.mixer;
                        match (channel, param) {
                            (c, 0) if c == MIXER_CHANNELS => m.master = value as f32,
                            (c, _) if c == MIXER_CHANNELS => {}
                            (c, 0) => m.levels[c] = value as f32,
                            (c, 1) => m.pans[c] = value as f32,
                            (c, 2) => m.mutes[c] = value != 0.0,
                            (c, _) => m.solos[c] = value != 0.0,
                        }
                        player.engine.send(Command::SetMixer {
                            channel,
                            param,
                            value: value as f32,
                        });
                        Ok(String::new())
                    }
                }
            }
            "patch" => {
                let part = words.next().and_then(|w| w.parse::<usize>().ok());
                let path = rest.split_once(char::is_whitespace).map(|(_, p)| p.trim());
                match (part, path) {
                    (Some(part), Some(path)) if !path.is_empty() => {
                        player.swap_patch(part, Path::new(path))
                    }
                    _ => Err("patch needs a part number and a path".into()),
                }
            }
            "parts" => Ok(format!(
                r#""parts":[{}]"#,
                player
                    .rack
                    .devices
                    .iter()
                    .map(|d| format!(
                        r#"{{"name":"{}","patch":{},"kind":"{:?}"}}"#,
                        escape(d.display_name()),
                        match &d.patch_name {
                            Some(n) => format!("\"{}\"", escape(n)),
                            None => "null".into(),
                        },
                        d.kind
                    ))
                    .collect::<Vec<_>>()
                    .join(",")
            )),
            "status" => Ok(format!(
                r#""project":{},"playing":{},"position":{:.3},"tempo":{},"countin":{}"#,
                match &player.loaded {
                    Some(name) => format!("\"{}\"", escape(name)),
                    None => "null".into(),
                },
                player.engine.is_playing(),
                player.engine.position_beats(),
                player.tempo,
                player.countin_bars
            )),
            "render" => {
                // `render <out.wav> [bars]`. The path may contain spaces, so a
                // trailing number is bars only when there is something before it.
                let (path, bars) = match rest.rsplit_once(char::is_whitespace) {
                    Some((path, last)) if last.parse::<f64>().is_ok() => {
                        (path.trim(), last.parse::<f64>().ok())
                    }
                    _ => (rest, None),
                };
                if player.loaded.is_none() {
                    Err("load a project before rendering it".into())
                } else if path.is_empty() {
                    Err("render needs an output path".into())
                } else {
                    render(
                        &player.rack,
                        &player.song,
                        &player.mixer,
                        player.tempo,
                        player.beats_per_bar,
                        player.engine.sample_rate,
                        &mut player.cache,
                        Path::new(path),
                        bars,
                    )
                }
            }
            "quit" => {
                player.engine.send(Command::Stop);
                reply(true, r#""bye":true"#);
                return;
            }
            other => Err(format!("unknown command {other:?}")),
        };

        // Old graphs are freed here rather than on the audio thread.
        player.engine.collect_trash();

        match result {
            Ok(body) => reply(true, &body),
            Err(err) => reply(false, &format!(r#""error":"{}""#, escape(&err))),
        }
    }
}
