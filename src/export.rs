//! Saves the finished video as an MP4 (H.264 picture, AAC sound) with the encoder built into Windows.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

use crate::audio::Song;
use crate::media::MediaStore;
use crate::model::Project;
use crate::render::Renderer;

pub const AUDIO_RATE: u32 = 48000;

#[derive(Clone)]
pub struct Settings {
    pub short_side: u32,
    pub fps: u32,
    pub path: PathBuf,
}

/// Watched by the window while the export runs on its own thread.
#[derive(Default)]
pub struct Job {
    pub done: AtomicU32,
    pub total: AtomicU32,
    pub cancel: AtomicBool,
    pub result: Mutex<Option<Result<(), String>>>,
}

pub fn start(project: Project, song: Arc<Song>, settings: Settings) -> Arc<Job> {
    let job = Arc::new(Job::default());
    let j = job.clone();
    std::thread::spawn(move || {
        let work = std::panic::AssertUnwindSafe(|| run(&project, &song, &settings, &j));
        let r = std::panic::catch_unwind(work).unwrap_or_else(|_| Err("Something went wrong while making the video.".into()));
        *j.result.lock().unwrap() = Some(r);
    });
    job
}

/// Bits per second: sharp text needs a little more than ordinary footage.
pub fn video_bitrate(w: u32, h: u32, fps: u32) -> u32 {
    ((w as f64 * h as f64 * fps as f64 * 0.13) as u32).clamp(1_500_000, 60_000_000)
}

pub fn run(project: &Project, song: &Song, set: &Settings, job: &Job) -> Result<(), String> {
    let (w, h) = project.ratio.size(set.short_side);
    let clip = project.range(song.duration());
    let frames = ((clip.1 - clip.0) * set.fps as f32).round().max(1.0) as u32;
    job.total.store(frames, Relaxed);

    // Written beside the final name first, so a cancelled export never leaves a broken video.
    let part = set.path.with_extension("lyrica-part.mp4");
    let outcome = write(project, song, set, job, &part, (w, h), clip, frames);
    match outcome {
        Ok(true) => std::fs::rename(&part, &set.path)
            .map_err(|_| "The video was made, but it couldn't replace the old file. Is that video open somewhere?".to_string()),
        Ok(false) => {
            let _ = std::fs::remove_file(&part);
            Err("Export cancelled.".into())
        }
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            Err(e)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn write(p: &Project, song: &Song, set: &Settings, job: &Job, part: &Path, (w, h): (u32, u32), clip: (f32, f32), frames: u32) -> Result<bool, String> {
    let mut out = Mp4::create(part, w, h, set.fps)?;
    // Several moments are drawn at once, one per processor core, then written in order.
    let workers = std::thread::available_parallelism().map_or(2, |n| n.get().saturating_sub(1)).clamp(1, 12);
    let mut renderers: Vec<Renderer> = (0..workers).map(|_| Renderer::new()).collect();
    let mut store = MediaStore::default();
    let mut audio_done = 0u64;
    let mut next = 0u32;
    while next < frames {
        if job.cancel.load(Relaxed) {
            return Ok(false);
        }
        // Media is read in order on this thread; clips are quickest that way.
        let media: Vec<_> = (next..frames.min(next + workers as u32))
            .map(|i| store.at(p, clip.0 + i as f32 / set.fps as f32, w, h))
            .collect();
        let batch: Vec<Vec<u8>> = std::thread::scope(|s| {
            let running: Vec<_> = renderers
                .iter_mut()
                .zip(&media)
                .enumerate()
                .map(|(i, (r, media))| {
                    s.spawn(move || {
                        let t = clip.0 + (next + i as u32) as f32 / set.fps as f32;
                        let pm = r.frame(p, clip, &song.levels(t), t, w, h, media.as_deref());
                        to_nv12(pm.data(), w as usize, h as usize)
                    })
                })
                .collect();
            running.into_iter().map(|h| h.join().expect("frame")).collect()
        });
        for frame in batch {
            out.video(&frame, next, set.fps)?;
            next += 1;
            job.done.store(next, Relaxed);
            // Sound keeps pace with the picture.
            let until = next as u64 * AUDIO_RATE as u64 / set.fps as u64;
            out.audio(&pcm(song, clip, audio_done, until), audio_done)?;
            audio_done = until;
        }
    }
    out.finish()?;
    Ok(true)
}

fn pcm(song: &Song, clip: (f32, f32), from: u64, to: u64) -> Vec<u8> {
    let total = (clip.1 - clip.0) as f64;
    // A clip cut out of the middle of a song starts and ends softly.
    let fade_in = if clip.0 > 0.05 { 0.15 } else { 0.0 };
    let fade_out = if clip.1 < song.duration() - 0.05 { 0.6 } else { 0.0 };
    let mut out = Vec::with_capacity((to - from) as usize * 4);
    for i in from..to {
        let t = i as f64 / AUDIO_RATE as f64;
        let mut gain = 1.0;
        if fade_in > 0.0 {
            gain *= (t / fade_in).min(1.0);
        }
        if fade_out > 0.0 {
            gain *= ((total - t) / fade_out).clamp(0.0, 1.0);
        }
        for s in song.at((clip.0 as f64 + t) * song.rate as f64) {
            let v = (s * gain as f32).clamp(-1.0, 1.0) * 32767.0;
            out.extend_from_slice(&(v as i16).to_le_bytes());
        }
    }
    out
}

/// Colours in the form video encoders take (BT.709, video range).
fn to_nv12(rgba: &[u8], w: usize, h: usize) -> Vec<u8> {
    let mut out = vec![0u8; w * h * 3 / 2];
    let (luma, chroma) = out.split_at_mut(w * h);
    for (y, px) in luma.iter_mut().zip(rgba.chunks_exact(4)) {
        let (r, g, b) = (px[0] as i32, px[1] as i32, px[2] as i32);
        *y = ((11966 * r + 40254 * g + 4064 * b + 32768) / 65536 + 16) as u8;
    }
    for cy in 0..h / 2 {
        for cx in 0..w / 2 {
            let (mut r, mut g, mut b) = (0i32, 0i32, 0i32);
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let i = ((cy * 2 + dy) * w + cx * 2 + dx) * 4;
                r += rgba[i] as i32;
                g += rgba[i + 1] as i32;
                b += rgba[i + 2] as i32;
            }
            let u = (-6596 * r - 22189 * g + 28785 * b) / 262144 + 128;
            let v = (28785 * r - 26146 * g - 2639 * b) / 262144 + 128;
            chroma[cy * w + cx * 2] = u.clamp(0, 255) as u8;
            chroma[cy * w + cx * 2 + 1] = v.clamp(0, 255) as u8;
        }
    }
    out
}

#[cfg(windows)]
use mf::Mp4;
#[cfg(windows)]
pub use mf::System;

#[cfg(windows)]
mod mf {
    use std::path::Path;

    use windows::core::{Result as WinResult, HSTRING};
    use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
    use windows::Win32::Media::MediaFoundation::*;
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

    use super::{video_bitrate, AUDIO_RATE};

    pub struct Mp4 {
        writer: IMFSinkWriter,
        video: u32,
        audio: u32,
        _system: System,
    }

    /// Keeps the Windows media system on while a video is being made.
    pub struct System {
        com: bool,
    }

    impl System {
        pub fn start() -> WinResult<Self> {
            unsafe {
                let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
                // A thread already set up another way works just as well.
                if hr.is_err() && hr != RPC_E_CHANGED_MODE {
                    hr.ok()?;
                }
                MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
                Ok(System { com: hr.is_ok() })
            }
        }
    }

    impl Drop for System {
        fn drop(&mut self) {
            unsafe {
                let _ = MFShutdown();
                if self.com {
                    CoUninitialize();
                }
            }
        }
    }

    fn pair(a: u32, b: u32) -> u64 {
        (a as u64) << 32 | b as u64
    }

    impl Mp4 {
        pub fn create(path: &Path, w: u32, h: u32, fps: u32) -> Result<Self, String> {
            let folder_ok = path.parent().is_some_and(|p| p.is_dir());
            if !folder_ok {
                return Err("The folder for the video doesn't exist any more. Pick another one.".into());
            }
            Self::open(path, w, h, fps).map_err(|e| {
                if e.code().0 as u32 == 0x80070005 {
                    "Windows won't let Lyrica save in that folder. Pick another one, such as Videos.".to_string()
                } else {
                    format!("Windows couldn't start its video encoder ({}).", e.message())
                }
            })
        }

        fn open(path: &Path, w: u32, h: u32, fps: u32) -> WinResult<Self> {
            let system = System::start()?;
            unsafe {
                let writer = MFCreateSinkWriterFromURL(&HSTRING::from(path.as_os_str()), None, None)?;

                let picture = |format: &windows::core::GUID| -> WinResult<IMFMediaType> {
                    let t = MFCreateMediaType()?;
                    t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                    t.SetGUID(&MF_MT_SUBTYPE, format)?;
                    t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
                    t.SetUINT64(&MF_MT_FRAME_SIZE, pair(w, h))?;
                    t.SetUINT64(&MF_MT_FRAME_RATE, pair(fps, 1))?;
                    t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
                    t.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
                    t.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
                    t.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
                    t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
                    Ok(t)
                };
                let vo = picture(&MFVideoFormat_H264)?;
                vo.SetUINT32(&MF_MT_AVG_BITRATE, video_bitrate(w, h, fps))?;
                vo.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
                let video = writer.AddStream(&vo)?;
                writer.SetInputMediaType(video, &picture(&MFVideoFormat_NV12)?, None)?;

                let sound = |format: &windows::core::GUID| -> WinResult<IMFMediaType> {
                    let t = MFCreateMediaType()?;
                    t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
                    t.SetGUID(&MF_MT_SUBTYPE, format)?;
                    t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
                    t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, AUDIO_RATE)?;
                    t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
                    Ok(t)
                };
                let ao = sound(&MFAudioFormat_AAC)?;
                ao.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 24000)?;
                let audio = writer.AddStream(&ao)?;
                let ai = sound(&MFAudioFormat_PCM)?;
                ai.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
                ai.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, AUDIO_RATE * 4)?;
                writer.SetInputMediaType(audio, &ai, None)?;

                writer.BeginWriting()?;
                Ok(Mp4 { writer, video, audio, _system: system })
            }
        }

        fn sample(&self, stream: u32, data: &[u8], start: i64, length: i64) -> Result<(), String> {
            let write = || -> WinResult<()> {
                unsafe {
                    let buffer = MFCreateMemoryBuffer(data.len() as u32)?;
                    let mut to = std::ptr::null_mut();
                    buffer.Lock(&mut to, None, None)?;
                    std::ptr::copy_nonoverlapping(data.as_ptr(), to, data.len());
                    buffer.Unlock()?;
                    buffer.SetCurrentLength(data.len() as u32)?;
                    let sample = MFCreateSample()?;
                    sample.AddBuffer(&buffer)?;
                    sample.SetSampleTime(start)?;
                    sample.SetSampleDuration(length)?;
                    self.writer.WriteSample(stream, &sample)
                }
            };
            write().map_err(problem)
        }

        pub fn video(&mut self, nv12: &[u8], index: u32, fps: u32) -> Result<(), String> {
            let at = |i: u32| i as i64 * 10_000_000 / fps as i64;
            self.sample(self.video, nv12, at(index), at(index + 1) - at(index))
        }

        pub fn audio(&mut self, pcm: &[u8], first: u64) -> Result<(), String> {
            if pcm.is_empty() {
                return Ok(());
            }
            let at = |i: u64| (i * 10_000_000 / AUDIO_RATE as u64) as i64;
            self.sample(self.audio, pcm, at(first), at(pcm.len() as u64 / 4))
        }

        pub fn finish(self) -> Result<(), String> {
            unsafe { self.writer.Finalize() }.map_err(problem)
        }
    }

    fn problem(e: windows::core::Error) -> String {
        match e.code().0 as u32 {
            0x80070070 => "The disk is full.".into(),
            _ => format!("The video couldn't be written ({}).", e.message()),
        }
    }

    /// Makes an MP3 with the encoder in Windows, to test opening one.
    #[cfg(test)]
    pub fn make_mp3(path: &Path, pcm: &[u8], rate: u32) -> WinResult<()> {
        let _system = System::start()?;
        unsafe {
            let all = MFTranscodeGetAudioOutputAvailableTypes(&MFAudioFormat_MP3, MFT_ENUM_FLAG_ALL.0 as u32, None)?;
            let out = (0..all.GetElementCount()?)
                .filter_map(|i| windows::core::Interface::cast::<IMFMediaType>(&all.GetElement(i).ok()?).ok())
                .find(|t| {
                    t.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND) == Ok(rate) && t.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS) == Ok(2)
                })
                .expect("an MP3 encoder");
            let writer = MFCreateSinkWriterFromURL(&HSTRING::from(path.as_os_str()), None, None)?;
            let stream = writer.AddStream(&out)?;
            let t = MFCreateMediaType()?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            t.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
            t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
            t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, rate)?;
            t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
            t.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
            t.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, rate * 4)?;
            writer.SetInputMediaType(stream, &t, None)?;
            writer.BeginWriting()?;
            let me = Mp4 { writer, video: 0, audio: stream, _system: System::start()? };
            me.sample(stream, pcm, 0, pcm.len() as i64 / 4 * 10_000_000 / rate as i64).expect("written");
            me.finish().expect("finished");
        }
        Ok(())
    }

    /// Reads a video back: its size, length in seconds, sound channels and the frame at `t` as RGB.
    #[cfg(test)]
    pub fn read_back(path: &Path, t: f32) -> WinResult<(u32, u32, f32, u32, Vec<u8>)> {
        use windows::Win32::System::Com::StructuredStorage::PropVariantToInt64;
        let _system = System::start()?;
        unsafe {
            let mut attributes = None;
            MFCreateAttributes(&mut attributes, 1)?;
            let attributes = attributes.unwrap();
            attributes.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
            let reader = MFCreateSourceReaderFromURL(&HSTRING::from(path.as_os_str()), &attributes)?;
            let (video, audio) = (MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32, MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32);
            let want = MFCreateMediaType()?;
            want.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            want.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
            reader.SetCurrentMediaType(video, None, &want)?;
            let size = reader.GetCurrentMediaType(video)?.GetUINT64(&MF_MT_FRAME_SIZE)?;
            let (w, h) = ((size >> 32) as u32, size as u32);
            let channels = reader.GetNativeMediaType(audio, 0)?.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)?;
            let length = reader.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)?;
            let length = PropVariantToInt64(&length)? as f32 / 1e7;
            loop {
                let (mut flags, mut time, mut sample) = (0u32, 0i64, None);
                reader.ReadSample(video, 0, None, Some(&mut flags), Some(&mut time), Some(&mut sample))?;
                let ended = flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0;
                assert!(!ended, "the video ends before {t}");
                let Some(sample) = sample else { continue };
                if (time as f32 / 1e7) < t - 0.001 {
                    continue;
                }
                let buffer = sample.ConvertToContiguousBuffer()?;
                let (mut from, mut len) = (std::ptr::null_mut(), 0u32);
                buffer.Lock(&mut from, None, Some(&mut len))?;
                let bytes = std::slice::from_raw_parts(from, len as usize);
                // Decoders hand rows back padded to a multiple of 16 pixels.
                let row = w.next_multiple_of(16) as usize * 4;
                assert_eq!(len as usize, row * h.next_multiple_of(16) as usize);
                let rows = bytes.chunks_exact(row).take(h as usize);
                let rgb = rows.flat_map(|r| r[..w as usize * 4].chunks_exact(4)).flat_map(|p| [p[2], p[1], p[0]]).collect();
                buffer.Unlock()?;
                return Ok((w, h, length, channels, rgb));
            }
        }
    }
}

#[cfg(not(windows))]
struct Mp4;

#[cfg(not(windows))]
impl Mp4 {
    fn create(_: &Path, _: u32, _: u32, _: u32) -> Result<Self, String> {
        Err("Saving videos works on Windows only in this version.".into())
    }
    fn video(&mut self, _: &[u8], _: u32, _: u32) -> Result<(), String> {
        Ok(())
    }
    fn audio(&mut self, _: &[u8], _: u64) -> Result<(), String> {
        Ok(())
    }
    fn finish(self) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::model::Ratio;

    /// Test results stay inside the build folder.
    fn test_file(name: &str) -> PathBuf {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("test-files");
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(name)
    }

    /// How far apart two songs are in seconds, and how alike they are there (1 is identical).
    fn compare(a: &Song, b: &Song, from: f32) -> (f32, f32) {
        let take = |s: &Song, t: f32| -> Vec<f32> {
            (0..12000).map(|i| s.at((t as f64 + i as f64 / 12000.0) * s.rate as f64)[0]).collect()
        };
        let dot = |p: &[f32], q: &[f32]| p.iter().zip(q).map(|(u, v)| u * v).sum::<f32>();
        let x = take(a, from);
        let best = |middle: f32, step: f32, reach: i32| {
            (-reach..=reach)
                .map(|i| {
                    let lag = middle + i as f32 * step;
                    let y = take(b, from + lag);
                    (lag, dot(&x, &y) / (dot(&x, &x) * dot(&y, &y)).sqrt().max(1e-9))
                })
                .max_by(|p, q| p.1.total_cmp(&q.1))
                .unwrap()
        };
        // Half a millisecond at a time, then single samples around the best match.
        let rough = best(0.0, 0.0005, 240);
        best(rough.0, 1.0 / 44100.0, 44)
    }

    #[test]
    fn exported_sound_matches_the_song_and_opens_again() {
        let song = Song::sample();
        let p = Project { clip: Some((0.0, 6.0)), ..Project::sample() };
        let path = test_file("sound.mp4");
        run(&p, &song, &Settings { short_side: 180, fps: 24, path: path.clone() }, &Job::default()).unwrap();
        let back = Song::open(path.to_str().unwrap()).unwrap();
        let (late, alike) = compare(&song, &back, 3.0);
        println!("mp4 sound: {late:.4} s apart, {alike:.3} alike");
        assert!(alike > 0.95 && late.abs() < 0.06, "{late} {alike}");
    }

    #[test]
    fn songs_open_from_mp3_and_wav() {
        let song = Song::sample();
        let sound: Vec<u8> = song.samples.iter().flat_map(|s| ((s * 32767.0) as i16).to_le_bytes()).collect();
        let mp3 = test_file("song.mp3");
        mf::make_mp3(&mp3, &sound, 44100).unwrap();
        let mut w = b"RIFF".to_vec();
        w.extend((36 + sound.len() as u32).to_le_bytes());
        w.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
        w.extend(44100u32.to_le_bytes());
        w.extend((44100u32 * 4).to_le_bytes());
        w.extend(b"\x04\0\x10\0data");
        w.extend((sound.len() as u32).to_le_bytes());
        w.extend(&sound);
        let wav = test_file("song.wav");
        std::fs::write(&wav, w).unwrap();
        // The same MP3 with a title, artist and album in front (ID3).
        let mut frames = vec![];
        for (key, text) in [("TIT2", "Däy"), ("TPE1", "Someone"), ("TALB", "Album")] {
            let t: Vec<u8> = [0xffu8, 0xfe].into_iter().chain(text.encode_utf16().flat_map(u16::to_le_bytes)).collect();
            frames.extend(key.bytes().chain((t.len() as u32 + 1).to_be_bytes()).chain([0, 0, 1]).chain(t));
        }
        let size = frames.len() as u32;
        let mut tagged = b"ID3\x03\0\0".to_vec();
        tagged.extend([0, 0, (size >> 7) as u8 & 127, size as u8 & 127]);
        tagged.extend(frames);
        tagged.extend(std::fs::read(&mp3).unwrap());
        let named = test_file("tagged.mp3");
        std::fs::write(&named, tagged).unwrap();
        let t = Song::open(named.to_str().unwrap()).unwrap().tags;
        assert_eq!((t.title.as_str(), t.artist.as_str(), t.album.as_str()), ("Däy", "Someone", "Album"));
        for f in [mp3, wav] {
            let back = Song::open(f.to_str().unwrap()).unwrap();
            let (late, alike) = compare(&song, &back, 10.0);
            println!("{f:?}: {late:.4} s apart, {alike:.3} alike, {:.2} s long", back.duration());
            assert!(alike > 0.95 && late.abs() < 0.06 && (back.duration() - song.duration()).abs() < 0.15);
        }
        assert!(Song::open("Cargo.toml").is_err() && Song::open("nothing.mp3").is_err());
    }

    /// Exports for real, opens the file again and compares a frame with the preview's.
    fn check(ratio: Ratio, short_side: u32, fps: u32, clip: Option<(f32, f32)>) {
        let song = Song::sample();
        let p = Project { ratio, clip, ..Project::sample() };
        let path = test_file(&format!("{ratio:?}-{short_side}-{fps}.mp4"));
        let set = Settings { short_side, fps, path: path.clone() };
        let job = Job::default();
        run(&p, &song, &set, &job).unwrap();
        let range = p.range(song.duration());
        let at = 1.5;
        let (w, h, length, channels, rgb) = mf::read_back(&path, at).unwrap();
        assert_eq!((w, h), ratio.size(short_side));
        assert!((length - (range.1 - range.0)).abs() < 0.15, "length {length}");
        assert_eq!(channels, 2);
        let t = range.0 + at;
        let want = Renderer::new().frame(&p, range, &song.levels(t), t, w, h, None);
        let off: u64 = want
            .data()
            .chunks_exact(4)
            .zip(rgb.chunks_exact(3))
            .map(|(a, b)| (0..3).map(|c| a[c].abs_diff(b[c]) as u64).sum::<u64>())
            .sum();
        let mean = off as f64 / (w * h * 3) as f64;
        assert!(mean < 4.0, "the video looks different from the preview: {mean}");
    }

    #[test]
    fn tall_clip_from_the_middle_of_the_song() {
        check(Ratio::Tall, 720, 30, Some((9.0, 12.0)));
    }

    #[test]
    fn wide_60() {
        check(Ratio::Wide, 480, 60, Some((0.0, 3.0)));
    }

    #[test]
    fn portrait_and_square_full_hd() {
        check(Ratio::Portrait, 1080, 24, Some((5.0, 7.5)));
        check(Ratio::Square, 1080, 30, Some((5.0, 7.5)));
    }

    #[test]
    fn four_k_at_every_shape() {
        for ratio in Ratio::ALL {
            check(*ratio, 2160, 60, Some((3.0, 4.7)));
        }
    }

    #[test]
    fn cancelling_leaves_no_file() {
        let path = test_file("cancelled.mp4");
        let set = Settings { short_side: 360, fps: 30, path: path.clone() };
        let job = Job::default();
        job.cancel.store(true, Relaxed);
        assert!(run(&Project::sample(), &Song::sample(), &set, &job).is_err());
        assert!(!path.exists() && !path.with_extension("lyrica-part.mp4").exists());
    }
}
