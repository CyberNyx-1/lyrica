//! The five panels beside the preview: song, lyrics, looks, text and scene.

use eframe::egui::{Align, *};

use crate::app::{App, Panel, Picked};
use crate::lyrics::format_time;
use crate::model::{self, *};
use crate::render::BUILT_IN_FONTS;
use crate::theme::*;
use crate::timeline::SHORTEST;

pub fn show(app: &mut App, ui: &mut Ui) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for panel in Panel::ALL {
            let on = app.panel == Some(panel);
            let text = RichText::new(panel.label()).size(15.0).color(if on { TEXT } else { MUTED });
            let r = ui.add(Button::new(text).fill(if on { RAISED } else { Color32::TRANSPARENT }));
            if on {
                let y = r.rect.bottom() + 3.0;
                ui.painter().hline(r.rect.x_range().shrink(10.0), y, Stroke::new(2.0_f32, ACCENT));
            }
            if r.clicked() {
                app.panel = Some(panel);
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if icon_button(ui, icon::CLOSE, 20.0, true, "Close") {
                app.panel = None;
            }
        });
    });
    ui.add_space(8.0);
    let Some(panel) = app.panel else { return };
    match panel {
        Panel::Lyrics => lyrics(app, ui),
        other => {
            ScrollArea::vertical().id_salt(other.label()).auto_shrink([false, false]).show(ui, |ui| {
                // Room for the scroll bar beside the controls.
                ui.set_max_width(ui.available_width() - 10.0);
                match other {
                    Panel::Song => song(app, ui),
                    Panel::Looks => looks(app, ui),
                    Panel::Text => text(app, ui),
                    _ => scene(app, ui),
                }
                ui.add_space(20.0);
            });
        }
    }
}

fn song(app: &mut App, ui: &mut Ui) {
    if app.loading_song() {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label("Reading the song…");
        });
    } else if wide_primary(ui, "Choose a song").clicked() {
        app.pick_song();
    }
    let name = match &app.project.song {
        Some(p) if p != SAMPLE => std::path::Path::new(p).file_name().unwrap_or_default().to_string_lossy().to_string(),
        _ => "Sample tune, made for Lyrica".into(),
    };
    note(ui, &format!("Now using: {name} ({})", &format_time(app.song.duration())[..5]));
    note(ui, "MP3, M4A, WAV, FLAC and OGG all work. You can also drop a file on the window.");
    if app.player.speaker_missing() {
        note(ui, "No speaker was found, so the preview plays without sound. Your video will still have it.");
    }

    section(ui, "Title");
    let field = |ui: &mut Ui, label: &str, v: &mut String| {
        row(ui, label, |ui| ui.add(TextEdit::singleline(v).desired_width(f32::INFINITY).margin(vec2(10.0, 7.0))));
    };
    field(ui, "Song title", &mut app.project.title);
    field(ui, "Artist", &mut app.project.artist);
    field(ui, "Album", &mut app.project.album);
    ui.checkbox(&mut app.project.show_title, "Show them before the first line");

    section(ui, "Length");
    let duration = app.song.duration();
    let mut part = app.project.clip.is_some();
    ui.horizontal(|ui| {
        if chip(ui, !part, "Whole song").clicked() {
            app.project.clip = None;
        }
        if chip(ui, part, "Part of it").clicked() && !part {
            let from = app.player.pos().min((duration - 5.0).max(0.0));
            app.project.clip = Some((from, (from + 30.0).min(duration)));
            part = true;
        }
    });
    if let (true, Some((a, b))) = (part, &mut app.project.clip) {
        let pos = app.player.pos();
        time_row(ui, "Starts at", a, 0.0, (*b - 0.5).max(0.0), pos);
        time_row(ui, "Ends at", b, *a + 0.5, duration, pos);
        note(ui, &format!("Your video will be {:.1} seconds long.", *b - *a));
    }
    section(ui, "Shape");
    chips(ui, &mut app.project.ratio, Ratio::ALL, Ratio::label);
    note(ui, app.project.ratio.hint());
}

fn time_row(ui: &mut Ui, label: &str, v: &mut f32, low: f32, high: f32, now: f32) {
    row(ui, label, |ui| {
        ui.add(
            DragValue::new(v)
                .range(low..=high.max(low))
                .speed(0.03)
                .custom_formatter(|v, _| format_time(v as f32))
                .custom_parser(|s| crate::lyrics::parse_time(s).map(f64::from)),
        );
        if ui.button("Use playhead").clicked() {
            *v = now.clamp(low, high.max(low));
        }
    });
}

fn lyrics(app: &mut App, ui: &mut Ui) {
    if app.tapping.is_some() {
        tapping(app, ui);
        return;
    }
    ui.horizontal(|ui| {
        if primary(ui, "Paste lyrics").clicked() {
            app.paste = Some(String::new());
        }
        if ui.button("Open file").on_hover_text("Text, LRC or SRT").clicked() {
            app.pick_lyrics();
        }
        let has = !app.project.lines.is_empty();
        if ui.add_enabled(has, Button::new("Save file")).on_hover_text("Save the lyrics with their times (LRC)").clicked() {
            app.save_lyrics();
        }
    });
    app.lyrics_search_row(ui);
    if app.project.lines.is_empty() {
        ui.add_space(30.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("No lyrics yet").size(16.0));
            note(ui, "Search for the words or paste them. Without times, tap along to the song to set them.");
            if ui.button("Write the first line").clicked() {
                app.add_line();
            }
        });
        return;
    }
    ui.horizontal(|ui| {
        if ui.button("Tap to time").on_hover_text("Play the song and press Space as each line starts").clicked() {
            app.start_tapping();
        }
        if ui.button("Add line at playhead").clicked() {
            app.add_line();
        }
    });

    if let Some(i) = app.picked_line() {
        let pos = app.player.pos();
        let low = if i > 0 { app.project.lines[i - 1].end } else { 0.0 };
        let high = app.project.lines.get(i + 1).map_or(app.song.duration(), |n| n.start);
        let l = &mut app.project.lines[i];
        Frame::new().fill(GROUND).corner_radius(10).inner_margin(Margin::symmetric(12, 8)).show(ui, |ui| {
            time_row(ui, "Line starts", &mut l.start, low, l.end - SHORTEST, pos);
            time_row(ui, "Line ends", &mut l.end, l.start + SHORTEST, high, pos);
        });
    }

    let now = app.project.line_at(app.player.pos());
    let scroll = std::mem::take(&mut app.scroll_to_line);
    let mut remove = None;
    ScrollArea::vertical().id_salt("lines").auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        for (i, l) in app.project.lines.iter_mut().enumerate() {
            let on = app.picked == Some(Picked::Line(i));
            let fill = if on { RAISED } else { Color32::TRANSPARENT };
            let row = Frame::new().fill(fill).corner_radius(8).inner_margin(Margin::symmetric(6, 2)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    let color = if now == Some(i) { ACCENT } else { MUTED };
                    let time = ui
                        .add(Button::new(RichText::new(format_time(l.start)).monospace().color(color)).frame(false))
                        .on_hover_text("Go to this line");
                    if time.clicked() {
                        app.player.seek(l.start + 0.01);
                        app.picked = Some(Picked::Line(i));
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(8.0);
                        let (r, del) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
                        del.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Remove line"));
                        let c = if del.hovered() { ACCENT } else { MUTED };
                        let r = r.shrink(8.0);
                        ui.painter().line_segment([r.left_top(), r.right_bottom()], Stroke::new(1.6_f32, c));
                        ui.painter().line_segment([r.right_top(), r.left_bottom()], Stroke::new(1.6_f32, c));
                        if del.on_hover_text("Remove line").clicked() {
                            remove = Some(i);
                        }
                        let edit = TextEdit::multiline(&mut l.text).desired_rows(1).desired_width(f32::INFINITY).frame(Frame::NONE).margin(vec2(4.0, 6.0));
                        let r = ui.add(edit);
                        if r.gained_focus() {
                            app.picked = Some(Picked::Line(i));
                            if !app.player.playing() {
                                app.player.seek(l.start + 0.01);
                            }
                        }
                        if app.focus_line == Some(i) {
                            app.focus_line = None;
                            r.request_focus();
                        }
                    });
                });
            });
            if on && scroll {
                row.response.scroll_to_me(Some(Align::Center));
            }
        }
        ui.add_space(12.0);
    });
    if let Some(i) = remove {
        app.project.lines.remove(i);
        app.picked = None;
    }
}

fn tapping(app: &mut App, ui: &mut Ui) {
    let next = app.tapping.unwrap_or(0);
    let total = app.project.lines.len();
    ui.label(RichText::new("Timing the lines").size(16.0));
    note(ui, "Press Space, or the button, the moment each line starts. Press E when a line ends and the singer pauses.");
    ui.add_space(6.0);
    Frame::new().fill(GROUND).corner_radius(12).inner_margin(16).show(ui, |ui| {
        ui.set_width(ui.available_width());
        if next > 0 {
            ui.label(RichText::new(&app.project.lines[next - 1].text).color(MUTED));
        }
        match app.project.lines.get(next) {
            Some(l) => ui.label(RichText::new(&l.text).size(20.0)),
            None => ui.label(RichText::new("That was the last line.").size(20.0)),
        };
        if let Some(l) = app.project.lines.get(next + 1) {
            ui.label(RichText::new(&l.text).color(MUTED));
        }
    });
    note(ui, &format!("{next} of {total} lines timed"));
    ui.add(ProgressBar::new(next as f32 / total.max(1) as f32).fill(ACCENT).desired_height(6.0));
    ui.add_space(6.0);
    if wide_primary(ui, "This line starts now").clicked() {
        app.tap();
    }
    ui.horizontal(|ui| {
        if ui.button("Line ends now").clicked() {
            app.tap_end();
        }
        if ui.button("Done").clicked() {
            app.tapping = None;
        }
    });
}

fn looks(app: &mut App, ui: &mut Ui) {
    note(ui, "Pick a look, then change anything you like under Text and Scene. Every look is free.");
    let gap = 10.0;
    let w = ((ui.available_width() - gap) / 2.0).floor();
    let mut pick = None;
    Grid::new("looks").spacing([gap, 10.0]).show(ui, |ui| {
        for (i, (style, thumb)) in app.looks.iter().enumerate() {
            let on = app.project.style.template == style.template;
            let (rect, r) = ui.allocate_exact_size(vec2(w, w * 0.62 + 24.0), Sense::click());
            r.widget_info(|| WidgetInfo::selected(Role::Button, true, on, &style.template));
            let pic = Rect::from_min_size(rect.min, vec2(w, w * 0.62));
            Image::new((thumb.id(), pic.size())).corner_radius(10).paint_at(ui, pic);
            if on || r.hovered() {
                let c = if on { ACCENT } else { MUTED };
                ui.painter().rect_stroke(pic, 10.0, Stroke::new(2.0_f32, c), StrokeKind::Inside);
            }
            let at = pos2(rect.left() + 4.0, pic.bottom() + 4.0);
            ui.painter().text(at, Align2::LEFT_TOP, &style.template, FontId::proportional(12.5), if on { TEXT } else { MUTED });
            if r.clicked() {
                pick = Some(i);
            }
            if i % 2 == 1 {
                ui.end_row();
            }
        }
    });
    if let Some(i) = pick {
        app.use_look(i);
    }
}

fn text(app: &mut App, ui: &mut Ui) {
    let s = &mut app.project.style;
    section(ui, "Font");
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        for (name, _) in BUILT_IN_FONTS {
            let on = s.font == *name;
            let (fill, color) = if on { (ACCENT, ON_ACCENT) } else { (RAISED, TEXT) };
            let label = RichText::new(*name).font(FontId::new(15.0, FontFamily::Name((*name).into()))).color(color);
            if ui.add(Button::new(label).fill(fill).min_size(vec2(0.0, 34.0))).clicked() {
                s.font = name.to_string();
            }
        }
    });
    let own = !BUILT_IN_FONTS.iter().any(|(n, _)| *n == s.font);
    ui.horizontal(|ui| {
        if ui.button("Use my own font").clicked() {
            if let Some(f) = rfd::FileDialog::new().add_filter("Fonts", &["ttf", "otf"]).pick_file() {
                let f = f.to_string_lossy().to_string();
                if app.renderer.font_works(&f) {
                    s.font = f;
                } else {
                    app.notice = Some(("That font file couldn't be read.".into(), 5.0));
                }
            }
        }
        if own {
            note(ui, &std::path::Path::new(&s.font).file_stem().unwrap_or_default().to_string_lossy());
        }
    });
    percent(ui, "Size", &mut s.size, 0.04..=0.3);
    row(ui, "Row spacing", |ui| ui.add(Slider::new(&mut s.row_gap, 0.9..=2.0).fixed_decimals(2)));
    row(ui, "Letters", |ui| {
        ui.checkbox(&mut s.italic, "Italic");
        ui.checkbox(&mut s.upper, "ALL CAPITALS");
    });

    section(ui, "Color");
    row(ui, "Words", |ui| ui.color_edit_button_srgb(&mut s.color));
    row(ui, "Highlight", |ui| {
        ui.color_edit_button_srgb(&mut s.accent)
    });
    note(ui, "The highlight also colors the glow and the music bars.");

    section(ui, "Movement");
    chips(ui, &mut s.anim, Anim::ALL, Anim::label);
    row(ui, "Speed", |ui| {
        ui.add(Slider::new(&mut s.anim_secs, 0.1..=1.5).custom_formatter(|v, _| format!("{v:.2} s")))
    });
    ui.checkbox(&mut s.show_next, "Show the next line underneath");

    section(ui, "Effect");
    chips(ui, &mut s.fx, TextFx::ALL, TextFx::label);

    section(ui, "Position");
    chips(ui, &mut s.align, model::Align::ALL, model::Align::label);
    percent(ui, "Height", &mut s.vpos, 0.0..=1.0);
}

fn scene(app: &mut App, ui: &mut Ui) {
    section(ui, "Pictures and clips");
    if let Some(i) = app.picked_media() {
        let m = &app.project.media[i];
        let name = std::path::Path::new(&m.path).file_name().unwrap_or_default().to_string_lossy().to_string();
        let mut remove = false;
        ui.horizontal(|ui| {
            remove = ui.button("Remove").clicked();
            ui.add(Label::new(RichText::new(name).color(MUTED)).truncate());
        });
        if remove {
            app.remove_picked();
        }
    } else {
        note(ui, "Add them with the signs at the top. Click one on its track to remove it.");
    }
    let s = &mut app.project.style;
    ui.horizontal(|ui| {
        if chip(ui, !s.picture_fit, "Fill the frame").clicked() {
            s.picture_fit = false;
        }
        if chip(ui, s.picture_fit, "Show it whole").clicked() {
            s.picture_fit = true;
        }
    });
    percent(ui, "Darken", &mut s.picture_dim, 0.0..=0.9);
    ui.checkbox(&mut s.picture_zoom, "Slowly zoom into pictures");

    section(ui, "Behind the pictures");
    chips(ui, &mut s.bg, BgKind::ALL, BgKind::label);
    if s.bg == BgKind::Solid {
        row(ui, "Color", |ui| ui.color_edit_button_srgb(&mut s.bg1));
    } else {
        row(ui, "Colors", |ui| {
            ui.color_edit_button_srgb(&mut s.bg1);
            ui.color_edit_button_srgb(&mut s.bg2);
            if ui.button("Swap").clicked() {
                std::mem::swap(&mut s.bg1, &mut s.bg2);
            }
        });
        row(ui, "Direction", |ui| ui.add(Slider::new(&mut s.bg_angle, 0.0..=360.0).suffix("°").fixed_decimals(0)));
    }

    section(ui, "In the air");
    chips(ui, &mut s.motion, Motion::ALL, Motion::label);
    if s.motion != Motion::None {
        percent(ui, "Amount", &mut s.motion_amount, 0.05..=1.0);
    }
    section(ui, "Music bars");
    chips(ui, &mut s.viz, Viz::ALL, Viz::label);
    note(ui, "They move with the song.");
}
