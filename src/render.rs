//! Draws one moment of the video. The preview and the export both use this, so they match.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use harfrust::{Buffer, ShapeOptions, ShaperFont};
use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::{FontRef, MetadataProvider};
use tiny_skia::*;

use crate::audio::{Levels, BANDS};
use crate::model::*;

pub const BUILT_IN_FONTS: &[(&str, &[u8])] = &[
    ("Patrick Hand", include_bytes!("../assets/fonts/PatrickHand-Regular.ttf")),
    ("Delius", include_bytes!("../assets/fonts/Delius-Regular.ttf")),
    ("Poppins", include_bytes!("../assets/fonts/Poppins-Medium.ttf")),
    ("Poppins Bold", include_bytes!("../assets/fonts/Poppins-Bold.ttf")),
    ("Great Vibes", include_bytes!("../assets/fonts/GreatVibes-Regular.ttf")),
    ("Pacifico", include_bytes!("../assets/fonts/Pacifico-Regular.ttf")),
    ("Lobster", include_bytes!("../assets/fonts/Lobster-Regular.ttf")),
    ("Shadows Into Light", include_bytes!("../assets/fonts/ShadowsIntoLight.ttf")),
    ("Abril Fatface", include_bytes!("../assets/fonts/AbrilFatface-Regular.ttf")),
    ("Anton", include_bytes!("../assets/fonts/Anton-Regular.ttf")),
    ("Bebas Neue", include_bytes!("../assets/fonts/BebasNeue-Regular.ttf")),
    ("Righteous", include_bytes!("../assets/fonts/Righteous-Regular.ttf")),
    ("Special Elite", include_bytes!("../assets/fonts/SpecialElite-Regular.ttf")),
    ("Monoton", include_bytes!("../assets/fonts/Monoton-Regular.ttf")),
];

/// Fonts already on the computer, for letters the chosen font doesn't have.
fn spare_fonts() -> &'static [Face] {
    static SPARE: OnceLock<Vec<Face>> = OnceLock::new();
    SPARE.get_or_init(|| {
        let dir = crate::safety::windows_folder().join("Fonts");
        ["segoeui.ttf", "msyh.ttc", "YuGothM.ttc", "malgun.ttf", "Nirmala.ttc", "Nirmala.ttf", "LeelawUI.ttf", "ebrima.ttf", "seguisym.ttf"]
            .iter()
            .filter_map(|f| Face::new(std::fs::read(dir.join(f)).ok()?))
            .collect()
    })
}

/// A font that has been opened and found usable.
struct Face {
    data: Arc<Vec<u8>>,
    shaping: harfrust::Font,
    /// Its own units in the height of the text.
    units: f32,
    /// How far letters reach above and below the line.
    up: f32,
    down: f32,
    space: Option<f32>,
}

impl Face {
    fn new(data: Vec<u8>) -> Option<Self> {
        // A font from elsewhere may be damaged on purpose.
        crate::safety::steady(move || {
            let data = Arc::new(data);
            let shared: Arc<dyn AsRef<[u8]> + Send + Sync> = data.clone();
            let shaping = harfrust::Font::new(shared, 0)?;
            let font = FontRef::from_index(&data, 0).ok()?;
            let m = font.metrics(Size::unscaled(), LocationRef::default());
            let space = font.charmap().map(' ').and_then(|g| font.glyph_metrics(Size::unscaled(), LocationRef::default()).advance_width(g));
            let sound = m.units_per_em > 0 && m.ascent.is_finite() && m.descent.is_finite();
            let (units, up, down) = (m.units_per_em as f32, m.ascent, -m.descent);
            sound.then_some(Face { data, shaping, units, up, down, space })
        })
    }

    fn font(&self) -> FontRef<'_> {
        FontRef::from_index(&self.data, 0).expect("opened before")
    }

    fn has(&self, c: char) -> bool {
        self.font().charmap().map(c).is_some()
    }
}

struct Glyph {
    path: Option<Path>,
    x: f32,
    y: f32,
    w: f32,
    word: usize,
    row: usize,
}

struct Layout {
    glyphs: Vec<Glyph>,
    /// Left and right edge of each row.
    rows: Vec<(f32, f32)>,
    w: f32,
    h: f32,
    size: f32,
    words: usize,
}

struct ToPath {
    b: PathBuilder,
    k: f32,
}

impl OutlinePen for ToPath {
    fn move_to(&mut self, x: f32, y: f32) {
        self.b.move_to(x * self.k, -y * self.k);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.b.line_to(x * self.k, -y * self.k);
    }
    fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) {
        self.b.quad_to(a * self.k, -b * self.k, x * self.k, -y * self.k);
    }
    fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
        self.b.cubic_to(a * self.k, -b * self.k, c * self.k, -d * self.k, x * self.k, -y * self.k);
    }
    fn close(&mut self) {
        self.b.close();
    }
}

pub struct Renderer {
    /// None for a font file that couldn't be read; the default font stands in.
    fonts: HashMap<String, Option<Arc<Face>>>,
    layouts: HashMap<String, Arc<Layout>>,
    backdrop: Option<(String, Pixmap)>,
}

/// How far italic letters lean, as a share of their height.
const ITALIC: f32 = 0.21;

fn ease_out(x: f32) -> f32 {
    1.0 - (1.0 - x.clamp(0.0, 1.0)).powi(3)
}

fn back_out(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0) - 1.0;
    1.0 + 2.7 * x * x * x + 1.7 * x * x
}

/// A steady pseudo-random number from 0 to 1 for item `i`.
fn rnd(i: u32, salt: u32) -> f32 {
    let mut h = i.wrapping_mul(374761393) ^ salt.wrapping_mul(668265263);
    h = (h ^ (h >> 13)).wrapping_mul(1274126177);
    ((h ^ (h >> 16)) & 0xffff) as f32 / 65535.0
}

fn rgba(c: Rgb, a: f32) -> Color {
    Color::from_rgba(c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0, a.clamp(0.0, 1.0)).unwrap()
}

fn fill(c: Rgb, a: f32) -> Paint<'static> {
    Paint { shader: Shader::SolidColor(rgba(c, a)), anti_alias: true, ..Default::default() }
}

fn brightness(c: Rgb) -> u32 {
    c[0] as u32 * 3 + c[1] as u32 * 6 + c[2] as u32
}

fn is_light(c: Rgb) -> bool {
    brightness(c) > 1400
}

fn rounded(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    let k = r * 0.4477;
    let mut b = PathBuilder::new();
    b.move_to(x + r, y);
    b.line_to(x + w - r, y);
    b.cubic_to(x + w - k, y, x + w, y + k, x + w, y + r);
    b.line_to(x + w, y + h - r);
    b.cubic_to(x + w, y + h - k, x + w - k, y + h, x + w - r, y + h);
    b.line_to(x + r, y + h);
    b.cubic_to(x + k, y + h, x, y + h - k, x, y + h - r);
    b.line_to(x, y + r);
    b.cubic_to(x, y + k, x + k, y, x + r, y);
    b.close();
    b.finish()
}

fn circle(pm: &mut Pixmap, x: f32, y: f32, r: f32, paint: &Paint) {
    if let Some(p) = PathBuilder::from_circle(x, y, r) {
        pm.fill_path(&p, paint, FillRule::Winding, Transform::identity(), None);
    }
}

impl Renderer {
    pub fn new() -> Self {
        Renderer { fonts: HashMap::new(), layouts: HashMap::new(), backdrop: None }
    }

    fn font(&mut self, name: &str) -> Arc<Face> {
        let found = self
            .fonts
            .entry(name.to_string())
            .or_insert_with(|| match BUILT_IN_FONTS.iter().find(|(n, _)| *n == name) {
                Some((_, bytes)) => Face::new(bytes.to_vec()),
                // No real font comes near 100 MB.
                None => std::fs::metadata(name).ok().filter(|m| m.len() < 100_000_000).and_then(|_| Face::new(std::fs::read(name).ok()?)),
            }
            .map(Arc::new))
            .clone();
        found.unwrap_or_else(default_font)
    }

    pub fn font_works(&mut self, name: &str) -> bool {
        self.font(name);
        self.fonts[name].is_some()
    }

    fn layout(&mut self, text: &str, font: &str, size: f32, gap: f32, max_w: f32, max_h: f32, align: Align) -> Arc<Layout> {
        let key = format!("{font}|{size:.2}|{gap:.2}|{max_w:.0}|{max_h:.0}|{align:?}|{text}");
        if let Some(l) = self.layouts.get(&key) {
            return l.clone();
        }
        if self.layouts.len() > 160 {
            self.layouts.clear();
        }
        let mut face = self.font(font);
        let mut fit = size;
        let layout = loop {
            let l = crate::safety::steady(|| Some(lay_out(text, &face, fit, gap, max_w, align)));
            let Some(l) = l else {
                // A letter in a damaged font: use another font instead of stopping.
                self.fonts.insert(font.to_string(), None);
                face = default_font();
                continue;
            };
            // Long lines shrink until they fit inside the picture.
            if (l.w <= max_w && l.h <= max_h) || fit < size * 0.25 {
                break Arc::new(l);
            }
            fit *= 0.92;
        };
        self.layouts.insert(key, layout.clone());
        layout
    }

    /// `t` is in song time; `clip` is the part of the song the video covers.
    /// `media` is the picture, GIF or video moment for `t`, already cut to size.
    #[allow(clippy::too_many_arguments)]
    pub fn frame(&mut self, p: &Project, clip: (f32, f32), levels: &Levels, t: f32, w: u32, h: u32, media: Option<&Pixmap>) -> Pixmap {
        let s = &p.style;
        let short = w.min(h) as f32;
        let mut pm = self.background(s, w, h);
        if let (Some(img), Some(i)) = (media, p.media_at(t)) {
            let m = &p.media[i];
            let progress = ((t - m.start) / (m.end - m.start).max(0.1)).clamp(0.0, 1.0);
            // Only still pictures drift; clips already move.
            let zoom = if s.picture_zoom && m.kind() == MediaKind::Picture { 1.0 + 0.12 * progress } else { 1.0 };
            let (wf, hf) = (w as f32, h as f32);
            let quality = if zoom == 1.0 { FilterQuality::Nearest } else { FilterQuality::Bilinear };
            let tr = Transform::from_translate(-wf / 2.0, -hf / 2.0).post_scale(zoom, zoom).post_translate(wf / 2.0, hf / 2.0);
            pm.draw_pixmap(0, 0, img.as_ref(), &PixmapPaint { quality, ..Default::default() }, tr, None);
            if s.picture_dim > 0.0 {
                let all = Rect::from_xywh(0.0, 0.0, wf, hf).unwrap();
                pm.fill_rect(all, &fill([0, 0, 0], s.picture_dim), Transform::identity(), None);
            }
        }
        motion(&mut pm, s, t, levels);
        visualizer(&mut pm, s, levels);

        let first = p.lines.first().map_or(clip.1, |l| l.start);
        let card_end = first.min(clip.0 + 6.0);
        if p.show_title && !(p.title.is_empty() && p.artist.is_empty()) && t < card_end && card_end - clip.0 > 0.8 {
            let a = ((card_end - t) / 0.3).clamp(0.0, 1.0);
            self.title_card(&mut pm, p, a);
        }

        if let Some(i) = p.line_at(t) {
            let line = &p.lines[i];
            let l = self.line_layout(&line.text, s, w, h);
            // Kept inside the picture even when placed at the very top or bottom.
            let margin = short * 0.05;
            let cy = (h as f32 * s.vpos).clamp(margin + l.h / 2.0, (h as f32 - margin - l.h / 2.0).max(margin + l.h / 2.0));
            draw_line(&mut pm, &l, s, line, t, levels, cy);
            if s.show_next {
                if let Some(next) = p.lines.get(i + 1).filter(|n| n.start - line.end < 4.0) {
                    let text = if s.upper { next.text.to_uppercase() } else { next.text.clone() };
                    let small = self.layout(&text, &s.font, short * s.size * 0.6, s.row_gap, w as f32 * 0.8, h as f32 * 0.2, s.align);
                    let y = cy + l.h / 2.0 + small.h / 2.0 + short * 0.05;
                    if y + small.h / 2.0 < h as f32 {
                        let a = ease_out((t - line.start) / 0.4) * 0.45;
                        let x = anchor(s.align, w as f32);
                        plain(&mut pm, &small, x, y, s, a);
                    }
                }
            }
        }
        pm
    }

    fn line_layout(&mut self, text: &str, s: &Style, w: u32, h: u32) -> Arc<Layout> {
        let text = if s.upper { text.to_uppercase() } else { text.to_string() };
        self.layout(&text, &s.font, w.min(h) as f32 * s.size, s.row_gap, w as f32 * 0.84, h as f32 * 0.7, s.align)
    }

    fn title_card(&mut self, pm: &mut Pixmap, p: &Project, a: f32) {
        // Written like a lyric: "Title - Artist", in the same style and place.
        let s = Style { anim: Anim::Fade, show_next: false, ..p.style.clone() };
        let text = [p.title.as_str(), p.artist.as_str()].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" - ");
        let (w, h) = (pm.width(), pm.height());
        let l = self.line_layout(&text, &s, w, h);
        let line = Line { start: 0.0, end: 100.0, text };
        let cy = (h as f32 * s.vpos).clamp(l.h / 2.0, (h as f32 - l.h / 2.0).max(l.h / 2.0));
        // Fully shown from the first picture, so it also works as the video cover.
        draw_line(pm, &l, &s, &line, 100.0 - 0.18 * a, &Levels::default(), cy);
    }

    fn background(&mut self, s: &Style, w: u32, h: u32) -> Pixmap {
        let key = format!("{:?}{:?}{:?}{}{w}x{h}", s.bg, s.bg1, s.bg2, s.bg_angle);
        if let Some((k, pm)) = &self.backdrop {
            if *k == key {
                return pm.clone();
            }
        }
        let mut pm = Pixmap::new(w, h).unwrap();
        pm.fill(rgba(s.bg1, 1.0));
        if s.bg != BgKind::Solid {
            let (wf, hf) = (w as f32, h as f32);
            let (sin, cos) = s.bg_angle.to_radians().sin_cos();
            let reach = (wf * cos.abs() + hf * sin.abs()) / 2.0;
            let at = |d: f32| Point::from_xy(wf / 2.0 + cos * d, hf / 2.0 + sin * d);
            let stops = vec![GradientStop::new(0.0, rgba(s.bg1, 1.0)), GradientStop::new(1.0, rgba(s.bg2, 1.0))];
            if let Some(shader) = LinearGradient::new(at(-reach), at(reach), stops, SpreadMode::Pad, Transform::identity()) {
                let all = Rect::from_xywh(0.0, 0.0, wf, hf).unwrap();
                pm.fill_rect(all, &Paint { shader, ..Default::default() }, Transform::identity(), None);
            }
        }
        self.backdrop = Some((key, pm.clone()));
        pm
    }

    /// The app's name in slanted cursive, on a transparent ground.
    pub fn logo(&mut self, size: f32, color: Rgb) -> Pixmap {
        self.cursive("Lyrica", size, color)
    }

    pub fn cursive(&mut self, text: &str, size: f32, color: Rgb) -> Pixmap {
        let l = self.layout(text, "Great Vibes", size, 1.25, 1e5, 1e5, Align::Left);
        let slant = 0.16;
        // Cursive capitals and tails reach far outside their own space.
        let pad = size * 0.4;
        let mut pm = Pixmap::new((l.w + pad * 2.0) as u32, (l.h + pad * 0.5) as u32).unwrap();
        for g in &l.glyphs {
            if let Some(path) = &g.path {
                let y = g.y + l.h / 2.0 + pad * 0.25;
                let tr = Transform::from_row(1.0, 0.0, -slant, 1.0, g.x + pad, y);
                pm.fill_path(path, &fill(color, 1.0), FillRule::Winding, tr, None);
                // A hair of extra weight keeps the thin strokes readable when small.
                let stroke = Stroke { width: size * 0.012, line_join: LineJoin::Round, ..Default::default() };
                pm.stroke_path(path, &fill(color, 1.0), &stroke, tr, None);
            }
        }
        pm
    }
}

fn default_font() -> Arc<Face> {
    static DEFAULT: OnceLock<Arc<Face>> = OnceLock::new();
    DEFAULT.get_or_init(|| Arc::new(Face::new(BUILT_IN_FONTS[0].1.to_vec()).expect("a built-in font"))).clone()
}

fn lay_out(text: &str, face: &Face, size: f32, gap: f32, max_w: f32, align: Align) -> Layout {
    let mut glyphs: Vec<Glyph> = vec![];
    let shape = |face: &Face, text: &str, x: &mut f32, word: usize, row: usize, out: &mut Vec<Glyph>| {
        let k = size / face.units;
        let mut shaped = Buffer::new();
        shaped.push_str(text);
        shaped.guess_segment_properties();
        if harfrust::shape(&ShaperFont::new(&face.shaping), &mut shaped, ShapeOptions::new()).is_err() {
            return;
        }
        let outlines = face.font().outline_glyphs();
        for (info, pos) in shaped.glyph_infos().iter().zip(shaped.glyph_positions()) {
            let mut o = ToPath { b: PathBuilder::new(), k };
            if let Some(g) = outlines.get(skrifa::GlyphId::new(info.glyph_id)) {
                let _ = g.draw(DrawSettings::unhinted(Size::unscaled(), LocationRef::default()), &mut o);
            }
            let w = pos.x_advance as f32 * k;
            glyphs_push(out, o.b.finish(), *x + pos.x_offset as f32 * k, -pos.y_offset as f32 * k, w, word, row);
            *x += w;
        }
    };
    let k = size / face.units;
    let space = face.space.map_or(size * 0.28, |a| a * k);
    let (up, down) = (face.up * k, face.down * k);
    let line_h = size * gap;

    let mut rows: Vec<(f32, f32)> = vec![];
    let (mut x, mut row) = (0.0f32, 0usize);
    // Each word, and whether the person put a line break before it.
    let words: Vec<(&str, bool)> = text
        .lines()
        .flat_map(|l| l.split_whitespace().enumerate().map(|(i, w)| (w, i == 0)))
        .collect();
    for (wi, (word, breaks)) in words.iter().enumerate() {
        let mut part: Vec<Glyph> = vec![];
        let mut wx = 0.0;
        // Letters missing from the font are borrowed from one on the computer.
        let mut run = String::new();
        let mut run_font: Option<usize> = None;
        let pick = |c: char| -> Option<usize> {
            if c.is_ascii() || face.has(c) {
                return None;
            }
            spare_fonts().iter().position(|f| f.has(c))
        };
        let flush = |run: &mut String, font: Option<usize>, wx: &mut f32, part: &mut Vec<Glyph>| {
            if run.is_empty() {
                return;
            }
            match font.map(|i| &spare_fonts()[i]) {
                Some(f) => shape(f, run, wx, wi, 0, part),
                None => shape(face, run, wx, wi, 0, part),
            }
            run.clear();
        };
        for c in word.chars() {
            let f = pick(c);
            if f != run_font {
                flush(&mut run, run_font, &mut wx, &mut part);
                run_font = f;
            }
            run.push(c);
        }
        flush(&mut run, run_font, &mut wx, &mut part);

        if x > 0.0 && (*breaks || x + space + wx > max_w) {
            rows.push((0.0, x));
            row += 1;
            x = 0.0;
        }
        let left = if x > 0.0 { x + space } else { 0.0 };
        for mut g in part {
            g.x += left;
            g.row = row;
            glyphs.push(g);
        }
        x = left + wx;
    }
    rows.push((0.0, x));

    let w = rows.iter().map(|r| r.1).fold(0.0, f32::max);
    let h = line_h * rows.len() as f32;
    for r in &mut rows {
        let shift = match align {
            Align::Left => 0.0,
            Align::Center => -r.1 / 2.0,
            Align::Right => -r.1,
        };
        *r = (shift, r.1 + shift);
    }
    let base = (line_h - (up + down)) / 2.0 + up;
    for g in &mut glyphs {
        g.x += rows[g.row].0;
        g.y += g.row as f32 * line_h + base - h / 2.0;
    }
    Layout { glyphs, rows, w, h, size, words: words.len().max(1) }
}

fn glyphs_push(out: &mut Vec<Glyph>, path: Option<Path>, x: f32, y: f32, w: f32, word: usize, row: usize) {
    out.push(Glyph { path, x, y, w, word, row });
}

/// Where the text's own zero sits across the picture.
fn anchor(align: Align, w: f32) -> f32 {
    match align {
        Align::Left => w * 0.08,
        Align::Center => w * 0.5,
        Align::Right => w * 0.92,
    }
}

fn plain(pm: &mut Pixmap, l: &Layout, x: f32, y: f32, s: &Style, a: f32) {
    let paint = fill(s.color, a);
    let slant = if s.italic { ITALIC } else { 0.0 };
    for g in &l.glyphs {
        if let Some(p) = &g.path {
            pm.fill_path(p, &paint, FillRule::Winding, Transform::from_row(1.0, 0.0, -slant, 1.0, x + g.x, y + g.y), None);
        }
    }
}

fn draw_line(pm: &mut Pixmap, l: &Layout, s: &Style, line: &Line, t: f32, levels: &Levels, cy: f32) {
    let cx = anchor(s.align, pm.width() as f32);
    let len = (line.end - line.start).max(0.05);
    let ins = s.anim_secs.min(len * 0.5).max(0.01);
    let outs = 0.18f32.min(len * 0.25);
    let since = t - line.start;
    let enter = (since / ins).clamp(0.0, 1.0);
    let leave = ((line.end - t) / outs).clamp(0.0, 1.0);
    let sung = (since / (len * 0.88)).clamp(0.0, 1.0);
    let n = l.glyphs.len().max(1) as f32;
    let size = l.size;
    let slant = if s.italic { ITALIC } else { 0.0 };

    // The whole block's own movement.
    let zoom = match s.anim {
        Anim::Pop => 0.6 + 0.4 * back_out(enter),
        Anim::SlowZoom => 0.93 + 0.12 * (since / len),
        Anim::Beat => 1.0 + 0.09 * levels.bass,
        _ => 1.0,
    };

    if s.fx == TextFx::Panel {
        let pad = size * 0.35;
        let left = l.rows.iter().map(|r| r.0).fold(f32::MAX, f32::min);
        let right = l.rows.iter().map(|r| r.1).fold(f32::MIN, f32::max);
        if let Some(p) = rounded(cx + left - pad, cy - l.h / 2.0 - pad * 0.6, right - left + pad * 2.0, l.h + pad * 1.2, size * 0.25) {
            let c = if is_light(s.color) { [0, 0, 0] } else { [255, 255, 255] };
            pm.fill_path(&p, &fill(c, 0.55 * ease_out(enter) * leave), FillRule::Winding, Transform::identity(), None);
        }
    }

    let total: f32 = l.rows.iter().map(|r| r.1 - r.0).sum::<f32>().max(1.0);
    let sweep = sung * total;
    let before: Vec<f32> = l
        .rows
        .iter()
        .scan(0.0, |acc, r| {
            let v = *acc;
            *acc += r.1 - r.0;
            Some(v)
        })
        .collect();

    let placed: Vec<(Transform, f32)> = l
        .glyphs
        .iter()
        .enumerate()
        .map(|(i, g)| {
            let (mut dy, mut scale) = (0.0, 1.0);
            let a;
            match s.anim {
                Anim::Fade | Anim::SlowZoom | Anim::Beat | Anim::Karaoke => a = ease_out(enter),
                Anim::Pop => a = (enter * 2.0).min(1.0),
                Anim::Rise => {
                    dy = (1.0 - ease_out(enter)) * size * 0.7;
                    a = ease_out(enter);
                }
                Anim::Typewriter => {
                    // Typing takes 60% of the line, but never longer than a brisk typist.
                    let typing = (len * 0.6).min(n * 0.09);
                    a = if i as f32 / n * typing <= since { 1.0 } else { 0.0 };
                }
                Anim::Words => {
                    let at = g.word as f32 / l.words as f32 * len * 0.7;
                    let e = (since - at) / ins.min(0.25);
                    a = e.clamp(0.0, 1.0);
                    scale = 1.25 - 0.25 * ease_out(e);
                }
                Anim::Drop => {
                    let e = (since - i as f32 / n * ins * 1.5) / ins;
                    dy = -(1.0 - back_out(e)) * size * 0.9;
                    a = (e * 2.0).clamp(0.0, 1.0);
                }
                Anim::Wave => {
                    dy = (since * 3.2 + i as f32 * 0.42).sin() * size * 0.075;
                    a = ease_out(enter);
                }
            }
            let mid = g.w / 2.0;
            let lift = size * 0.35;
            let tr = Transform::from_row(1.0, 0.0, -slant, 1.0, 0.0, 0.0)
                .post_translate(-mid, lift)
                .post_scale(scale, scale)
                .post_translate(g.x + mid, g.y - lift + dy)
                .post_scale(zoom, zoom)
                .post_translate(cx, cy);
            (tr, a * leave)
        })
        .collect();

    let mut under = |c: Rgb, alpha: f32, width: f32, dx: f32, dy: f32| {
        let stroke = Stroke { width, line_join: LineJoin::Round, line_cap: LineCap::Round, ..Default::default() };
        for (g, (tr, a)) in l.glyphs.iter().zip(&placed) {
            let (Some(p), true) = (&g.path, *a > 0.004) else { continue };
            let tr = tr.post_translate(dx, dy);
            if width > 0.0 {
                pm.stroke_path(p, &fill(c, alpha * a), &stroke, tr, None);
            } else {
                pm.fill_path(p, &fill(c, alpha * a), FillRule::Winding, tr, None);
            }
        }
    };
    match s.fx {
        TextFx::Shadow => {
            under([0, 0, 0], 0.10, size * 0.10, size * 0.02, size * 0.05);
            under([0, 0, 0], 0.30, 0.0, size * 0.015, size * 0.045);
        }
        TextFx::Outline => {
            let c = if brightness(s.color) > 600 { [12, 12, 20] } else { [255, 255, 255] };
            under(c, 1.0, size * 0.11, 0.0, 0.0);
        }
        TextFx::Glow => {
            let power = 0.8 + 0.6 * levels.bass;
            for (width, a) in [(0.46, 0.045), (0.32, 0.06), (0.20, 0.10), (0.10, 0.22)] {
                under(s.accent, a * power, size * width, 0.0, 0.0);
            }
        }
        TextFx::None | TextFx::Panel => {}
    }

    for (g, (tr, a)) in l.glyphs.iter().zip(&placed) {
        let (Some(p), true) = (&g.path, *a > 0.004) else { continue };
        let paint = if s.anim == Anim::Karaoke {
            let done = (sweep - before[g.row] - (g.x - l.rows[g.row].0)) / g.w.max(0.01);
            if done <= 0.0 {
                fill(s.color, *a)
            } else if done >= 1.0 {
                fill(s.accent, *a)
            } else {
                // The colour edge runs through the letter being sung.
                let edge = done * g.w;
                let stops = vec![GradientStop::new(0.0, rgba(s.accent, *a)), GradientStop::new(1.0, rgba(s.color, *a))];
                let soft = size * 0.02;
                let (from, to) = (Point::from_xy(edge - soft, 0.0), Point::from_xy(edge + soft, 0.0));
                match LinearGradient::new(from, to, stops, SpreadMode::Pad, Transform::identity()) {
                    Some(shader) => Paint { shader, anti_alias: true, ..Default::default() },
                    None => fill(s.color, *a),
                }
            }
        } else if s.anim == Anim::Words && l.words > 1 {
            // The newest word carries the highlight colour.
            let newest = ((since / (len * 0.7)) * l.words as f32) as usize;
            fill(if g.word == newest.min(l.words - 1) { s.accent } else { s.color }, *a)
        } else {
            fill(s.color, *a)
        };
        pm.fill_path(p, &paint, FillRule::Winding, *tr, None);
    }
}

fn motion(pm: &mut Pixmap, s: &Style, t: f32, levels: &Levels) {
    let (w, h) = (pm.width() as f32, pm.height() as f32);
    let short = w.min(h);
    let amount = s.motion_amount.clamp(0.0, 1.0);
    let ink = if is_light(s.bg1) { s.accent } else { [255, 255, 255] };
    let count = |most: f32| (most * amount) as u32;
    let wrap = |v: f32| v.rem_euclid(1.0);
    match s.motion {
        Motion::None => {}
        Motion::Lights => {
            for i in 0..count(36.0) {
                let r = short * (0.015 + 0.07 * rnd(i, 1).powi(2));
                let x = wrap(rnd(i, 2) + (t * 0.05 + rnd(i, 3) * 6.3).sin() * 0.05) * w;
                let y = (1.1 - wrap(rnd(i, 4) + t * (0.01 + 0.03 * rnd(i, 5))) * 1.2) * h;
                let a = 0.05 + 0.10 * (0.5 + 0.5 * (t * (0.4 + rnd(i, 6)) + i as f32).sin());
                let c = if i % 3 == 0 { s.accent } else { ink };
                circle(pm, x, y, r, &fill(c, a));
                circle(pm, x, y, r * 0.72, &fill(c, a * 0.5));
            }
        }
        Motion::Stars => {
            for i in 0..count(170.0) {
                let r = short * (0.0009 + 0.0028 * rnd(i, 1).powi(3));
                let a = 0.25 + 0.6 * (0.5 + 0.5 * (t * (0.6 + 2.0 * rnd(i, 6)) + i as f32 * 2.4).sin());
                let x = wrap(rnd(i, 2) + t * 0.0025) * w;
                circle(pm, x, rnd(i, 4) * h, r.max(0.4), &fill(ink, a));
            }
        }
        Motion::Snow => {
            for i in 0..count(150.0) {
                let near = rnd(i, 1);
                let r = short * (0.0025 + 0.007 * near * near);
                let y = wrap(rnd(i, 4) + t * (0.04 + 0.09 * near)) * 1.06 - 0.03;
                let x = wrap(rnd(i, 2) + (t * (0.3 + 0.5 * rnd(i, 3)) + i as f32).sin() * 0.018);
                circle(pm, x * w, y * h, r, &fill(ink, 0.35 + 0.5 * near));
            }
        }
        Motion::Rain => {
            for i in 0..count(190.0) {
                let near = rnd(i, 1);
                let len = short * (0.03 + 0.06 * near);
                let y = wrap(rnd(i, 4) + t * (0.7 + 0.7 * near)) * (h + len * 2.0) - len;
                let x = wrap(rnd(i, 2) - t * 0.02) * w;
                let mut b = PathBuilder::new();
                b.move_to(x, y);
                b.line_to(x - len * 0.12, y + len);
                if let Some(p) = b.finish() {
                    let stroke = Stroke { width: short * (0.0012 + 0.0016 * near), ..Default::default() };
                    pm.stroke_path(&p, &fill(ink, 0.10 + 0.22 * near), &stroke, Transform::identity(), None);
                }
            }
        }
        Motion::Waves => {
            for k in 0..4 {
                let k = k as f32;
                let mut b = PathBuilder::new();
                b.move_to(0.0, h);
                for i in 0..=48 {
                    let x = i as f32 / 48.0;
                    let swell = (x * (5.0 + k) + t * (0.5 + 0.17 * k) + k * 1.7).sin() + 0.5 * (x * 11.0 - t * 0.6 + k).sin();
                    let y = 1.0 - (0.10 + 0.32 * amount) * (1.0 - k * 0.22) + swell * 0.018 * (1.0 + levels.bass);
                    b.line_to(x * w, y * h);
                }
                b.line_to(w, h);
                b.close();
                if let Some(p) = b.finish() {
                    let c = if k as u32 % 2 == 0 { s.accent } else { ink };
                    pm.fill_path(&p, &fill(c, 0.10), FillRule::Winding, Transform::identity(), None);
                }
            }
        }
    }
}

fn visualizer(pm: &mut Pixmap, s: &Style, levels: &Levels) {
    let (w, h) = (pm.width() as f32, pm.height() as f32);
    let short = w.min(h);
    let paint = fill(s.accent, 0.85);
    let mut pill = |x: f32, y: f32, bw: f32, bh: f32| {
        if let Some(p) = rounded(x, y, bw, bh, bw / 2.0) {
            pm.fill_path(&p, &paint, FillRule::Winding, Transform::identity(), None);
        }
    };
    let slot = w * 0.84 / BANDS as f32;
    let left = w * 0.08;
    match s.viz {
        Viz::None => {}
        Viz::Bars => {
            for (i, v) in levels.bands.iter().enumerate() {
                let bh = slot * 0.6 + v * short * 0.17;
                pill(left + (i as f32 + 0.2) * slot, h * 0.94 - bh, slot * 0.6, bh);
            }
        }
        Viz::Mirror => {
            // Low notes in the middle, high notes at both sides.
            for i in 0..BANDS {
                let band = if i < BANDS / 2 { BANDS / 2 - 1 - i } else { i - BANDS / 2 } * 2;
                let bh = slot * 0.6 + levels.bands[band] * short * 0.2;
                pill(left + (i as f32 + 0.2) * slot, h * 0.87 - bh / 2.0, slot * 0.6, bh);
            }
        }
        Viz::Line => {
            let mut b = PathBuilder::new();
            let pt = |i: usize| (left + (i as f32 + 0.5) * slot, h * 0.92 - levels.bands[i] * short * 0.16);
            b.move_to(left, h * 0.92);
            for i in 0..BANDS - 1 {
                let ((x, y), (nx, ny)) = (pt(i), pt(i + 1));
                b.quad_to(x, y, (x + nx) / 2.0, (y + ny) / 2.0);
            }
            b.line_to(left + w * 0.84, h * 0.92);
            if let Some(p) = b.finish() {
                let stroke = Stroke { width: short * 0.006, line_join: LineJoin::Round, line_cap: LineCap::Round, ..Default::default() };
                pm.stroke_path(&p, &paint, &stroke, Transform::identity(), None);
            }
        }
        Viz::Ring => {
            let n = BANDS * 3;
            let base = short * 0.40;
            for i in 0..n {
                let a = i as f32 / n as f32 * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
                // Mirrored, so the ring has no seam.
                let half = if i <= n / 2 { i } else { n - i };
                let v = levels.bands[(half * BANDS / (n / 2 + 1)).min(BANDS - 1)];
                let (sin, cos) = a.sin_cos();
                let r2 = base + short * (0.008 + 0.075 * v);
                let mut b = PathBuilder::new();
                b.move_to(w / 2.0 + cos * base, h / 2.0 + sin * base);
                b.line_to(w / 2.0 + cos * r2, h / 2.0 + sin * r2);
                if let Some(p) = b.finish() {
                    let stroke = Stroke { width: short * 0.009, line_cap: LineCap::Round, ..Default::default() };
                    pm.stroke_path(&p, &paint, &stroke, Transform::identity(), None);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loud() -> Levels {
        Levels { bands: [0.7; BANDS], bass: 0.7 }
    }

    #[test]
    fn every_look_draws_words_inside_the_picture() {
        let mut r = Renderer::new();
        let mut p = Project::sample();
        for ratio in Ratio::ALL {
            p.ratio = *ratio;
            let (w, h) = ratio.size(180);
            for style in templates() {
                p.style = style;
                let with = r.frame(&p, (0.0, 27.5), &loud(), 4.4, w, h, None);
                let mut empty = p.clone();
                empty.lines.clear();
                empty.show_title = false;
                let without = r.frame(&empty, (0.0, 27.5), &loud(), 4.4, w, h, None);
                let changed: Vec<usize> = (0..(w * h) as usize).filter(|i| with.pixels()[*i] != without.pixels()[*i]).collect();
                assert!(changed.len() > 150, "{} has no words", p.style.template);
                let edge = changed.iter().filter(|i| (**i as u32 % w) < 2 || (**i as u32 % w) > w - 3).count();
                assert_eq!(edge, 0, "{} runs off the side", p.style.template);
            }
        }
    }

    #[test]
    fn every_animation_and_odd_text_is_safe() {
        let mut r = Renderer::new();
        let mut p = Project::sample();
        let texts = ["", "a", "Привет 你好 مرحبا ♪", "Supercalifragilisticexpialidociousandthensomemoreletters", &"very long ".repeat(60)];
        for text in texts {
            for anim in Anim::ALL {
                p.style.anim = *anim;
                p.lines = vec![Line { start: 1.0, end: 1.2, text: text.to_string() }];
                for t in [0.0, 1.0, 1.1, 1.199, 1.2] {
                    r.frame(&p, (0.0, 2.0), &loud(), t, 90, 160, None);
                }
            }
        }
    }

    #[test]
    fn karaoke_colour_moves_through_the_line() {
        let mut r = Renderer::new();
        let mut p = Project::sample();
        p.style = Style { anim: Anim::Karaoke, color: [255; 3], accent: [255, 0, 0], motion: Motion::None, viz: Viz::None,
            fx: TextFx::None, bg: BgKind::Solid, bg1: [0; 3], ..Style::default() };
        let mut red = |t: f32| {
            let f = r.frame(&p, (0.0, 27.5), &Levels::default(), t, 180, 320, None);
            f.pixels().iter().filter(|c| c.red() > 200 && c.green() < 60).count()
        };
        let (a, b, c) = (red(3.0), red(3.8), red(4.7));
        assert!(a < b && b < c, "{a} {b} {c}");
    }
}
