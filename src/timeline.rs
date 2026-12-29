//! Below the preview: the strip of tools, then the picture, lyrics and song tracks.

use eframe::egui::*;

use crate::app::{App, Panel, Picked};
use crate::audio::PEAKS_PER_SEC;
use crate::lyrics::format_time;
use crate::theme::*;

/// The shortest a line or picture can be made, in seconds.
pub const SHORTEST: f32 = 0.2;
pub const TOOLS: f32 = 56.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Grab {
    Body(usize, f32),
    Start(usize),
    End(usize),
}

impl Grab {
    pub fn index(self) -> usize {
        match self {
            Grab::Body(i, _) | Grab::Start(i) | Grab::End(i) => i,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Drag {
    Scrub,
    Media(Grab),
    Line(Grab),
}

pub struct Timeline {
    /// Points per second, and the second at the left edge.
    pub zoom: f32,
    pub left: f32,
    drag: Option<Drag>,
    /// The times as they were when the drag began, so dragging back undoes it.
    before: Vec<(f32, f32)>,
}

impl Default for Timeline {
    fn default() -> Self {
        Timeline { zoom: 38.0, left: 0.0, drag: None, before: vec![] }
    }
}

/// Move or stretch one item. A neighbour in the way gets shorter, never lost.
pub fn drag_span(before: &[(f32, f32)], grab: Grab, t: f32, duration: f32) -> Vec<(f32, f32)> {
    let mut spans = before.to_vec();
    let i = grab.index();
    let low = if i > 0 { before[i - 1].0 + SHORTEST } else { 0.0 };
    let high = before.get(i + 1).map_or(duration, |n| n.1 - SHORTEST).max(low + SHORTEST);
    let (mut start, mut end) = before[i];
    let len = end - start;
    match grab {
        Grab::Body(_, offset) => {
            start = (t - offset).clamp(low, (high - len).max(low));
            end = (start + len).min(high);
        }
        Grab::Start(_) => start = t.clamp(low, (end - SHORTEST).max(low)),
        Grab::End(_) => end = t.clamp((start + SHORTEST).min(high), high),
    }
    spans[i] = (start, end);
    if i > 0 {
        spans[i - 1].1 = spans[i - 1].1.min(start);
    }
    if let Some(n) = spans.get_mut(i + 1) {
        n.0 = n.0.max(end);
    }
    spans
}

pub fn tools(app: &mut App, ui: &mut Ui) {
    let rect = ui.max_rect();
    // The strip shades from light to dark, top to bottom.
    let (top, low) = (Color32::from_rgb(50, 50, 50), Color32::from_rgb(23, 23, 23));
    let mut mesh = Mesh::default();
    for (p, c) in [(rect.left_top(), top), (rect.right_top(), top), (rect.right_bottom(), low), (rect.left_bottom(), low)] {
        mesh.colored_vertex(p, c);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    ui.painter().add(mesh);

    let on = app.has_song();
    let size = 26.0;
    let step = 70.0;
    let mut bar = ui.new_child(UiBuilder::new().max_rect(Rect::from_center_size(rect.center(), vec2(step * 7.0 - 24.0, TOOLS))).layout(Layout::left_to_right(Align::Center)));
    bar.spacing_mut().item_spacing.x = step - size * 1.75;
    let ui2 = &mut bar;

    // Play with sparkles: the looks and movements.
    let (r, fx) = ui2.allocate_exact_size(vec2(size * 1.75, size * 1.6), Sense::click());
    fx.widget_info(|| WidgetInfo::labeled(Role::Button, on, "Looks and effects"));
    let color = if !on { OFF } else if fx.hovered() { ACCENT } else { TEXT };
    paint_icon(ui2.painter(), r.center() - vec2(3.0, 0.0), icon::PLAY, size + 4.0, color);
    paint_icon(ui2.painter(), r.center() + vec2(8.0, -8.0), icon::SPARKLE, size * 0.6, color);
    if fx.on_hover_text("Looks and effects").clicked() && on {
        app.toggle_panel(Panel::Looks);
    }
    if icon_button(ui2, icon::EDIT, size, on, "Edit the look of the words or picture") {
        let picture = matches!(app.picked, Some(Picked::Media(_)));
        app.toggle_panel(if picture { Panel::Scene } else { Panel::Text });
    }
    let playing = app.player.playing();
    if icon_button(ui2, if playing { icon::PAUSE } else { icon::PLAY }, size + 8.0, on, "Play or pause (Space)") {
        app.toggle_play();
    }
    if icon_button(ui2, icon::REWIND, size, on, "Back to the start (Home)") {
        let start = app.range().0;
        app.player.seek(start);
        app.timeline.left = (start - 0.5).max(0.0);
    }
    if icon_button(ui2, icon::UNDO, size, on && app.can_undo(), "Undo (Ctrl+Z). Redo with Ctrl+Y") {
        app.step_back(false);
    }
    if icon_button(ui2, icon::START, size, on, "The line starts here (press { or [)") {
        app.mark_start();
    }
    if icon_button(ui2, icon::END, size, on, "The line ends here (press } or ])") {
        app.mark_end();
    }

    if !on {
        return;
    }
    let time = format!("{} / {}", format_time(app.player.pos()), format_time(app.song.duration()));
    ui.painter().text(rect.left_center() + vec2(16.0, 0.0), Align2::LEFT_CENTER, time, FontId::monospace(13.0), TEXT);
    let side = Rect::from_min_max(pos2(rect.right() - 215.0, rect.top()), rect.right_bottom() - vec2(14.0, 0.0));
    let mut side = ui.new_child(UiBuilder::new().max_rect(side).layout(Layout::right_to_left(Align::Center)));
    side.spacing_mut().slider_width = 62.0;
    let mut v = app.player.volume();
    if side.add(Slider::new(&mut v, 0.0..=1.0).show_value(false)).on_hover_text("Volume").changed() {
        app.player.set_volume(v);
    }
    note(&mut side, "Vol");
    let old = app.timeline.zoom;
    side.add(Slider::new(&mut app.timeline.zoom, 2.0..=260.0).logarithmic(true).show_value(false)).on_hover_text("Zoom the tracks");
    if app.timeline.zoom != old {
        // Zooming keeps the playhead where it is on screen.
        let pos = app.player.pos();
        app.timeline.left = pos - (pos - app.timeline.left) * old / app.timeline.zoom;
    }
    note(&mut side, "Zoom");
}

pub fn tracks(app: &mut App, ui: &mut Ui) {
    let rect = ui.max_rect();
    let response = ui.allocate_rect(rect, Sense::click_and_drag());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 0.0, GROUND);
    let ruler = if app.has_song() { 18.0 } else { 0.0 };
    let tall = (rect.height() - ruler) / 3.0;
    let track = |i: usize| Rect::from_min_size(rect.min + vec2(0.0, ruler + tall * i as f32), vec2(rect.width(), tall));
    let (media, words, sound) = (track(0), track(1), track(2));
    for i in 0..3 {
        p.hline(rect.x_range(), track(i).top(), Stroke::new(if i == 0 { 1.0_f32 } else { 2.0 }, LINE));
    }
    let faint = Color32::from_rgb(57, 57, 57);
    if app.project.media.is_empty() {
        paint_icon(&p, media.center(), icon::PICTURES, 34.0, faint);
    }
    if app.project.lines.is_empty() {
        paint_icon(&p, words.center(), icon::LYRICS, 34.0, faint);
    }
    if !app.has_song() {
        paint_icon(&p, sound.center(), icon::MUSIC, 34.0, faint);
        return;
    }

    let duration = app.song.duration();
    let view = &mut app.timeline;
    if response.hovered() {
        let (scroll, zoom) = ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta()));
        if zoom != 1.0 {
            let mouse = response.hover_pos().map_or(0.0, |m| m.x - rect.left());
            let at = view.left + mouse / view.zoom;
            view.zoom = (view.zoom * zoom).clamp(2.0, 260.0);
            view.left = at - mouse / view.zoom;
        } else {
            view.left -= (scroll.x + scroll.y) / view.zoom;
        }
    }
    let shown = rect.width() / view.zoom;
    let pos = app.player.pos();
    if app.player.playing() && (pos > view.left + shown * 0.9 || pos < view.left) {
        view.left = pos - shown * 0.1;
    }
    view.left = view.left.clamp(0.0, (duration - shown * 0.8).max(0.0));

    let (zoom, left) = (view.zoom, view.left);
    let x = |t: f32| rect.left() + (t - left) * zoom;
    let time = |px: f32| (left + (px - rect.left()) / zoom).clamp(0.0, duration);

    // Time marks, spaced so their labels never touch.
    let step = [0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0].into_iter().find(|s| s * zoom > 64.0).unwrap_or(300.0);
    let mut t = (left / step).floor() * step;
    while t <= (left + shown).min(duration) {
        p.vline(x(t), rect.top()..=rect.top() + ruler, Stroke::new(1.0_f32, RAISED));
        let (m, s) = ((t / 60.0) as u32, t % 60.0);
        let label = if step < 1.0 { format!("{m}:{s:04.1}") } else { format!("{m}:{s:02.0}") };
        p.text(pos2(x(t) + 4.0, rect.top() + 2.0), Align2::LEFT_TOP, label, FontId::proportional(11.0), MUTED);
        t += step;
    }

    // Pictures and clips, tiled with a small view of each.
    for i in 0..app.project.media.len() {
        let m = &app.project.media[i];
        let r = Rect::from_x_y_ranges(x(m.start) + 1.0..=(x(m.end) - 1.0).max(x(m.start) + 3.0), media.y_range()).shrink2(vec2(0.0, 6.0));
        if r.right() < rect.left() || r.left() > rect.right() {
            continue;
        }
        p.rect_filled(r, 4.0, CARD);
        let inner = p.with_clip_rect(r.intersect(rect));
        match app.thumbs.get(ui.ctx(), &m.path) {
            Some((Some(tex), _)) => {
                let w = r.height() * 16.0 / 9.0;
                let mut at = r.left();
                while at < r.right() {
                    if at + w > rect.left() && at < rect.right() {
                        let to = Rect::from_min_size(pos2(at, r.top()), vec2(w, r.height()));
                        inner.image(tex.id(), to, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                    }
                    at += w;
                }
            }
            Some((None, _)) => {
                inner.text(r.left_center() + vec2(8.0, 0.0), Align2::LEFT_CENTER, "This file is missing or can't be read", FontId::proportional(13.0), OLIVE);
            }
            None => {}
        }
        if app.picked == Some(Picked::Media(i)) {
            p.rect_stroke(r, 4.0, Stroke::new(2.0_f32, ACCENT), StrokeKind::Inside);
        }
    }

    // The lines.
    let now = app.project.line_at(pos);
    for (i, l) in app.project.lines.iter().enumerate() {
        let r = Rect::from_x_y_ranges(x(l.start) + 1.0..=(x(l.end) - 1.0).max(x(l.start) + 3.0), words.y_range()).shrink2(vec2(0.0, 6.0));
        if r.right() < rect.left() || r.left() > rect.right() {
            continue;
        }
        p.rect_filled(r, 4.0, if now == Some(i) { Color32::from_rgb(16, 92, 106) } else { RAISED });
        if app.picked == Some(Picked::Line(i)) {
            p.rect_stroke(r, 4.0, Stroke::new(2.0_f32, ACCENT), StrokeKind::Inside);
        }
        let inner = p.with_clip_rect(r.shrink2(vec2(5.0, 0.0)).intersect(rect));
        inner.text(pos2(r.left() + 8.0, r.center().y), Align2::LEFT_CENTER, &l.text, FontId::proportional(13.5), TEXT);
    }

    // The song's loudness.
    let mut px = rect.left();
    while px < rect.right() {
        let (a, b) = (left + (px - rect.left()) / zoom, left + (px + 3.0 - rect.left()) / zoom);
        let from = (a * PEAKS_PER_SEC) as usize;
        let to = ((b * PEAKS_PER_SEC) as usize).max(from + 1);
        if let Some(part) = app.song.peaks.get(from..to.min(app.song.peaks.len())).filter(|s| !s.is_empty()) {
            let v = part.iter().cloned().fold(0.0, f32::max) * (sound.height() - 14.0);
            let c = if a < pos { ACCENT.gamma_multiply(0.8) } else { Color32::from_rgb(110, 110, 110) };
            p.rect_filled(Rect::from_center_size(pos2(px + 1.0, sound.center().y), vec2(2.0, v.max(1.5))), 1.0, c);
        }
        px += 3.0;
    }

    // Outside the chosen part of the song.
    if app.project.clip.is_some() {
        let (a, b) = app.project.range(duration);
        for r in [rect.left()..=x(a), x(b)..=rect.right()] {
            if r.start() < r.end() {
                p.rect_filled(Rect::from_x_y_ranges(r, rect.y_range()), 0.0, Color32::from_black_alpha(150));
            }
        }
    }
    p.vline(x(pos), rect.y_range(), Stroke::new(2.0_f32, TEXT));
    p.circle_filled(pos2(x(pos), rect.top() + 5.0), 5.0, TEXT);

    let spans = |of: Rect| -> Vec<(f32, f32)> {
        if of == media {
            app.project.media.iter().map(|m| (m.start, m.end)).collect()
        } else {
            app.project.lines.iter().map(|l| (l.start, l.end)).collect()
        }
    };
    let (media_spans, line_spans) = (spans(media), spans(words));
    let picked = app.picked;
    let hit = |m: Pos2| -> Drag {
        let find = |list: &[(f32, f32)], first: Option<usize>| -> Option<Grab> {
            // The chosen item's edges win where two items touch.
            for i in first.into_iter().chain((0..list.len()).rev()) {
                let Some(&(a, b)) = list.get(i) else { continue };
                let (l, r) = (x(a), x(b));
                let reach = 7.0f32.min((r - l) / 4.0);
                if m.x < l || m.x > r {
                    continue;
                }
                return Some(match m.x {
                    v if v <= l + reach => Grab::Start(i),
                    v if v >= r - reach => Grab::End(i),
                    _ => Grab::Body(i, time(m.x) - a),
                });
            }
            None
        };
        if media.contains(m) {
            let first = if let Some(Picked::Media(i)) = picked { Some(i) } else { None };
            return find(&media_spans, first).map_or(Drag::Scrub, Drag::Media);
        }
        if words.contains(m) {
            let first = if let Some(Picked::Line(i)) = picked { Some(i) } else { None };
            return find(&line_spans, first).map_or(Drag::Scrub, Drag::Line);
        }
        Drag::Scrub
    };
    let cursor = response.hover_pos().map(|m| match app.timeline.drag.unwrap_or_else(|| hit(m)) {
        Drag::Scrub => CursorIcon::Default,
        Drag::Media(Grab::Body(..)) | Drag::Line(Grab::Body(..)) => {
            if app.timeline.drag.is_some() { CursorIcon::Grabbing } else { CursorIcon::Grab }
        }
        _ => CursorIcon::ResizeHorizontal,
    });

    let pressed = ui.input(|i| i.pointer.press_origin()).or(response.interact_pointer_pos());
    if let (true, Some(m)) = (response.drag_started() || response.clicked(), pressed) {
        let what = hit(m);
        app.picked = match what {
            Drag::Scrub => app.picked,
            Drag::Media(g) => Some(Picked::Media(g.index())),
            Drag::Line(g) => {
                app.scroll_to_line = true;
                Some(Picked::Line(g.index()))
            }
        };
        if response.drag_started() {
            app.timeline.before = if matches!(what, Drag::Media(_)) { media_spans } else { line_spans };
            app.timeline.drag = Some(what);
        } else {
            let to = match what {
                Drag::Line(g) => app.project.lines[g.index()].start + 0.01,
                _ => time(m.x),
            };
            app.player.seek(to);
        }
    }
    if let (Some(what), Some(m)) = (app.timeline.drag, response.interact_pointer_pos()) {
        match what {
            Drag::Scrub => app.player.seek(time(m.x)),
            _ if !response.dragged() => {}
            Drag::Media(g) => {
                for (m, s) in app.project.media.iter_mut().zip(drag_span(&app.timeline.before, g, time(m.x), duration)) {
                    (m.start, m.end) = s;
                }
            }
            Drag::Line(g) => {
                for (l, s) in app.project.lines.iter_mut().zip(drag_span(&app.timeline.before, g, time(m.x), duration)) {
                    (l.start, l.end) = s;
                }
            }
        }
    }
    if response.drag_stopped() {
        app.timeline.drag = None;
    }
    if let Some(c) = cursor {
        ui.ctx().set_cursor_icon(c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPANS: [(f32, f32); 3] = [(1.0, 3.0), (3.0, 5.0), (6.0, 8.0)];

    #[test]
    fn dragging_never_overlaps_or_loses_anything() {
        for i in 0..3 {
            for grab in [Grab::Body(i, 0.5), Grab::Start(i), Grab::End(i)] {
                for t in [0.0, 1.1, 2.9, 4.0, 5.5, 7.9, 10.0] {
                    let s = drag_span(&SPANS, grab, t, 10.0);
                    for (k, a) in s.iter().enumerate() {
                        assert!(a.0 >= 0.0 && a.1 <= 10.001 && a.1 - a.0 > 0.19, "{grab:?} {t} {s:?}");
                        assert!(s.get(k + 1).map_or(true, |b| a.1 <= b.0 + 0.001), "{grab:?} {t} {s:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn moving_keeps_the_length_when_there_is_room() {
        let s = drag_span(&SPANS, Grab::Body(1, 0.0), 3.5, 10.0);
        assert_eq!((s[0], s[1]), ((1.0, 3.0), (3.5, 5.5)));
    }
}
