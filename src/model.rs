//! What a Lyrica project is: a song, timed lines and a look.

use serde::{Deserialize, Serialize};

pub type Rgb = [u8; 3];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub start: f32,
    pub end: f32,
    pub text: String,
}

/// A fixed set of choices that can be listed and named in the window.
macro_rules! choices {
    ($name:ident { $($v:ident => $label:expr),+ $(,)? }) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum $name { $($v),+ }
        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$v),+];
            pub fn label(self) -> &'static str { match self { $($name::$v => $label),+ } }
        }
    };
}

choices!(Ratio { Tall => "9:16", Portrait => "4:5", Square => "1:1", Wide => "16:9" });
choices!(Anim {
    Fade => "Fade", Rise => "Rise", Pop => "Pop", SlowZoom => "Slow zoom",
    Typewriter => "Typewriter", Words => "Word by word", Karaoke => "Karaoke",
    Drop => "Letter drop", Wave => "Wave", Beat => "Beat pulse",
});
choices!(TextFx { None => "None", Shadow => "Shadow", Outline => "Outline", Glow => "Glow", Panel => "Panel" });
choices!(Align { Left => "Left", Center => "Center", Right => "Right" });
choices!(BgKind { Gradient => "Gradient", Solid => "One color" });
choices!(Motion { None => "None", Lights => "Lights", Stars => "Stars", Snow => "Snow", Rain => "Rain", Waves => "Waves" });
choices!(Viz { None => "Off", Bars => "Bars", Mirror => "Mirror bars", Line => "Line", Ring => "Ring" });

impl Ratio {
    /// Width and height for a given short side, always even as video needs.
    pub fn size(self, short: u32) -> (u32, u32) {
        let (w, h) = match self {
            Ratio::Tall => (short, short * 16 / 9),
            Ratio::Portrait => (short, short * 5 / 4),
            Ratio::Square => (short, short),
            Ratio::Wide => (short * 16 / 9, short),
        };
        (w & !1, h & !1)
    }
    pub fn aspect(self) -> f32 {
        match self {
            Ratio::Tall => 9.0 / 16.0,
            Ratio::Portrait => 4.0 / 5.0,
            Ratio::Square => 1.0,
            Ratio::Wide => 16.0 / 9.0,
        }
    }
    pub fn hint(self) -> &'static str {
        match self {
            Ratio::Tall => "Stories, Shorts, Status",
            Ratio::Portrait => "Feed posts",
            Ratio::Square => "Square posts",
            Ratio::Wide => "TV and video sites",
        }
    }
}

/// Stands in for a song file when the built-in tune is used.
pub const SAMPLE: &str = "sample tune";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind {
    Picture,
    Gif,
    Video,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Media {
    pub start: f32,
    pub end: f32,
    pub path: String,
}

impl Media {
    pub fn kind(&self) -> MediaKind {
        kind_of(&self.path)
    }
}

pub fn kind_of(path: &str) -> MediaKind {
    let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "gif" => MediaKind::Gif,
        "mp4" | "mov" | "m4v" | "avi" | "wmv" | "3gp" => MediaKind::Video,
        _ => MediaKind::Picture,
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Style {
    pub template: String,
    /// A built-in font name, or the full path of a font file the person added.
    pub font: String,
    /// Text height as a share of the picture's short side.
    pub size: f32,
    /// From one row of words to the next, as a share of the text height.
    pub row_gap: f32,
    pub upper: bool,
    pub italic: bool,
    pub color: Rgb,
    pub accent: Rgb,
    pub align: Align,
    /// 0 is the top of the picture, 1 the bottom.
    pub vpos: f32,
    pub fx: TextFx,
    pub anim: Anim,
    pub anim_secs: f32,
    pub show_next: bool,
    pub bg: BgKind,
    pub bg1: Rgb,
    pub bg2: Rgb,
    pub bg_angle: f32,
    pub picture_dim: f32,
    pub picture_zoom: bool,
    /// Show the whole picture instead of filling the frame with it.
    pub picture_fit: bool,
    pub motion: Motion,
    pub motion_amount: f32,
    pub viz: Viz,
}

impl Default for Style {
    fn default() -> Self {
        Style {
            template: String::new(),
            font: "Poppins".into(),
            size: 0.105,
            row_gap: 1.3,
            upper: false,
            italic: false,
            color: [255, 255, 255],
            accent: [255, 122, 107],
            align: Align::Center,
            vpos: 0.5,
            fx: TextFx::Shadow,
            anim: Anim::Rise,
            anim_secs: 0.35,
            show_next: false,
            bg: BgKind::Gradient,
            bg1: [30, 27, 58],
            bg2: [140, 60, 90],
            bg_angle: 60.0,
            picture_dim: 0.0,
            picture_zoom: false,
            picture_fit: false,
            motion: Motion::Lights,
            motion_amount: 0.5,
            viz: Viz::None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Project {
    pub title: String,
    pub artist: String,
    pub album: String,
    /// A file, or `SAMPLE` for the built-in tune. None until the person picks one.
    pub song: Option<String>,
    /// Pictures, GIFs and video clips, in order and never overlapping.
    pub media: Vec<Media>,
    pub lines: Vec<Line>,
    pub style: Style,
    pub ratio: Ratio,
    pub show_title: bool,
    /// The part of the song that ends up in the video, in seconds.
    pub clip: Option<(f32, f32)>,
}

impl Default for Project {
    fn default() -> Self {
        Project {
            title: String::new(),
            artist: String::new(),
            album: String::new(),
            song: None,
            media: vec![],
            lines: vec![],
            style: templates()[0].clone(),
            ratio: Ratio::Wide,
            show_title: true,
            clip: None,
        }
    }
}

impl Project {
    pub fn sample() -> Self {
        // Twelve bars of 2.5 seconds; one line per bar after a one-bar intro.
        let words = [
            "Streetlights hum a quiet tune",
            "Coffee cooling, paper moon",
            "I wrote your name along the rain",
            "And let it wash back down again",
            "So sing it loud, sing it slow",
            "Every word you used to know",
            "The night is ours, the road is long",
            "We'll find our way inside this song",
            "Inside this song",
        ];
        let lines = words
            .iter()
            .enumerate()
            .map(|(i, w)| Line { start: 2.5 + i as f32 * 2.5, end: 5.0 + i as f32 * 2.5, text: w.to_string() })
            .collect();
        Project { title: "Paper Moon".into(), artist: "Lyrica sample".into(), song: Some(SAMPLE.into()), lines, ..Default::default() }
    }

    pub fn media_at(&self, t: f32) -> Option<usize> {
        self.media.iter().rposition(|m| t >= m.start && t < m.end)
    }

    pub fn line_at(&self, t: f32) -> Option<usize> {
        self.lines.iter().rposition(|l| t >= l.start && t < l.end)
    }

    pub fn sort(&mut self) {
        self.lines.sort_by(|a, b| a.start.total_cmp(&b.start));
    }

    /// The start and end of the video within the song.
    pub fn range(&self, duration: f32) -> (f32, f32) {
        match self.clip {
            Some((a, b)) => {
                let a = a.clamp(0.0, (duration - 0.5).max(0.0));
                (a, b.clamp(a + 0.5, duration.max(a + 0.5)))
            }
            None => (0.0, duration),
        }
    }
}

/// The looks a person can pick. Each one is a complete style; none is locked.
pub fn templates() -> Vec<Style> {
    let base = Style::default();
    // Outlined words over the artwork, and nothing else.
    let plain = Style {
        size: 0.106,
        row_gap: 1.05,
        fx: TextFx::Outline,
        anim: Anim::Fade,
        anim_secs: 0.25,
        bg1: [24, 34, 42],
        bg2: [10, 12, 18],
        bg_angle: 90.0,
        motion: Motion::None,
        ..base.clone()
    };
    let t = |name: &str, font: &str, s: Style| Style { template: name.into(), font: font.into(), ..s };
    vec![
        // The first two follow the finished videos in the person's own pictures.
        t("Sky Blue", "Delius", Style { color: [62, 180, 255], accent: [255, 214, 64], ..plain.clone() }),
        t("Hot Pink", "Delius", Style { color: [255, 46, 136], accent: [255, 236, 120], italic: true, ..plain.clone() }),
        t("Midnight Drive", "Poppins", Style {
            bg1: [18, 20, 48], bg2: [168, 62, 92], accent: [255, 158, 120], viz: Viz::Bars, ..base.clone()
        }),
        t("Neon Sign", "Righteous", Style {
            color: [255, 236, 250], accent: [255, 64, 160], fx: TextFx::Glow, anim: Anim::Beat,
            bg1: [10, 8, 24], bg2: [36, 12, 54], motion: Motion::Rain, motion_amount: 0.35, ..base.clone()
        }),
        t("Karaoke Night", "Poppins Bold", Style {
            color: [235, 240, 255], accent: [255, 214, 64], fx: TextFx::Outline, anim: Anim::Karaoke, show_next: true,
            bg1: [8, 38, 82], bg2: [18, 110, 130], motion: Motion::Lights, viz: Viz::None, ..base.clone()
        }),
        t("Love Letter", "Great Vibes", Style {
            size: 0.15, color: [104, 28, 48], accent: [196, 60, 84], fx: TextFx::None, anim: Anim::Fade, anim_secs: 0.6,
            bg1: [255, 238, 228], bg2: [246, 196, 196], motion: Motion::Lights, motion_amount: 0.4, ..base.clone()
        }),
        t("Big Statement", "Anton", Style {
            size: 0.17, upper: true, color: [18, 18, 18], accent: [214, 40, 30], fx: TextFx::None, anim: Anim::Words,
            bg: BgKind::Solid, bg1: [250, 204, 42], bg2: [250, 160, 42], motion: Motion::None, ..base.clone()
        }),
        t("Golden Hour", "Abril Fatface", Style {
            size: 0.12, color: [255, 248, 230], accent: [255, 210, 120], anim: Anim::SlowZoom,
            bg1: [240, 140, 60], bg2: [120, 40, 70], bg_angle: 90.0, motion: Motion::Lights, motion_amount: 0.7, ..base.clone()
        }),
        t("Deep Water", "Pacifico", Style {
            size: 0.115, accent: [120, 230, 220], anim: Anim::Wave,
            bg1: [10, 70, 100], bg2: [6, 22, 48], bg_angle: 90.0, motion: Motion::Waves, ..base.clone()
        }),
        t("First Snow", "Shadows Into Light", Style {
            size: 0.13, accent: [190, 220, 255], anim: Anim::Fade, anim_secs: 0.5,
            bg1: [58, 82, 120], bg2: [156, 178, 204], bg_angle: 90.0, motion: Motion::Snow, ..base.clone()
        }),
        t("Old Typewriter", "Special Elite", Style {
            size: 0.09, color: [44, 38, 32], accent: [150, 50, 40], fx: TextFx::None, anim: Anim::Typewriter, align: Align::Left,
            bg1: [240, 232, 212], bg2: [222, 208, 180], motion: Motion::None, ..base.clone()
        }),
        t("Marquee", "Bebas Neue", Style {
            size: 0.16, upper: true, accent: [255, 90, 70], fx: TextFx::Shadow, anim: Anim::Drop,
            bg1: [120, 16, 30], bg2: [32, 6, 14], motion: Motion::Stars, viz: Viz::Mirror, ..base.clone()
        }),
        t("Vinyl Club", "Lobster", Style {
            size: 0.12, color: [250, 236, 214], accent: [240, 150, 70], anim: Anim::Pop,
            bg1: [46, 30, 28], bg2: [20, 14, 16], motion: Motion::None, viz: Viz::Ring, ..base.clone()
        }),
        t("Night Sky", "Poppins", Style {
            size: 0.095, accent: [150, 190, 255], anim: Anim::Rise, fx: TextFx::Glow,
            bg1: [6, 10, 28], bg2: [28, 44, 92], bg_angle: 90.0, motion: Motion::Stars, viz: Viz::Line, ..base.clone()
        }),
    ]
}
