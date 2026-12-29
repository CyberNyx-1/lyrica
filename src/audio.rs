//! Songs: opening files, the built-in sample tune, loudness for the visuals, and playback.

use std::f32::consts::TAU;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use crate::safety;

pub const BANDS: usize = 24;
/// How many times a second the loudness of each band is measured.
pub const LEVEL_FPS: f32 = 30.0;
/// The longest song that can be opened, in seconds.
const LONGEST: u64 = 3 * 3600;
/// Waveform points per second on the timeline.
pub const PEAKS_PER_SEC: f32 = 50.0;

pub struct Song {
    /// Left and right samples in turn.
    pub samples: Vec<f32>,
    pub rate: u32,
    pub peaks: Vec<f32>,
    pub tags: Tags,
    levels: Vec<[f32; BANDS]>,
}

/// What a song file says about itself.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Tags {
    pub title: String,
    pub artist: String,
    pub album: String,
}

impl Tags {
    /// The "LIST INFO" part of a WAV file. Every length in it is checked against a limit.
    fn of_wav(path: &str) -> Option<Self> {
        use std::io::{Read, Seek, SeekFrom};
        let mut f = std::io::BufReader::new(std::fs::File::open(path).ok()?);
        let mut head = [0u8; 12];
        f.read_exact(&mut head).ok()?;
        if &head[..4] != b"RIFF" || &head[8..] != b"WAVE" {
            return None;
        }
        for _ in 0..1000 {
            let mut part = [0u8; 8];
            f.read_exact(&mut part).ok()?;
            let len = u32::from_le_bytes([part[4], part[5], part[6], part[7]]);
            if &part[..4] == b"LIST" && (4..=1_000_000).contains(&len) {
                let mut data = vec![0u8; len as usize + (len % 2) as usize];
                f.read_exact(&mut data).ok()?;
                if data.starts_with(b"INFO") {
                    return Some(Self::of_info(&data[4..len as usize]));
                }
            } else {
                f.seek(SeekFrom::Current(len as i64 + (len % 2) as i64)).ok()?;
            }
        }
        None
    }

    fn of_info(mut data: &[u8]) -> Self {
        let mut tags = Tags::default();
        while data.len() >= 8 {
            let (head, rest) = data.split_at(8);
            let len = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
            let text = &rest[..len.min(rest.len())];
            let to = match &head[..4] {
                b"INAM" => Some(&mut tags.title),
                b"IART" => Some(&mut tags.artist),
                b"IPRD" => Some(&mut tags.album),
                _ => None,
            };
            if let Some(to) = to {
                // Older programs wrote one byte for each letter.
                let text = String::from_utf8(text.to_vec()).unwrap_or_else(|_| text.iter().map(|b| *b as char).collect());
                *to = safety::clean_name(&text);
            }
            data = rest.get(len.saturating_add(len % 2)..).unwrap_or(&[]);
        }
        tags
    }

    /// A file can carry several sets of tags; the first one with an answer counts.
    fn read_all(&mut self, found: &mut symphonia::core::meta::Metadata) {
        loop {
            if let Some(set) = found.current() {
                self.read(set);
            }
            if found.pop().is_none() {
                return;
            }
        }
    }

    fn read(&mut self, found: &symphonia::core::meta::MetadataRevision) {
        use symphonia::core::meta::StandardTag;
        for tag in found.media.tags.iter().chain(found.per_track.iter().flat_map(|t| &t.metadata.tags)) {
            let (to, text) = match &tag.std {
                Some(StandardTag::TrackTitle(t)) => (&mut self.title, t),
                Some(StandardTag::Artist(t)) => (&mut self.artist, t),
                Some(StandardTag::Album(t)) => (&mut self.album, t),
                _ => continue,
            };
            if to.is_empty() {
                *to = safety::clean_name(text);
            }
        }
    }
}

#[derive(Clone, Copy, Default)]
pub struct Levels {
    pub bands: [f32; BANDS],
    pub bass: f32,
}

impl Song {
    pub fn new(samples: Vec<f32>, rate: u32) -> Self {
        let peaks = peaks(&samples, rate);
        let levels = band_levels(&samples, rate);
        Song { samples, rate, peaks, tags: Tags::default(), levels }
    }

    pub fn duration(&self) -> f32 {
        (self.samples.len() / 2) as f32 / self.rate as f32
    }

    pub fn levels(&self, t: f32) -> Levels {
        if self.levels.is_empty() || t < 0.0 {
            return Levels::default();
        }
        let x = t * LEVEL_FPS;
        let i = (x as usize).min(self.levels.len() - 1);
        let j = (i + 1).min(self.levels.len() - 1);
        let f = x.fract();
        let mut bands = [0.0; BANDS];
        for (b, out) in bands.iter_mut().enumerate() {
            *out = self.levels[i][b] * (1.0 - f) + self.levels[j][b] * f;
        }
        Levels { bands, bass: bands[..5].iter().sum::<f32>() / 5.0 }
    }

    /// One stereo sample at a time given in this song's own sample steps.
    pub fn at(&self, frame: f64) -> [f32; 2] {
        let i = frame as usize;
        let f = (frame - i as f64) as f32;
        let get = |i: usize, c: usize| self.samples.get(i * 2 + c).copied().unwrap_or(0.0);
        [0, 1].map(|c| get(i, c) * (1.0 - f) + get(i + 1, c) * f)
    }

    /// A short original tune, so everything works before a song is added.
    pub fn sample() -> Self {
        let rate = 44100u32;
        let bar = 2.5f32;
        let bars = 11;
        let n = (bar * bars as f32 * rate as f32) as usize;
        let chords: [[f32; 4]; 4] = [
            [220.0, 261.63, 329.63, 440.0],
            [174.61, 220.0, 261.63, 349.23],
            [261.63, 329.63, 392.0, 523.25],
            [196.0, 246.94, 293.66, 392.0],
        ];
        let order = [0usize, 1, 2, 3, 2, 1, 2, 3];
        let step = bar / 8.0;
        let mut seed = 7u32;
        let mut out = Vec::with_capacity(n * 2);
        for i in 0..n {
            let t = i as f32 / rate as f32;
            let b = (t / bar) as usize;
            let chord = chords[b % 4];
            let in_bar = t - b as f32 * bar;
            let s = (in_bar / step) as usize;
            let (mut l, mut r) = (0.0, 0.0);
            // Plucked notes; each keeps ringing for a few steps.
            for back in 0..4usize.min(s + 1) {
                let k = s - back;
                let age = in_bar - k as f32 * step;
                let f = chord[order[k % 8]] * 2.0;
                let v = (age * 400.0).min(1.0) * (-age * 4.0).exp() * 0.16;
                let tone = (TAU * f * t).sin() + 0.35 * (TAU * f * 2.0 * t).sin() * (-age * 6.0).exp();
                let pan = if k % 2 == 0 { 0.65 } else { 0.35 };
                l += tone * v * pan * 1.6;
                r += tone * v * (1.0 - pan) * 1.6;
            }
            // Soft held chord underneath.
            let swell = (in_bar * 3.0).min(1.0) * ((bar - in_bar) * 6.0).min(1.0);
            let pad: f32 = chord.iter().map(|f| (TAU * f * t).sin()).sum::<f32>() * 0.028 * swell;
            let beat = in_bar % (bar / 4.0);
            let kick = (TAU * (48.0 * beat + 5.0 * (1.0 - (-beat * 30.0).exp()))).sin() * (-beat * 9.0).exp() * 0.42;
            let bass = (TAU * chord[0] * 0.5 * t).sin() * 0.15 * swell;
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let noise = seed as f32 / u32::MAX as f32 * 2.0 - 1.0;
            let off = (in_bar + bar / 8.0) % (bar / 4.0);
            let hat = noise * (-off * 60.0).exp() * 0.05;
            let mid = pad + if b > 0 { kick + bass + hat } else { 0.0 };
            let fade = (t * 4.0).min(1.0) * ((n - i) as f32 / rate as f32 / 1.5).min(1.0);
            out.push((l + mid) * fade);
            out.push((r + mid) * fade);
        }
        Song::new(out, rate)
    }

    pub fn open(path: &str) -> Result<Self, String> {
        safety::steady(|| Some(Self::read(path))).unwrap_or_else(|| Err("That song file is damaged and can't be read.".into()))
    }

    fn read(path: &str) -> Result<Self, String> {
        use symphonia::core::codecs::audio::AudioDecoderOptions;
        use symphonia::core::formats::{probe::Hint, FormatOptions, TrackType};
        use symphonia::core::{errors::Error, io, meta::MetadataOptions};
        let file = std::fs::File::open(path).map_err(|_| "That song file couldn't be opened.".to_string())?;
        let mut hint = Hint::new();
        if let Some(e) = std::path::Path::new(path).extension().and_then(|e| e.to_str()) {
            hint.with_extension(e);
        }
        let unreadable = || "That file isn't a song Lyrica can read. Try MP3, M4A, WAV, FLAC or OGG.".to_string();
        let stream = io::MediaSourceStream::new(Box::new(file), Default::default());
        let mut format = symphonia::default::get_probe()
            .probe(&hint, stream, FormatOptions::default(), MetadataOptions::default())
            .map_err(|_| unreadable())?;
        let mut tags = Tags::default();
        tags.read_all(&mut format.metadata());
        if tags == Tags::default() {
            // The library loses the tags of WAV files (symphonia 0.6.1), so they are read here.
            tags = Tags::of_wav(path).unwrap_or_default();
        }
        let track = format.default_track(TrackType::Audio).ok_or_else(unreadable)?;
        let id = track.id;
        let about = track.codec_params.as_ref().and_then(|p| p.audio()).ok_or_else(unreadable)?;
        let mut decoder = symphonia::default::get_codecs()
            .make_audio_decoder(about, &AudioDecoderOptions::default())
            .map_err(|_| unreadable())?;
        let mut samples = vec![];
        let mut part: Vec<f32> = vec![];
        let mut rate = 0;
        // Damaged packets are skipped; a damaged file ends early.
        while let Ok(Some(packet)) = format.next_packet() {
            if packet.track_id != id {
                continue;
            }
            match decoder.decode(&packet) {
                Ok(audio) => {
                    let ch = audio.spec().channels().count().max(1);
                    rate = audio.spec().rate();
                    if !(4_000..=384_000).contains(&rate) {
                        return Err(unreadable());
                    }
                    part.resize(audio.samples_interleaved(), 0.0);
                    audio.copy_to_slice_interleaved(&mut part);
                    for f in part.chunks_exact(ch) {
                        samples.push(f[0]);
                        samples.push(if ch > 1 { f[1] } else { f[0] });
                    }
                    // A small file can unpack to more sound than fits in memory.
                    if samples.len() as u64 / 2 / rate as u64 > LONGEST {
                        return Err("That file is longer than three hours. Lyrica is made for songs.".into());
                    }
                }
                Err(Error::DecodeError(_)) => continue,
                Err(_) => break,
            }
        }
        if rate == 0 || samples.len() < rate as usize / 2 {
            return Err(unreadable());
        }
        Ok(Song { tags, ..Song::new(samples, rate) })
    }
}

fn peaks(samples: &[f32], rate: u32) -> Vec<f32> {
    let step = ((rate as f32 / PEAKS_PER_SEC) as usize).max(1) * 2;
    let mut p: Vec<f32> = samples.chunks(step).map(|c| c.iter().fold(0.0f32, |a, s| a.max(s.abs()))).collect();
    let top = p.iter().cloned().fold(0.01, f32::max);
    p.iter_mut().for_each(|v| *v /= top);
    p
}

fn band_levels(samples: &[f32], rate: u32) -> Vec<[f32; BANDS]> {
    const N: usize = 2048;
    let frames = samples.len() / 2;
    let count = (frames as f32 / rate as f32 * LEVEL_FPS).ceil() as usize;
    let window: Vec<f32> = (0..N).map(|i| 0.5 - 0.5 * (TAU * i as f32 / N as f32).cos()).collect();
    // Bands are spaced the way ears hear them, from 45 Hz to 11 kHz.
    let edge = |b: usize| 45.0 * (11000.0f32 / 45.0).powf(b as f32 / BANDS as f32) * N as f32 / rate as f32;
    let mut out = vec![[0.0f32; BANDS]; count];
    let (mut re, mut im) = (vec![0.0f32; N], vec![0.0f32; N]);
    for (k, row) in out.iter_mut().enumerate() {
        let mid = (k as f32 / LEVEL_FPS * rate as f32) as usize;
        for i in 0..N {
            let s = (mid + i).checked_sub(N / 2).filter(|&j| j < frames).map_or(0.0, |j| samples[j * 2] + samples[j * 2 + 1]);
            re[i] = s * 0.5 * window[i];
            im[i] = 0.0;
        }
        fft(&mut re, &mut im);
        for (b, v) in row.iter_mut().enumerate() {
            let lo = (edge(b) as usize).clamp(1, N / 2 - 1);
            let hi = (edge(b + 1) as usize).clamp(lo + 1, N / 2);
            let power = (lo..hi).map(|i| re[i] * re[i] + im[i] * im[i]).fold(0.0, f32::max);
            let db = 10.0 * (power / (N as f32 * N as f32 / 16.0) + 1e-9).log10();
            *v = ((db + 58.0 + b as f32 * 0.6) / 52.0).clamp(0.0, 1.0);
        }
    }
    // Quiet recordings get the same movement as loud ones, and bars fall gently.
    let top = out.iter().flatten().cloned().fold(0.05, f32::max);
    let mut held = [0.0f32; BANDS];
    for row in &mut out {
        for (v, h) in row.iter_mut().zip(&mut held) {
            *h = (*v / top).powf(1.6).max(*h * 0.86);
            *v = *h;
        }
    }
    out
}

fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let (sr, si) = ((TAU / len as f32).cos(), -(TAU / len as f32).sin());
        for start in (0..n).step_by(len) {
            let (mut wr, mut wi) = (1.0f32, 0.0f32);
            for k in start..start + len / 2 {
                let m = k + len / 2;
                let (tr, ti) = (re[m] * wr - im[m] * wi, re[m] * wi + im[m] * wr);
                re[m] = re[k] - tr;
                im[m] = im[k] - ti;
                re[k] += tr;
                im[k] += ti;
                (wr, wi) = (wr * sr - wi * si, wr * si + wi * sr);
            }
        }
        len <<= 1;
    }
}

struct Shared {
    song: Mutex<Option<Arc<Song>>>,
    /// Position in seconds, kept as the bits of an f64.
    pos: AtomicU64,
    playing: AtomicBool,
    volume: AtomicU32,
}

pub struct Player {
    shared: Arc<Shared>,
    stream: Option<cpal::Stream>,
    wants_sound: bool,
}

impl Player {
    /// `sound` false gives a silent player that still keeps time.
    pub fn new(sound: bool) -> Self {
        let shared = Arc::new(Shared {
            song: Mutex::new(None),
            pos: AtomicU64::new(0),
            playing: AtomicBool::new(false),
            volume: AtomicU32::new(0.9f32.to_bits()),
        });
        let stream = if sound { open_stream(shared.clone()) } else { None };
        Player { shared, stream, wants_sound: sound }
    }

    pub fn set_song(&self, song: Arc<Song>) {
        self.shared.playing.store(false, Relaxed);
        *self.shared.song.lock().unwrap() = Some(song);
        self.seek(0.0);
    }

    pub fn pos(&self) -> f32 {
        f64::from_bits(self.shared.pos.load(Relaxed)) as f32
    }

    pub fn seek(&self, t: f32) {
        self.shared.pos.store((t.max(0.0) as f64).to_bits(), Relaxed);
    }

    pub fn playing(&self) -> bool {
        self.shared.playing.load(Relaxed)
    }

    pub fn set_playing(&self, on: bool) {
        self.shared.playing.store(on, Relaxed);
    }

    pub fn volume(&self) -> f32 {
        f32::from_bits(self.shared.volume.load(Relaxed))
    }

    pub fn set_volume(&self, v: f32) {
        self.shared.volume.store(v.to_bits(), Relaxed);
    }

    /// True when sound was asked for but no speaker could be used.
    pub fn speaker_missing(&self) -> bool {
        self.wants_sound && self.stream.is_none()
    }

    /// Without a working speaker the window's own clock moves the song along.
    pub fn tick(&self, dt: f32) {
        if self.stream.is_none() && self.playing() {
            self.seek(self.pos() + dt);
        }
    }
}

fn open_stream(shared: Arc<Shared>) -> Option<cpal::Stream> {
    let device = cpal::default_host().default_output_device()?;
    let config: cpal::StreamConfig = device.default_output_config().ok()?.into();
    let ch = config.channels as usize;
    let rate = config.sample_rate as f64;
    let stream = device
        .build_output_stream(
            config,
            move |out: &mut [f32], _: &cpal::OutputCallbackInfo| {
                out.fill(0.0);
                if !shared.playing.load(Relaxed) {
                    return;
                }
                let Ok(guard) = shared.song.try_lock() else { return };
                let Some(song) = guard.as_ref() else { return };
                let before = shared.pos.load(Relaxed);
                let start = f64::from_bits(before);
                let volume = f32::from_bits(shared.volume.load(Relaxed));
                for (i, f) in out.chunks_exact_mut(ch).enumerate() {
                    let s = song.at((start + i as f64 / rate) * song.rate as f64);
                    if ch == 1 {
                        f[0] = (s[0] + s[1]) * 0.5 * volume;
                    } else {
                        f[0] = s[0] * volume;
                        f[1] = s[1] * volume;
                    }
                }
                let after = start + (out.len() / ch) as f64 / rate;
                // If the person jumped somewhere meanwhile, their jump wins.
                let _ = shared.pos.compare_exchange(before, after.to_bits(), Relaxed, Relaxed);
            },
            |_| {},
            None,
        )
        .ok()?;
    stream.play().ok()?;
    Some(stream)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_tune_is_clean_and_covers_the_sample_lyrics() {
        let s = Song::sample();
        let top = s.samples.iter().fold(0.0f32, |a, v| a.max(v.abs()));
        assert!(top > 0.3 && top < 1.0, "peak {top}");
        let end = crate::model::Project::sample().lines.last().unwrap().end;
        assert!(s.duration() >= end);
        assert!(s.levels(10.0).bands.iter().any(|v| *v > 0.3));
        assert_eq!(s.levels(1e6).bass, s.levels(1e7).bass);
    }

    #[test]
    fn wav_tags_survive_damage() {
        let info = |parts: &[(&[u8; 4], u32, &[u8])]| parts.iter().flat_map(|(k, n, d)| [&k[..], &n.to_le_bytes(), d].concat()).collect::<Vec<u8>>();
        let t = Tags::of_info(&info(&[(b"INAM", 5, b"Tune\0\0"), (b"ICMT", 2, b"xx"), (b"IART", 3, b"\xc9l\0\0"), (b"IPRD", 999_999, b"cut")]));
        assert_eq!((t.title.as_str(), t.artist.as_str(), t.album.as_str()), ("Tune", "\u{c9}l", "cut"));
        assert_eq!(Tags::of_info(&info(&[(b"INAM", u32::MAX, b"")])), Tags::default());
        assert_eq!(Tags::of_info(b"INA"), Tags::default());
        assert!(Tags::of_wav("Cargo.toml").is_none());
    }

    #[test]
    fn playback_keeps_real_time() {
        let p = Player::new(true);
        p.set_volume(0.0);
        p.set_song(Arc::new(Song::sample()));
        p.seek(5.0);
        p.set_playing(true);
        if p.speaker_missing() {
            println!("no speaker here, so only the silent clock was tested");
            p.tick(0.5);
            assert_eq!(p.pos(), 5.5);
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(1000));
        let moved = p.pos() - 5.0;
        println!("speaker clock moved {moved:.3} s in 1 s");
        assert!((0.8..1.2).contains(&moved));
    }

    #[test]
    fn a_pure_tone_lands_in_its_band() {
        let tone: Vec<f32> = (0..44100).flat_map(|i| [(TAU * 1000.0 * i as f32 / 44100.0).sin() * 0.5; 2]).collect();
        let l = Song::new(tone, 44100).levels(0.5).bands;
        let best = (0..BANDS).max_by(|a, b| l[*a].total_cmp(&l[*b])).unwrap();
        let expected = ((1000.0f32 / 45.0).ln() / (11000.0f32 / 45.0).ln() * BANDS as f32) as usize;
        assert!(best.abs_diff(expected) <= 1, "{best} vs {expected}");
    }
}
