use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use symphonia::core::codecs::CodecParameters;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::formats::probe::Hint;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

// Sample loading (WAV/AIFF/MP3/FLAC/OGG via symphonia 0.6) and the UI-side
// cache. Samples are decoded once on the UI thread into immutable
// Arc<SampleData>; DSPs get cheap Arc clones at graph compile time, so the
// audio thread never touches the filesystem.

pub const AUDIO_EXTENSIONS: &[&str] = &["wav", "aif", "aiff", "mp3", "flac", "ogg"];

pub struct SampleData {
    pub sample_rate: f64,
    /// 1 (mono) or 2 (stereo) channels of de-interleaved f32.
    pub channels: Vec<Vec<f32>>,
}

impl SampleData {
    pub fn frames(&self) -> usize {
        self.channels.first().map(|c| c.len()).unwrap_or(0)
    }

    /// Sample value with linear interpolation, safe past the end.
    #[inline]
    pub fn interp(&self, channel: usize, pos: f64) -> f32 {
        let ch = &self.channels[channel.min(self.channels.len() - 1)];
        let i = pos as usize;
        if i + 1 >= ch.len() {
            return ch.get(i).copied().unwrap_or(0.0);
        }
        let frac = (pos - i as f64) as f32;
        ch[i] + (ch[i + 1] - ch[i]) * frac
    }
}

#[derive(Default)]
pub struct SampleCache {
    map: HashMap<PathBuf, Arc<SampleData>>,
}

impl SampleCache {
    /// Loads (or returns the cached) sample. Logs and returns None on error.
    pub fn get_or_load(&mut self, path: &Path) -> Option<Arc<SampleData>> {
        if let Some(sample) = self.map.get(path) {
            return Some(Arc::clone(sample));
        }
        match load_sample(path) {
            Ok(data) => {
                let arc = Arc::new(data);
                self.map.insert(path.to_path_buf(), Arc::clone(&arc));
                Some(arc)
            }
            Err(err) => {
                eprintln!("failed to load sample {}: {err}", path.display());
                None
            }
        }
    }
}

fn load_sample(path: &Path) -> Result<SampleData, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|e| format!("unrecognised format: {e}"))?;

    let (track_id, audio_params) = format
        .tracks()
        .iter()
        .find_map(|t| match &t.codec_params {
            Some(CodecParameters::Audio(p)) => Some((t.id, p.clone())),
            _ => None,
        })
        .ok_or("no audio track")?;

    let mut sample_rate = audio_params.sample_rate.unwrap_or(44100) as f64;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(&audio_params, &AudioDecoderOptions::default())
        .map_err(|e| format!("no decoder: {e}"))?;

    let mut channels: Vec<Vec<f32>> = Vec::new();
    let mut interleaved: Vec<f32> = Vec::new();

    loop {
        let packet = match format.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            Err(e) => return Err(format!("read error: {e}")),
        };
        if packet.track_id != track_id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(decoded) => {
                let spec = decoded.spec();
                let src_channels = spec.channels().count();
                if channels.is_empty() {
                    channels = vec![Vec::new(); src_channels.min(2)];
                    sample_rate = spec.rate() as f64;
                }
                interleaved.clear();
                decoded.copy_to_vec_interleaved(&mut interleaved);
                for frame in interleaved.chunks(src_channels) {
                    for (c, out) in channels.iter_mut().enumerate() {
                        out.push(frame[c]);
                    }
                }
            }
            // Skip corrupt packets, keep whatever decodes.
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(e) => return Err(format!("decode error: {e}")),
        }
    }

    if channels.is_empty() || channels[0].is_empty() {
        return Err("no audio data decoded".into());
    }
    Ok(SampleData {
        sample_rate,
        channels,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Minimal 16-bit PCM WAV writer for the test.
    fn write_wav(path: &Path, samples: &[i16], sample_rate: u32) {
        let data_len = (samples.len() * 2) as u32;
        let mut bytes = Vec::new();
        bytes.extend(b"RIFF");
        bytes.extend((36 + data_len).to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());
        bytes.extend(1u16.to_le_bytes()); // PCM
        bytes.extend(1u16.to_le_bytes()); // mono
        bytes.extend(sample_rate.to_le_bytes());
        bytes.extend((sample_rate * 2).to_le_bytes());
        bytes.extend(2u16.to_le_bytes());
        bytes.extend(16u16.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend(data_len.to_le_bytes());
        for s in samples {
            bytes.extend(s.to_le_bytes());
        }
        std::fs::write(path, bytes).unwrap();
    }

    #[test]
    fn decode_wav() {
        let path = std::env::temp_dir().join("pengo_decode_test.wav");
        // 1000 samples of a ramp at 22050 Hz.
        let samples: Vec<i16> = (0..1000).map(|i| (i * 30) as i16).collect();
        write_wav(&path, &samples, 22050);

        let data = load_sample(&path).unwrap();
        std::fs::remove_file(&path).ok();
        assert_eq!(data.sample_rate, 22050.0);
        assert_eq!(data.channels.len(), 1);
        assert_eq!(data.frames(), 1000);
        // Value check: sample 100 = 3000/32768.
        assert!((data.channels[0][100] - 3000.0 / 32768.0).abs() < 1e-3);
        // Interpolation midpoint between samples 10 (300) and 11 (330).
        let mid = data.interp(0, 10.5);
        assert!((mid - 315.0 / 32768.0).abs() < 1e-3);
    }
}
