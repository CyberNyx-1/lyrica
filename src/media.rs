//! Pictures, GIFs and video clips: reading them and cutting each moment to the video's size.

use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

use eframe::egui::{Context, TextureHandle, TextureOptions};
use tiny_skia::{IntSize, Pixmap};

use crate::model::{kind_of, MediaKind, Project};
use crate::safety::{place, steady, Place};

/// Raw pixels, four bytes each, rows `stride` bytes apart.
pub(crate) struct Source<'a> {
    data: &'a [u8],
    w: usize,
    h: usize,
    stride: usize,
    /// Video frames keep blue first and carry no transparency.
    video: bool,
    /// Quarter turns clockwise that a phone video needs to stand upright.
    turns: u32,
}

/// Cut a source to `w` by `h`: filling the frame, or (`whole`) fitting inside it.
fn cut(s: &Source, w: u32, h: u32, whole: bool) -> Option<Pixmap> {
    let (sw, sh) = if s.turns % 2 == 1 { (s.h as f32, s.w as f32) } else { (s.w as f32, s.h as f32) };
    let (wf, hf) = (w as f32, h as f32);
    let scale = if whole { (sw / wf).max(sh / hf) } else { (sw / wf).min(sh / hf) };
    let pixel = |x: usize, y: usize| -> [f32; 4] {
        let i = y * s.stride + x * 4;
        let p = &s.data[i..i + 4];
        if s.video {
            [p[2] as f32, p[1] as f32, p[0] as f32, 255.0]
        } else {
            let a = p[3] as f32 / 255.0;
            [p[0] as f32 * a, p[1] as f32 * a, p[2] as f32 * a, p[3] as f32]
        }
    };
    let mut out = vec![0u8; (w * h * 4) as usize];
    for (y, row) in out.chunks_exact_mut(w as usize * 4).enumerate() {
        let v = (y as f32 + 0.5 - hf / 2.0) * scale + sh / 2.0;
        if v < 0.0 || v >= sh {
            continue;
        }
        for (x, px) in row.chunks_exact_mut(4).enumerate() {
            let u = (x as f32 + 0.5 - wf / 2.0) * scale + sw / 2.0;
            if u < 0.0 || u >= sw {
                continue;
            }
            let (sx, sy) = match s.turns % 4 {
                0 => (u, v),
                1 => (v, sw - u),
                2 => (sw - u, sh - v),
                _ => (sh - v, u),
            };
            let (sx, sy) = ((sx - 0.5).clamp(0.0, (s.w - 1) as f32), (sy - 0.5).clamp(0.0, (s.h - 1) as f32));
            let (x0, y0) = (sx as usize, sy as usize);
            let (x1, y1) = ((x0 + 1).min(s.w - 1), (y0 + 1).min(s.h - 1));
            let (fx, fy) = (sx - x0 as f32, sy - y0 as f32);
            let (a, b, c, d) = (pixel(x0, y0), pixel(x1, y0), pixel(x0, y1), pixel(x1, y1));
            for k in 0..4 {
                let top = a[k] + (b[k] - a[k]) * fx;
                let low = c[k] + (d[k] - c[k]) * fx;
                px[k] = (top + (low - top) * fy + 0.5) as u8;
            }
            // Rounding must never leave a colour brighter than its own alpha.
            for k in 0..3 {
                px[k] = px[k].min(px[3]);
            }
        }
    }
    Pixmap::from_vec(out, IntSize::from_wh(w, h)?)
}

fn load_still(path: &str) -> Option<image::DynamicImage> {
    use image::ImageDecoder;
    let mut decoder = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?.into_decoder().ok()?;
    // A tiny file can claim to be a gigantic picture.
    if decoder.total_bytes() > MOST_PIXEL_BYTES {
        return None;
    }
    // Phones store which way up a photo is instead of turning it.
    let up = decoder.orientation().ok();
    let mut img = image::DynamicImage::from_decoder(decoder).ok()?;
    if let Some(up) = up {
        img.apply_orientation(up);
    }
    Some(img)
}

/// The most memory one opened picture or GIF may take: about a 200 megapixel photo.
const MOST_PIXEL_BYTES: u64 = 800_000_000;

struct Gif {
    /// When each picture ends, in seconds, and its pixels.
    frames: Vec<(f32, image::RgbaImage)>,
}

impl Gif {
    fn open(path: &str) -> Option<Self> {
        use image::{AnimationDecoder, ImageDecoder};
        let file = std::io::BufReader::new(std::fs::File::open(path).ok()?);
        let decoder = image::codecs::gif::GifDecoder::new(file).ok()?;
        let (w, h) = decoder.dimensions();
        // As many moments as fit in a sensible amount of memory.
        let most = (MOST_PIXEL_BYTES / (w as u64 * h as u64 * 4).max(1)).min(1200) as usize;
        let mut end = 0.0;
        let mut frames = vec![];
        for f in decoder.into_frames().map_while(Result::ok).take(most) {
            let (num, den) = f.delay().numer_denom_ms();
            let secs = num as f32 / den.max(1) as f32 / 1000.0;
            // Like browsers, treat "as fast as possible" as a tenth of a second.
            end += if secs < 0.015 { 0.1 } else { secs };
            frames.push((end, f.into_buffer()));
        }
        (!frames.is_empty()).then_some(Gif { frames })
    }

    fn length(&self) -> f32 {
        self.frames.last().map_or(0.1, |f| f.0)
    }

    fn at(&self, t: f32) -> &image::RgbaImage {
        let t = t.max(0.0) % self.length();
        &self.frames.iter().find(|f| t < f.0).unwrap_or(&self.frames[0]).1
    }
}

type StillKey = (String, u32, u32, bool);

/// Opens media files once and hands out moments of them. Belongs to one thread.
#[derive(Default)]
pub struct MediaStore {
    stills: Vec<(StillKey, Option<Arc<Pixmap>>)>,
    gifs: HashMap<String, Option<Gif>>,
    videos: HashMap<String, Option<video::VideoFile>>,
}

impl MediaStore {
    /// The picture for moment `t` of the project, if there is one.
    pub fn at(&mut self, p: &Project, t: f32, w: u32, h: u32) -> Option<Arc<Pixmap>> {
        let m = &p.media[p.media_at(t)?];
        self.moment(&m.path, t - m.start, w, h, p.style.picture_fit)
    }

    /// `t` counts from the start of the file; clips shorter than their place repeat.
    pub fn moment(&mut self, path: &str, t: f32, w: u32, h: u32, whole: bool) -> Option<Arc<Pixmap>> {
        // Web addresses and devices are never opened, whoever asks.
        if place(path) == Place::Nowhere {
            return None;
        }
        steady(|| self.open_moment(path, t, w, h, whole))
    }

    fn open_moment(&mut self, path: &str, t: f32, w: u32, h: u32, whole: bool) -> Option<Arc<Pixmap>> {
        match kind_of(path) {
            MediaKind::Picture => {
                let key = (path.to_string(), w, h, whole);
                if let Some(s) = self.stills.iter().find(|s| s.0 == key) {
                    return s.1.clone();
                }
                let pm = load_still(path).and_then(|img| {
                    // Shrink with a good filter first, then cut exactly.
                    let k = if whole { (w as f32 / img.width() as f32).min(h as f32 / img.height() as f32) } else { (w as f32 / img.width() as f32).max(h as f32 / img.height() as f32) };
                    let img = if k < 1.0 {
                        let size = |v: u32| ((v as f32 * k).round() as u32).max(1);
                        img.resize_exact(size(img.width()), size(img.height()), image::imageops::FilterType::Triangle)
                    } else {
                        img
                    };
                    let img = img.into_rgba8();
                    let (sw, sh) = (img.width() as usize, img.height() as usize);
                    cut(&Source { data: &img, w: sw, h: sh, stride: sw * 4, video: false, turns: 0 }, w, h, whole).map(Arc::new)
                });
                if self.stills.len() >= 6 {
                    self.stills.remove(0);
                }
                self.stills.push((key, pm.clone()));
                pm
            }
            MediaKind::Gif => {
                let gif = self.gifs.entry(path.into()).or_insert_with(|| Gif::open(path)).as_ref()?;
                let img = gif.at(t);
                let (sw, sh) = (img.width() as usize, img.height() as usize);
                cut(&Source { data: img, w: sw, h: sh, stride: sw * 4, video: false, turns: 0 }, w, h, whole).map(Arc::new)
            }
            MediaKind::Video => {
                let v = self.videos.entry(path.into()).or_insert_with(|| video::VideoFile::open(path).ok()).as_mut()?;
                let t = t.max(0.0) % v.length.max(0.1);
                v.frame(t, |s| cut(s, w, h, whole)).flatten().map(Arc::new)
            }
        }
    }

    /// How long the file itself plays; zero for a still picture.
    pub fn length(&mut self, path: &str) -> f32 {
        if place(path) == Place::Nowhere {
            return 0.0;
        }
        steady(|| Some(self.open_length(path))).unwrap_or(0.0)
    }

    fn open_length(&mut self, path: &str) -> f32 {
        match kind_of(path) {
            MediaKind::Picture => 0.0,
            MediaKind::Gif => self.gifs.entry(path.into()).or_insert_with(|| Gif::open(path)).as_ref().map_or(0.0, Gif::length),
            MediaKind::Video => {
                self.videos.entry(path.into()).or_insert_with(|| video::VideoFile::open(path).ok()).as_ref().map_or(0.0, |v| v.length)
            }
        }
    }
}

type Want = (String, u32, u32, u32, bool);

/// Fetches preview pictures on another thread, so the window never waits for a video.
pub struct Preview {
    ask: Sender<(Want, f32, Context)>,
    answer: Receiver<(Want, Option<Arc<Pixmap>>)>,
    asked: Option<Want>,
    have: Option<(Want, Option<Arc<Pixmap>>)>,
}

impl Preview {
    pub fn new() -> Self {
        let (ask, asks) = channel::<(Want, f32, Context)>();
        let (tell, answer) = channel();
        std::thread::spawn(move || {
            let mut store = MediaStore::default();
            while let Ok(mut next) = asks.recv() {
                // Only the newest request matters.
                while let Ok(newer) = asks.try_recv() {
                    next = newer;
                }
                let (want, t, ctx) = next;
                let pm = store.moment(&want.0, t, want.2, want.3, want.4);
                if tell.send((want, pm)).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
        });
        Preview { ask, answer, asked: None, have: None }
    }

    pub fn get(&mut self, ctx: &Context, p: &Project, t: f32, w: u32, h: u32) -> Option<Arc<Pixmap>> {
        while let Ok(a) = self.answer.try_recv() {
            self.have = Some(a);
        }
        let m = &p.media[p.media_at(t)?];
        let local = t - m.start;
        let step = if m.kind() == MediaKind::Picture { 0 } else { (local * 60.0) as u32 };
        let want: Want = (m.path.clone(), step, w, h, p.style.picture_fit);
        if self.asked.as_ref() != Some(&want) {
            let _ = self.ask.send((want.clone(), local, ctx.clone()));
            self.asked = Some(want.clone());
        }
        // Until the exact moment arrives, the previous one from the same file will do.
        self.have.as_ref().filter(|(k, _)| k.0 == want.0 && (k.2, k.3) == (w, h)).and_then(|(_, pm)| pm.clone())
    }
}

/// Small pictures of media files for the track and the lists, made on another thread.
pub struct Thumbs {
    ask: Sender<(String, Context)>,
    answer: Receiver<(String, Option<Pixmap>, f32)>,
    known: HashMap<String, Option<(Option<TextureHandle>, f32)>>,
}

impl Thumbs {
    pub fn new() -> Self {
        let (ask, asks) = channel::<(String, Context)>();
        let (tell, answer) = channel();
        std::thread::spawn(move || {
            while let Ok((path, ctx)) = asks.recv() {
                // A fresh store each time, so no file stays open.
                let mut store = MediaStore::default();
                let length = store.length(&path);
                let pm = store.moment(&path, length * 0.25, 192, 108, false).map(|p| (*p).clone());
                if tell.send((path, pm, length)).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
        });
        Thumbs { ask, answer, known: HashMap::new() }
    }

    /// The small picture and the file's length, once they're ready.
    pub fn get(&mut self, ctx: &Context, path: &str) -> Option<(Option<TextureHandle>, f32)> {
        while let Ok((p, pm, length)) = self.answer.try_recv() {
            let tex = pm.map(|pm| ctx.load_texture(&p, crate::theme::to_image(&pm), TextureOptions::LINEAR));
            self.known.insert(p, Some((tex, length)));
        }
        if !self.known.contains_key(path) {
            self.known.insert(path.into(), None);
            let _ = self.ask.send((path.into(), ctx.clone()));
        }
        self.known[path].clone()
    }

    pub fn forget(&mut self, path: &str) {
        self.known.remove(path);
    }
}

#[cfg(windows)]
pub(crate) mod video {
    use windows::core::{Interface, Result as WinResult, GUID, HSTRING};
    use windows::Win32::Media::MediaFoundation::*;
    use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;

    use super::Source;
    use crate::export::System;
    use crate::safety::steady;

    const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
    const ALL: u32 = MF_SOURCE_READER_ALL_STREAMS.0 as u32;

    /// One picture of a video: when it starts, and its own size, which may change along the way.
    struct Moment {
        at: f32,
        sample: IMFSample,
        shape: Shape,
    }

    /// The part of a stored picture that's meant to be seen, and the width of the whole.
    #[derive(Clone, Copy)]
    struct Shape {
        x: usize,
        y: usize,
        w: usize,
        h: usize,
        whole_w: usize,
    }

    /// The shape of the pictures now coming, when it's a sensible one. `first` is the shape
    /// the video started with.
    unsafe fn shape_now(reader: &IMFSourceReader, first: Option<Shape>) -> WinResult<Shape> {
        let kind = reader.GetCurrentMediaType(VIDEO)?;
        let size = kind.GetUINT64(&MF_MT_FRAME_SIZE)?;
        let (w, h) = ((size >> 32) as usize, size as u32 as usize);
        if !(1..=16384).contains(&w) || !(1..=16384).contains(&h) {
            return Err(windows::Win32::Foundation::E_FAIL.into());
        }
        // Decoders round sizes up to a multiple of 16; the added edge is green and not for showing.
        for part in [&MF_MT_MINIMUM_DISPLAY_APERTURE, &MF_MT_GEOMETRIC_APERTURE] {
            let mut b = [0u8; 16];
            let mut len = 0;
            if kind.GetBlob(part, &mut b, Some(&mut len)).is_err() || len != 16 {
                continue;
            }
            // Two offsets (a fraction, then whole pixels), then the width and height.
            let short = |i: usize| i16::from_le_bytes([b[i], b[i + 1]]) as i64;
            let long = |i: usize| i32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) as i64;
            let (x, y, pw, ph) = (short(2), short(6), long(8), long(12));
            if x >= 0 && y >= 0 && pw > 0 && ph > 0 && x + pw <= w as i64 && y + ph <= h as i64 {
                return Ok(Shape { x: x as usize, y: y as usize, w: pw as usize, h: ph as usize, whole_w: w });
            }
        }
        // Without word from the video, the same size plus rounding means the same picture.
        let rounded = |v: usize| [v, v.next_multiple_of(2), v.next_multiple_of(16), v.next_multiple_of(32)];
        match first {
            Some(f) if rounded(f.w).contains(&w) && rounded(f.h).contains(&h) => Ok(Shape { x: 0, y: 0, whole_w: w, ..f }),
            _ => Ok(Shape { x: 0, y: 0, w, h, whole_w: w }),
        }
    }

    /// A video being read with the decoders built into Windows.
    pub struct VideoFile {
        // Fields are dropped in order: the reader must go before the system.
        shown: Option<Moment>,
        next: Option<Moment>,
        reader: IMFSourceReader,
        _system: System,
        first: Shape,
        shape: Shape,
        turns: u32,
        ended: bool,
        pub length: f32,
    }

    impl VideoFile {
        pub fn open(path: &str) -> WinResult<Self> {
            let system = System::start()?;
            unsafe {
                let mut attributes = None;
                MFCreateAttributes(&mut attributes, 1)?;
                let attributes = attributes.unwrap();
                attributes.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
                let reader = MFCreateSourceReaderFromURL(&HSTRING::from(path), &attributes)?;
                reader.SetStreamSelection(ALL, false)?;
                reader.SetStreamSelection(VIDEO, true)?;
                let turns = reader.GetNativeMediaType(VIDEO, 0)?.GetUINT32(&MF_MT_VIDEO_ROTATION).unwrap_or(0) / 90;
                let want = MFCreateMediaType()?;
                want.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                want.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
                reader.SetCurrentMediaType(VIDEO, None, &want)?;
                let shape = shape_now(&reader, None)?;
                let length = reader.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)?;
                let length = u64::try_from(&length).map_or(0.0, |v| v as f32 / 1e7);
                Ok(VideoFile {
                    shown: None,
                    next: None,
                    reader,
                    _system: system,
                    first: shape,
                    shape,
                    turns,
                    ended: false,
                    length,
                })
            }
        }

        fn read(&mut self) {
            while self.next.is_none() && !self.ended {
                let (mut flags, mut time, mut sample) = (0u32, 0i64, None);
                let ok = unsafe { self.reader.ReadSample(VIDEO, 0, None, Some(&mut flags), Some(&mut time), Some(&mut sample)) };
                self.ended = ok.is_err() || flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0;
                if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
                    match unsafe { shape_now(&self.reader, Some(self.first)) } {
                        Ok(s) => self.shape = s,
                        Err(_) => {
                            self.ended = true;
                            return;
                        }
                    }
                }
                self.next = sample.map(|sample| Moment { at: time as f32 / 1e7, sample, shape: self.shape });
            }
        }

        fn seek(&mut self, t: f32) {
            (self.shown, self.next, self.ended) = (None, None, false);
            let to = PROPVARIANT::from((t as f64 * 1e7) as i64);
            let _ = unsafe { self.reader.SetCurrentPosition(&GUID::zeroed(), &to) };
        }

        /// Hands the picture shown at `t` to `take`.
        pub fn frame<R>(&mut self, t: f32, take: impl FnOnce(&Source) -> R) -> Option<R> {
            let near = self.shown.as_ref().is_some_and(|m| t >= m.at - 0.001 && t < m.at + 1.5);
            if !near {
                self.seek(t);
            }
            loop {
                self.read();
                match &self.next {
                    // The first picture is used even when it starts a little late.
                    Some(m) if m.at <= t + 0.002 || self.shown.is_none() => self.shown = self.next.take(),
                    _ => break,
                }
            }
            let m = self.shown.as_ref()?;
            unsafe { self.pixels(m, take).ok() }
        }

        /// Every read is checked against the length Windows gives for the memory itself,
        /// never against what the video claims about its size.
        unsafe fn pixels<R>(&self, m: &Moment, take: impl FnOnce(&Source) -> R) -> WinResult<R> {
            let Shape { x, y, w, h, whole_w } = m.shape;
            // From the first row of the whole picture to the last pixel that's shown.
            let skip = |stride: usize| y * stride + x * 4;
            let needs = |stride: usize| skip(stride) + stride * (h - 1) + w * 4;
            let source = |data: &[u8], stride: usize| {
                let shown = Source { data: &data[skip(stride)..], w, h, stride, video: true, turns: self.turns };
                steady(|| Some(take(&shown)))
            };
            let buffer = m.sample.ConvertToContiguousBuffer()?;
            if let Ok(flat) = buffer.cast::<IMF2DBuffer2>() {
                let (mut row, mut pitch, mut start, mut len) = (std::ptr::null_mut(), 0i32, std::ptr::null_mut(), 0u32);
                flat.Lock2DSize(MF2DBuffer_LockFlags_Read, &mut row, &mut pitch, &mut start, &mut len)?;
                let before = (row as usize).checked_sub(start as usize);
                // Rows are only ever stored top to bottom here; anything else goes the slow way.
                let fits = pitch > 0
                    && pitch as usize >= (x + w) * 4
                    && !start.is_null()
                    && before.is_some_and(|b| b + needs(pitch as usize) <= len as usize);
                if fits {
                    let data = std::slice::from_raw_parts(row, needs(pitch as usize));
                    let r = source(data, pitch as usize);
                    flat.Unlock2D()?;
                    return r.ok_or_else(|| windows::Win32::Foundation::E_FAIL.into());
                }
                flat.Unlock2D()?;
            }
            let (mut first, mut len) = (std::ptr::null_mut(), 0u32);
            buffer.Lock(&mut first, None, Some(&mut len))?;
            // Decoders pad rows to a multiple of 16 pixels.
            let padded = whole_w.next_multiple_of(16) * 4;
            let stride = if len as usize >= padded * (y + h) { padded } else { whole_w * 4 };
            let r = if !first.is_null() && len as usize >= needs(stride) {
                source(std::slice::from_raw_parts(first, len as usize), stride)
            } else {
                None
            };
            buffer.Unlock()?;
            r.ok_or_else(|| windows::Win32::Foundation::E_FAIL.into())
        }
    }
}

#[cfg(not(windows))]
pub(crate) mod video {
    use super::Source;

    pub struct VideoFile {
        pub length: f32,
    }

    impl VideoFile {
        pub fn open(_: &str) -> Result<Self, ()> {
            Err(())
        }
        pub fn frame<R>(&mut self, _: f32, _: impl FnOnce(&Source) -> R) -> Option<R> {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sizes that aren't a multiple of 16 are stored with an extra green edge.
    #[test]
    #[cfg(windows)]
    fn video_clips_are_clean_to_the_very_edge() {
        use crate::{audio::Song, export, model::*};
        let paint = file("violet.png");
        image::RgbaImage::from_pixel(32, 18, image::Rgba([200, 60, 200, 255])).save(&paint).unwrap();
        for (ratio, short) in [(Ratio::Wide, 1080), (Ratio::Wide, 480), (Ratio::Wide, 270), (Ratio::Portrait, 270), (Ratio::Tall, 270)] {
            let p = Project {
                show_title: false,
                ratio,
                clip: Some((0.0, 1.0)),
                media: vec![Media { start: 0.0, end: 5.0, path: paint.to_str().unwrap().into() }],
                ..Default::default()
            };
            let out = file(&format!("edge-{ratio:?}-{short}.mp4"));
            let set = export::Settings { short_side: short, fps: 30, path: out.clone() };
            export::run(&p, &Song::sample(), &set, &export::Job::default()).unwrap();
            let (w, h) = ratio.size(short);
            let mut s = MediaStore::default();
            for t in [0.0, 0.5, 0.9, 0.2] {
                let pm = s.moment(out.to_str().unwrap(), t, w, h, false).unwrap();
                for (x, y) in [(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1), (w - 1, h / 2), (w / 2, h - 1)] {
                    let c = pm.pixel(x, y).unwrap();
                    let off = c.red().abs_diff(200).max(c.green().abs_diff(60)).max(c.blue().abs_diff(200));
                    assert!(off < 14, "{w}x{h} at {t}: ({x}, {y}) is {c:?}");
                }
            }
        }
    }

    fn file(name: &str) -> std::path::PathBuf {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("test-files");
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(name)
    }

    /// Left half red, right half blue.
    fn halves(w: u32, h: u32) -> image::RgbaImage {
        image::RgbaImage::from_fn(w, h, |x, _| if x < w / 2 { image::Rgba([255, 0, 0, 255]) } else { image::Rgba([0, 0, 255, 255]) })
    }

    #[test]
    fn pictures_fill_or_fit() {
        let path = file("halves.png");
        halves(400, 200).save(&path).unwrap();
        let mut s = MediaStore::default();
        let p = path.to_str().unwrap();
        let fill = s.moment(p, 0.0, 100, 100, false).unwrap();
        assert!(fill.pixels().iter().all(|c| c.alpha() == 255));
        assert!(fill.pixel(10, 5).unwrap().red() > 250 && fill.pixel(90, 95).unwrap().blue() > 250);
        let fit = s.moment(p, 0.0, 100, 100, true).unwrap();
        assert_eq!(fit.pixel(50, 10).unwrap().alpha(), 0);
        assert!(fit.pixel(5, 50).unwrap().red() > 250);
        assert!(s.moment("missing.png", 0.0, 10, 10, false).is_none());
    }

    #[test]
    fn turned_videos_stand_upright() {
        // Stored lying down with red on the left: a clockwise turn puts red on top.
        let img = halves(40, 20);
        let s = Source { data: &img, w: 40, h: 20, stride: 160, video: false, turns: 1 };
        let up = cut(&s, 20, 40, false).unwrap();
        assert!(up.pixel(10, 5).unwrap().red() > 250 && up.pixel(10, 35).unwrap().blue() > 250);
    }

    #[test]
    fn gifs_play_and_repeat() {
        let path = file("blink.gif");
        let mut e = image::codecs::gif::GifEncoder::new(std::fs::File::create(&path).unwrap());
        for c in [[255u8, 0, 0, 255], [0, 0, 255, 255]] {
            let img = image::RgbaImage::from_pixel(16, 16, image::Rgba(c));
            e.encode_frame(image::Frame::from_parts(img, 0, 0, image::Delay::from_numer_denom_ms(500, 1))).unwrap();
        }
        drop(e);
        let mut s = MediaStore::default();
        let p = path.to_str().unwrap();
        assert!((s.length(p) - 1.0).abs() < 0.02);
        let mut red = |t: f32| s.moment(p, t, 8, 8, false).unwrap().pixel(4, 4).unwrap().red() > 200;
        assert!(red(0.2) && !red(0.7) && red(1.2) && !red(5.7));
    }

    #[test]
    #[cfg(windows)]
    fn video_clips_show_the_right_moment_in_any_order() {
        use crate::{audio::Song, export, model::*, render::Renderer};
        // Make a clip whose colour changes every second, then read it back out of order.
        let colours = [[250u8, 20, 20], [20, 230, 20], [30, 30, 250]];
        let mut p = Project { show_title: false, ratio: Ratio::Wide, clip: Some((0.0, 3.0)), ..Default::default() };
        for (i, c) in colours.iter().enumerate() {
            let path = file(&format!("colour-{i}.png"));
            image::RgbaImage::from_pixel(32, 18, image::Rgba([c[0], c[1], c[2], 255])).save(&path).unwrap();
            p.media.push(Media { start: i as f32, end: i as f32 + 1.0, path: path.to_str().unwrap().into() });
        }
        let out = file("colours.mp4");
        let set = export::Settings { short_side: 270, fps: 30, path: out.clone() };
        export::run(&p, &Song::sample(), &set, &export::Job::default()).unwrap();
        let mut s = MediaStore::default();
        let path = out.to_str().unwrap();
        assert!((s.length(path) - 3.0).abs() < 0.1);
        for t in [0.5, 0.6, 2.5, 1.5, 0.1, 2.9, 4.5] {
            let c = s.moment(path, t, 64, 36, false).unwrap().pixel(30, 20).unwrap();
            let want = colours[(t % 3.0) as usize];
            let off = [c.red(), c.green(), c.blue()].iter().zip(want).map(|(a, b)| a.abs_diff(b)).max().unwrap();
            assert!(off < 14, "at {t}: {c:?} should be {want:?}");
        }
        // And the clip can sit behind lyrics in another project.
        let mut q = Project::sample();
        q.media = vec![Media { start: 0.0, end: 27.5, path: path.into() }];
        let m = s.at(&q, 4.5, 320, 180).unwrap();
        let f = Renderer::new().frame(&q, (0.0, 27.5), &Default::default(), 4.5, 320, 180, Some(&m));
        assert!(f.pixel(4, 4).unwrap().green() > 200);
    }
}
