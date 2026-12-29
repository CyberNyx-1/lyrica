//! The menu, and the pages it leads to: My projects, My videos, Copy projects and Help.

use std::path::{Path, PathBuf};
use std::sync::mpsc::channel;

use eframe::egui::*;

use crate::app::{play_file, show_in_folder, App, Page};
use crate::library::{date_text, length_text, safe_name, size_text, unused, Entry};
use crate::theme::*;

pub fn menu(app: &mut App, ctx: &Context) {
    if !app.menu_open {
        return;
    }
    let screen = ctx.content_rect();
    let width = 340.0;
    Area::new(Id::unique("menu")).order(Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
        let shade = ui.allocate_rect(screen, Sense::click());
        ui.painter().rect_filled(screen, 0.0, Color32::from_black_alpha(155));
        let side = Rect::from_min_size(screen.min, vec2(width, screen.height()));
        ui.painter().rect_filled(side, 0.0, GROUND);
        if shade.clicked() && shade.interact_pointer_pos().is_some_and(|p| !side.contains(p)) {
            app.menu_open = false;
        }
        let mut ui = ui.new_child(UiBuilder::new().max_rect(side.shrink2(vec2(0.0, 12.0))));
        ui.spacing_mut().item_spacing.y = 0.0;
        let item = |ui: &mut Ui, sign: &str, text: &str, on: bool| -> bool {
            let (r, click) = ui.allocate_exact_size(vec2(width, 58.0), Sense::click());
            click.widget_info(|| WidgetInfo::labeled(Role::Button, on, text));
            if click.hovered() && on {
                ui.painter().rect_filled(r, 0.0, CARD);
            }
            let color = if on { TEXT } else { OFF };
            paint_icon(ui.painter(), r.left_center() + vec2(36.0, 0.0), sign, 28.0, color);
            ui.painter().text(r.left_center() + vec2(86.0, 0.0), Align2::LEFT_CENTER, text, FontId::proportional(18.0), color);
            click.clicked() && on
        };
        let gap = |ui: &mut Ui| {
            let (r, _) = ui.allocate_exact_size(vec2(width, 21.0), Sense::hover());
            ui.painter().hline(r.x_range(), r.center().y, Stroke::new(1.5_f32, RAISED));
        };
        if item(&mut ui, icon::WRENCH, "My projects", true) {
            app.go_to(Page::Projects);
        }
        if item(&mut ui, icon::VIDEOS, "My videos", true) {
            app.go_to(Page::Videos);
        }
        gap(&mut ui);
        if item(&mut ui, icon::ADD, "New project", true) {
            app.menu_open = false;
            app.new_project();
        }
        if item(&mut ui, icon::SAVE, "Save project", app.has_song()) {
            app.menu_open = false;
            app.save();
        }
        gap(&mut ui);
        if item(&mut ui, icon::BACKUP, "Copy projects", true) {
            app.go_to(Page::Backup);
        }
        if item(&mut ui, icon::HELP, "Help", true) {
            app.go_to(Page::Help);
        }
    });
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let title = match app.page {
        Page::Projects => "My projects",
        Page::Videos => "My videos",
        Page::Backup => "Copy projects",
        _ => "Help",
    };
    let listed = matches!(app.page, Page::Projects | Page::Videos);
    ui.horizontal(|ui| {
        ui.set_height(56.0);
        if icon_button(ui, icon::BACK, 28.0, true, "Back") {
            app.go_to(Page::Editor);
        }
        ui.label(RichText::new(title).size(25.0));
        if listed {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| list_tools(app, ui));
        }
    });
    match app.page {
        Page::Projects | Page::Videos => list(app, ui),
        Page::Backup => backup(app, ui),
        _ => help(ui),
    }
    questions(app, ui.ctx());
}

fn list_tools(app: &mut App, ui: &mut Ui) {
    let lists = &mut app.lists;
    let any = !lists.entries.is_empty();
    if icon_button(ui, icon::SELECT, 28.0, any, "Select all") {
        lists.checked = if lists.checked.len() == lists.entries.len() { Default::default() } else { lists.entries.iter().map(|e| e.path.clone()).collect() };
    }
    if icon_button(ui, icon::SEARCH, 28.0, any, "Search") {
        lists.search = if lists.search.is_some() { None } else { Some(String::new()) };
    }
    if let Some(s) = &mut lists.search {
        let r = ui.add(TextEdit::singleline(s).desired_width(220.0).hint_text("Search").margin(vec2(10.0, 7.0)));
        if s.is_empty() && !r.has_focus() && ui.memory(|m| m.focused().is_none()) {
            r.request_focus();
        }
    }
    if !lists.checked.is_empty() {
        if icon_button(ui, icon::DELETE, 26.0, true, "Delete the selected ones") {
            lists.deleting = lists.checked.iter().cloned().collect();
        }
        ui.label(RichText::new(format!("{} selected", lists.checked.len())).color(MUTED));
    }
}

fn list(app: &mut App, ui: &mut Ui) {
    let videos = app.page == Page::Videos;
    if app.lists.entries.is_empty() {
        ui.add_space(120.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new(if videos { "No videos yet" } else { "No projects yet" }).size(20.0));
            note(ui, if videos { "Videos you make are kept here." } else { "Projects you save are kept here." });
        });
        return;
    }
    let find = app.lists.search.clone().unwrap_or_default().to_lowercase();
    let entries: Vec<Entry> = app.lists.entries.iter().filter(|e| e.name.to_lowercase().contains(&find)).cloned().collect();
    if entries.is_empty() {
        note(ui, "Nothing has that name.");
    }
    ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        for e in &entries {
            card(app, ui, e, videos);
        }
    });
}

fn card(app: &mut App, ui: &mut Ui, e: &Entry, videos: bool) {
    let (r, click) = ui.allocate_exact_size(vec2(ui.available_width() - 8.0, 108.0), Sense::click());
    click.widget_info(|| WidgetInfo::labeled(Role::Button, true, &e.name));
    let checked = app.lists.checked.contains(&e.path);
    ui.painter().rect_filled(r, 4.0, if click.hovered() { RAISED } else { CARD });
    if checked {
        ui.painter().rect_stroke(r, 4.0, Stroke::new(2.0_f32, ACCENT), StrokeKind::Inside);
    }
    let text = |x: f32, y: f32, s: &str, size: f32, c: Color32| {
        let clip = ui.painter().with_clip_rect(Rect::from_min_max(r.min, pos2(r.right() - 70.0, r.bottom())));
        clip.text(r.left_top() + vec2(x, y), Align2::LEFT_CENTER, s, FontId::proportional(size), c);
    };
    if videos {
        let at = Rect::from_min_size(r.left_top() + vec2(10.0, 12.0), vec2(149.0, 84.0));
        let known = app.thumbs.get(ui.ctx(), &e.path.to_string_lossy());
        ui.painter().rect_filled(at, 0.0, GROUND);
        if let Some((tex, length)) = known {
            if let Some(tex) = tex {
                ui.painter().image(tex.id(), at, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            }
            text(178.0, 80.0, &length_text(length), 14.5, TEAL);
        }
        text(178.0, 30.0, &e.name, 19.0, TEXT);
        text(178.0, 57.0, &size_text(e.size), 14.5, OLIVE);
    } else {
        paint_icon(ui.painter(), r.left_center() + vec2(56.0, 0.0), icon::WRENCH, 72.0, Color32::from_rgb(150, 150, 150));
        text(118.0, 40.0, &e.name, 19.0, TEXT);
        text(118.0, 69.0, &size_text(e.size), 14.5, OLIVE);
    }
    ui.painter().text(r.right_bottom() - vec2(12.0, 8.0), Align2::RIGHT_BOTTOM, date_text(e.changed), FontId::proportional(14.0), Color32::from_rgb(124, 124, 124));

    let corner = Rect::from_center_size(pos2(r.right() - 32.0, r.center().y - 8.0), vec2(44.0, 44.0));
    let mut spot = ui.new_child(UiBuilder::new().max_rect(corner).layout(Layout::centered_and_justified(Direction::TopDown)));
    spot.visuals_mut().widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    let sign = RichText::new(icon::MORE).font(icons(28.0));
    spot.menu_button(sign, |ui| {
        ui.set_min_width(150.0);
        let mut done = true;
        if ui.button(if videos { "Play" } else { "Open" }).clicked() {
            open(app, &e.path, videos);
        } else if ui.button("Rename").clicked() {
            app.lists.renaming = Some((e.path.clone(), e.name.clone()));
        } else if ui.button("Show in folder").clicked() {
            show_in_folder(&e.path);
        } else if ui.button(if checked { "Unselect" } else { "Select" }).clicked() {
            toggle(app, &e.path);
        } else if ui.button("Delete").clicked() {
            app.lists.deleting = vec![e.path.clone()];
        } else {
            done = false;
        }
        if done {
            ui.close();
        }
    });
    if click.clicked() {
        // Once something is selected, clicks select more.
        if app.lists.checked.is_empty() {
            open(app, &e.path, videos);
        } else {
            toggle(app, &e.path);
        }
    }
}

fn toggle(app: &mut App, path: &Path) {
    if !app.lists.checked.remove(path) {
        app.lists.checked.insert(path.into());
    }
}

fn open(app: &mut App, path: &Path, videos: bool) {
    if videos {
        play_file(path);
    } else {
        app.open_project(path);
    }
}

fn questions(app: &mut App, ctx: &Context) {
    if let Some((path, mut name)) = app.lists.renaming.take() {
        let mut keep = true;
        let shown = dialog("rename").show(ctx, |ui| {
            ui.set_width(340.0);
            ui.heading("Rename");
            let r = ui.add(TextEdit::singleline(&mut name).desired_width(f32::INFINITY).margin(vec2(10.0, 8.0)));
            if ui.memory(|m| m.focused().is_none()) {
                r.request_focus();
            }
            ui.horizontal(|ui| {
                let enter = ui.input(|i| i.key_pressed(Key::Enter));
                if (primary(ui, "Rename").clicked() || enter) && !name.trim().is_empty() {
                    rename(app, &path, &name);
                    keep = false;
                }
                if ui.button("Cancel").clicked() {
                    keep = false;
                }
            });
        });
        if keep && !shown.should_close() {
            app.lists.renaming = Some((path, name));
        }
    }
    if !app.lists.deleting.is_empty() {
        let mut keep = true;
        let shown = dialog("delete").show(ctx, |ui| {
            ui.set_width(340.0);
            let n = app.lists.deleting.len();
            ui.heading(if n == 1 { "Delete this?".to_string() } else { format!("Delete these {n}?") });
            for p in app.lists.deleting.iter().take(4) {
                note(ui, &p.file_stem().unwrap_or_default().to_string_lossy());
            }
            note(ui, "You can get it back from the Recycle Bin.");
            ui.horizontal(|ui| {
                if primary(ui, "Delete").clicked() {
                    delete(app);
                    keep = false;
                }
                if ui.button("Keep").clicked() {
                    keep = false;
                }
            });
        });
        if !keep || shown.should_close() {
            app.lists.deleting.clear();
        }
    }
}

fn rename(app: &mut App, path: &Path, name: &str) {
    let name = safe_name(name);
    if path.file_stem().is_some_and(|s| s.to_string_lossy() == name) {
        return;
    }
    let ext = path.extension().unwrap_or_default().to_string_lossy().to_string();
    let to = unused(path.parent().unwrap_or(Path::new("")), &name, &ext);
    if std::fs::rename(path, &to).is_ok() {
        app.file_moved(path, Some(to));
        app.lists.checked.clear();
        app.refresh();
    } else {
        app.say("It couldn't be renamed. Is it open in another program?");
    }
}

fn delete(app: &mut App) {
    let paths: Vec<PathBuf> = std::mem::take(&mut app.lists.deleting);
    let mut failed = false;
    for p in paths {
        if trash::delete(&p).is_ok() {
            app.file_moved(&p, None);
            app.thumbs.forget(&p.to_string_lossy());
        } else {
            failed = true;
        }
    }
    app.lists.checked.clear();
    app.refresh();
    if failed {
        app.say("Something couldn't be deleted. Is it open in another program?");
    }
}

fn backup(app: &mut App, ui: &mut Ui) {
    ui.set_max_width(560.0);
    ui.add_space(10.0);
    ui.label("Keep all your projects, with their songs and pictures, in one file. Put it on a USB stick or another computer.");
    ui.add_space(10.0);
    if app.task.is_some() {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label("Working on it…");
        });
        return;
    }
    let library = app.library.clone();
    let (tx, rx) = channel();
    if choice(ui, icon::BACKUP, "SAVE A COPY") {
        if app.library.list_projects().is_empty() {
            app.say("There are no saved projects to copy yet.");
        } else if let Some(to) = rfd::FileDialog::new().add_filter("Lyrica projects", &["zip"]).set_file_name("Lyrica projects.zip").save_file() {
            std::thread::spawn(move || {
                let _ = tx.send(library.back_up(&to).map(|n| format!("Copy saved with {n} project{}.", if n == 1 { "" } else { "s" })));
            });
            app.task = Some(rx);
        }
    } else if choice(ui, icon::FOLDER, "BRING BACK A COPY") {
        if let Some(from) = rfd::FileDialog::new().add_filter("Lyrica projects", &["zip"]).pick_file() {
            std::thread::spawn(move || {
                let _ = tx.send(library.restore(&from).map(|n| format!("{n} project{} added to My projects.", if n == 1 { "" } else { "s" })));
            });
            app.task = Some(rx);
        }
    }
    ui.add_space(6.0);
    note(ui, "Bringing back a copy adds its projects. It never replaces the ones you have.");
}

fn help(ui: &mut Ui) {
    let steps: [(&str, &str, &str); 8] = [
        (icon::MUSIC, "Choose a song", "Or use the camera to start from a video and its sound."),
        (icon::LYRICS, "Add the lyrics", "Lyrica looks for them on lrclib.net when you add a song. Or paste them, open a file, or write them. Press Enter inside a line for a second row."),
        (icon::START, "Time them", "Choose Tap to time and press Space as each line starts. Or play the song and mark a line yourself with { and }."),
        (icon::PICTURE, "Add pictures", "Pictures, GIFs and video clips start at the playhead and stay until the next one."),
        (icon::PLAY, "Pick a look", "The first tool under the preview has looks and effects. The pencil changes fonts, colors and place."),
        (icon::PICTURES, "Fine-tune", "Drag anything on the tracks to move it, or drag its edges to make it shorter or longer. Ctrl and the mouse wheel zoom."),
        (icon::CAMERA, "Make the video", "Press Make video. It's saved under My videos."),
        (icon::SEARCH, "Going online", "Lyrica only goes online to search for lyrics. You can switch that off in the Lyrics panel; everything else works without internet."),
    ];
    ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.set_max_width(720.0);
        for (sign, title, text) in steps {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(64.0, 72.0), Sense::hover());
                paint_icon(ui.painter(), r.center(), sign, 30.0, TEXT);
                ui.vertical(|ui| {
                    ui.add_space(10.0);
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.label(RichText::new(title).size(18.0).color(ACCENT));
                    ui.label(text);
                });
            });
        }
    });
}
