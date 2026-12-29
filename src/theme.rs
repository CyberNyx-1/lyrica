//! Colours and controls, after the person's pictures of the app.

use std::sync::Arc;

use eframe::egui::*;
use tiny_skia::Pixmap;

use crate::render::BUILT_IN_FONTS;

// Measured in the pictures.
pub const GROUND: Color32 = Color32::from_rgb(36, 36, 36);
pub const CARD: Color32 = Color32::from_rgb(48, 48, 48);
pub const LINE: Color32 = Color32::BLACK;
pub const ACCENT: Color32 = Color32::from_rgb(5, 219, 253);
pub const OLIVE: Color32 = Color32::from_rgb(150, 156, 60);
pub const TEAL: Color32 = Color32::from_rgb(60, 200, 200);
pub const OFF: Color32 = Color32::from_rgb(84, 84, 84);

pub const PANEL: Color32 = Color32::from_rgb(40, 40, 40);
pub const RAISED: Color32 = Color32::from_rgb(60, 60, 60);
pub const HOVER: Color32 = Color32::from_rgb(78, 78, 78);
pub const TEXT: Color32 = Color32::from_rgb(240, 240, 240);
pub const MUTED: Color32 = Color32::from_rgb(168, 168, 168);
pub const ON_ACCENT: Color32 = Color32::from_rgb(4, 32, 38);

/// Signs in the Material Icons font.
pub mod icon {
    pub const MENU: &str = "\u{e5d2}";
    pub const GIF: &str = "\u{e7a3}";
    pub const FILM: &str = "\u{e8da}";
    pub const PICTURE: &str = "\u{e3f4}";
    pub const LYRICS: &str = "\u{e048}";
    pub const CAMERA: &str = "\u{e04b}";
    pub const EDIT: &str = "\u{e3c9}";
    pub const REWIND: &str = "\u{e020}";
    pub const UNDO: &str = "\u{e166}";
    pub const PICTURES: &str = "\u{e413}";
    pub const WRENCH: &str = "\u{e869}";
    pub const VIDEOS: &str = "\u{e04a}";
    pub const BACKUP: &str = "\u{e1db}";
    pub const HELP: &str = "\u{e887}";
    pub const BACK: &str = "\u{e5c4}";
    pub const SEARCH: &str = "\u{e8b6}";
    pub const SELECT: &str = "\u{e162}";
    pub const MORE: &str = "\u{e5d4}";
    pub const FOLDER: &str = "\u{e2c7}";
    pub const PLAY: &str = "\u{e037}";
    pub const PAUSE: &str = "\u{e034}";
    pub const SPARKLE: &str = "\u{e65f}";
    pub const CLOSE: &str = "\u{e5cd}";
    pub const DELETE: &str = "\u{e872}";
    pub const ADD: &str = "\u{e145}";
    pub const SAVE: &str = "\u{e161}";
    /// Two joined notes; drawn by hand, as the font has no such sign.
    pub const MUSIC: &str = "music";
    pub const START: &str = "{";
    pub const END: &str = "}";
}

pub fn icons(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("icons".into()))
}

pub fn apply(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    let standard = fonts.families[&FontFamily::Proportional].clone();
    for (name, bytes) in BUILT_IN_FONTS {
        fonts.font_data.insert(name.to_string(), Arc::new(FontData::from_static(bytes)));
        let family = std::iter::once(name.to_string()).chain(standard.iter().cloned()).collect();
        fonts.families.insert(FontFamily::Name((*name).into()), family);
    }
    let signs = FontData::from_static(include_bytes!("../assets/fonts/MaterialIcons-Regular.ttf"));
    fonts.font_data.insert("icons".into(), Arc::new(signs));
    fonts.families.insert(FontFamily::Name("icons".into()), vec!["icons".into()]);
    // The hand-drawn letters of the pictures, for the whole window.
    fonts.families.get_mut(&FontFamily::Proportional).unwrap().insert(0, "Delius".into());
    ctx.set_fonts(fonts);
    ctx.set_theme(Theme::Dark);

    ctx.all_styles_mut(|s| {
        s.text_styles = [
            (TextStyle::Heading, FontId::proportional(22.0)),
            (TextStyle::Body, FontId::proportional(15.0)),
            (TextStyle::Button, FontId::proportional(15.0)),
            (TextStyle::Small, FontId::proportional(13.0)),
            (TextStyle::Monospace, FontId::monospace(12.5)),
        ]
        .into();
        s.spacing.item_spacing = vec2(8.0, 8.0);
        s.spacing.button_padding = vec2(12.0, 6.0);
        s.spacing.interact_size.y = 30.0;
        s.spacing.slider_width = 150.0;
        s.spacing.icon_width = 18.0;
        s.spacing.scroll = style::ScrollStyle::thin();
        let v = &mut s.visuals;
        v.panel_fill = GROUND;
        v.window_fill = PANEL;
        v.window_stroke = Stroke::new(1.0_f32, RAISED);
        v.window_corner_radius = 4.into();
        v.menu_corner_radius = 4.into();
        v.extreme_bg_color = Color32::from_rgb(26, 26, 26);
        v.faint_bg_color = RAISED;
        v.selection.bg_fill = ACCENT.gamma_multiply(0.35);
        v.selection.stroke = Stroke::new(1.0_f32, ACCENT);
        v.hyperlink_color = ACCENT;
        v.slider_trailing_fill = true;
        let look = |w: &mut style::WidgetVisuals, bg: Color32| {
            w.bg_fill = bg;
            w.weak_bg_fill = bg;
            w.bg_stroke = Stroke::NONE;
            w.fg_stroke = Stroke::new(1.2_f32, TEXT);
            w.corner_radius = 4.into();
            w.expansion = 0.0;
        };
        look(&mut v.widgets.noninteractive, GROUND);
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, RAISED);
        look(&mut v.widgets.inactive, RAISED);
        // Check boxes and slider tracks, a step brighter than buttons so they stand out.
        v.widgets.inactive.bg_fill = HOVER;
        look(&mut v.widgets.hovered, HOVER);
        look(&mut v.widgets.active, HOVER);
        look(&mut v.widgets.open, HOVER);
        v.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT);
    });
}

/// Pixels with see-through parts, as window icons need them.
pub fn straight(pm: &Pixmap) -> Vec<u8> {
    pm.pixels()
        .iter()
        .flat_map(|p| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect()
}

pub fn to_image(pm: &Pixmap) -> ColorImage {
    let pixels = pm.pixels().iter().map(|p| Color32::from_rgba_premultiplied(p.red(), p.green(), p.blue(), p.alpha())).collect();
    ColorImage::new([pm.width() as usize, pm.height() as usize], pixels)
}

/// Draws one of the signs in `icon` centred on `c`.
pub fn paint_icon(p: &Painter, c: Pos2, sign: &str, size: f32, color: Color32) {
    match sign {
        icon::MUSIC => {
            let u = size / 24.0;
            let at = |x: f32, y: f32| c + vec2(x - 12.0, y - 12.0) * u;
            for x in [6.4, 17.2] {
                let y = if x < 10.0 { 19.0 } else { 17.0 };
                p.add(Shape::Ellipse(epaint::EllipseShape::filled(at(x, y), vec2(3.4, 2.9) * u, color)));
            }
            let stem = Stroke::new(1.9 * u, color);
            p.line_segment([at(8.9, 19.0), at(8.9, 4.6)], stem);
            p.line_segment([at(19.7, 17.0), at(19.7, 2.6)], stem);
            p.add(Shape::convex_polygon(vec![at(7.95, 4.4), at(20.65, 2.2), at(20.65, 6.6), at(7.95, 8.8)], color, Stroke::NONE));
        }
        icon::START | icon::END => {
            p.text(c + vec2(0.0, size * 0.06), Align2::CENTER_CENTER, sign, FontId::new(size * 1.05, FontFamily::Name("Poppins Bold".into())), color);
        }
        _ => {
            p.text(c, Align2::CENTER_CENTER, sign, icons(size), color);
        }
    }
}

/// A flat icon. Greyed out, it still explains itself but does nothing.
pub fn icon_button(ui: &mut Ui, sign: &str, size: f32, on: bool, tip: &str) -> bool {
    let (rect, r) = ui.allocate_exact_size(vec2(size * 1.75, size * 1.6), Sense::click());
    r.widget_info(|| WidgetInfo::labeled(Role::Button, on, tip));
    let color = match (on, r.hovered()) {
        (false, _) => OFF,
        (true, true) => ACCENT,
        (true, false) => TEXT,
    };
    paint_icon(ui.painter(), rect.center(), sign, size, color);
    r.on_hover_text(tip).clicked() && on
}

pub fn primary(ui: &mut Ui, text: &str) -> Response {
    ui.add(Button::new(RichText::new(text).color(ON_ACCENT)).fill(ACCENT))
}

pub fn wide_primary(ui: &mut Ui, text: &str) -> Response {
    let size = vec2(ui.available_width(), 40.0);
    ui.add_sized(size, Button::new(RichText::new(text).size(16.0).color(ON_ACCENT)).fill(ACCENT))
}

/// A cyan line of text with a white sign before it, as in "Choose video from:".
pub fn choice(ui: &mut Ui, sign: &str, text: &str) -> bool {
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::click());
    r.widget_info(|| WidgetInfo::labeled(Role::Button, true, text));
    if r.hovered() {
        ui.painter().rect_filled(rect, 4.0, RAISED);
    }
    paint_icon(ui.painter(), rect.left_center() + vec2(30.0, 0.0), sign, 26.0, TEXT);
    ui.painter().text(rect.left_center() + vec2(64.0, 0.0), Align2::LEFT_CENTER, text, FontId::proportional(17.0), ACCENT);
    r.clicked()
}

pub fn note(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(13.5).color(MUTED));
}

pub fn section(ui: &mut Ui, text: &str) {
    ui.add_space(10.0);
    ui.label(RichText::new(text).size(17.0));
}

pub fn chip(ui: &mut Ui, on: bool, text: &str) -> Response {
    let (fill, color) = if on { (ACCENT, ON_ACCENT) } else { (RAISED, TEXT) };
    ui.add(Button::new(RichText::new(text).color(color)).fill(fill))
}

pub fn chips<T: Copy + PartialEq>(ui: &mut Ui, value: &mut T, all: &[T], label: fn(T) -> &'static str) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        for v in all {
            if chip(ui, *value == *v, label(*v)).clicked() {
                *value = *v;
            }
        }
    });
}

/// A label on the left and its control in a steady column on the right.
pub fn row<R>(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(96.0, 30.0), Sense::hover());
        ui.painter().text(rect.left_center(), Align2::LEFT_CENTER, label, FontId::proportional(14.5), MUTED);
        add(ui)
    })
    .inner
}

pub fn percent(ui: &mut Ui, label: &str, value: &mut f32, range: std::ops::RangeInclusive<f32>) {
    row(ui, label, |ui| {
        ui.add(
            Slider::new(value, range)
                .custom_formatter(|v, _| format!("{:.0}%", v * 100.0))
                .custom_parser(|s| s.trim_end_matches('%').trim().parse::<f64>().ok().map(|v| v / 100.0)),
        )
    });
}

pub fn dialog(name: &str) -> Modal {
    let frame = Frame::new().fill(PANEL).corner_radius(4).inner_margin(24);
    Modal::new(Id::unique(name)).frame(frame).backdrop_color(Color32::from_black_alpha(160))
}
