//! Finding lyrics for a song: when to look, what to show, and asking before anything is replaced.

use std::path::Path;

use eframe::egui::*;
use serde::{Deserialize, Serialize};

use crate::app::App;
use crate::library::length_text;
use crate::lrclib::{self, Answer, Found, Problem, Query, Record};
use crate::model::{Project, SAMPLE};
use crate::theme::*;

/// Choices kept between visits.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Look for lyrics whenever a song is added.
    pub auto_lyrics: bool,
    /// The link or email address LRCLIB asks every app to send.
    pub contact: String,
    /// The person was asked for a contact and said "not now".
    pub contact_later: bool,
    /// Other computers whose files the person agreed to open.
    pub trusted: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { auto_lyrics: true, contact: String::new(), contact_later: false, trusted: vec![] }
    }
}

impl Settings {
    pub fn load(path: &Path) -> Self {
        let mut s: Settings = crate::safety::read_small(path).and_then(|s| serde_json::from_slice(&s).ok()).unwrap_or_default();
        s.trusted.truncate(100);
        s.contact = lrclib::contact(&s.contact).unwrap_or_default();
        s
    }

    pub fn save(&self, path: &Path) -> bool {
        path.parent().is_some_and(|p| std::fs::create_dir_all(p).is_ok())
            && serde_json::to_string_pretty(self).is_ok_and(|s| crate::safety::write_whole(path, s.as_bytes()).is_ok())
    }
}

/// The "Search lyrics" window.
#[derive(Default)]
pub struct Finder {
    pub query: Query,
    /// Shown above the boxes.
    pub message: String,
    pub results: Vec<Record>,
}

/// The question for a contact, and the search waiting for it.
pub struct AskContact {
    text: String,
    wrong: bool,
    then: Option<Query>,
}

/// Lyrics waiting for a yes, as there are some already.
pub struct Replacement {
    pub words: String,
    /// Title, artist and album that came with them.
    pub about: Option<(String, String, String)>,
}

impl App {
    /// Called when a new song is in place. `from_tags` is false when its name had to be guessed.
    pub fn lyrics_for_new_song(&mut self, query: Query, from_tags: bool, ctx: &Context) {
        self.stop_lookup();
        if self.lookup.is_none() || !self.settings.auto_lyrics {
            return;
        }
        if from_tags || query.title.is_empty() {
            self.look_up(query, ctx, true);
        } else {
            // A guess may be wrong, so it's checked before anything is sent.
            self.finder = Some(Finder { query, message: "This file doesn't say what song it is, so this is a guess from its name. Correct it if needed, then search.".into(), results: vec![] });
        }
    }

    pub fn stop_lookup(&mut self) {
        if let Some(l) = &self.lookup {
            l.stop();
        }
        self.looking = None;
        self.lyrics_status.clear();
        self.finder = None;
        self.ask_contact = None;
        self.replacement = None;
    }

    pub fn open_finder(&mut self) {
        let p = &self.project;
        let query = Query { title: p.title.clone(), artist: p.artist.clone(), album: p.album.clone(), duration: self.song.duration(), browse: true };
        self.finder = Some(Finder { query, ..Default::default() });
    }

    /// Sends a search, or first asks for the contact LRCLIB needs.
    pub fn look_up(&mut self, query: Query, ctx: &Context, by_itself: bool) {
        let Some(lookup) = &self.lookup else {
            return self.lyrics_say("Searching for lyrics isn't available here.");
        };
        if self.settings.contact.is_empty() {
            if by_itself && self.settings.contact_later {
                self.lyrics_status = "Lyrics weren't searched for: LRCLIB needs a contact first. Press Search lyrics to add one.".into();
            } else {
                self.ask_contact = Some(AskContact { text: String::new(), wrong: false, then: Some(query) });
            }
            return;
        }
        lookup.start(query.clone(), &self.settings.contact, ctx);
        self.lyrics_status = "Looking for lyrics…".into();
        self.looking = Some(query);
        if let Some(f) = &mut self.finder {
            f.results.clear();
            f.message.clear();
        }
    }

    /// Tells the outcome where the person is looking.
    fn lyrics_say(&mut self, text: impl Into<String>) {
        let text = text.into();
        self.lyrics_status = text.clone();
        match &mut self.finder {
            Some(f) => f.message = text,
            None => self.say(text),
        }
    }

    pub fn lyrics_arrive(&mut self) {
        while let Some(answer) = self.lookup.as_ref().and_then(|l| l.answer()) {
            let result = match answer {
                Answer::Waiting(secs) => {
                    self.lyrics_status = format!("LRCLIB is busy. Trying again in {secs} second{}…", if secs == 1 { "" } else { "s" });
                    continue;
                }
                Answer::Done(r) => r,
            };
            let Some(query) = self.looking.take() else { continue };
            match result {
                Ok(Found::Match(r)) => self.use_record(r),
                Ok(Found::Similar(all)) => {
                    let message = if query.artist.trim().is_empty() || query.browse {
                        "Pick the right song:".to_string()
                    } else {
                        "There's no exact match. Is it one of these?".to_string()
                    };
                    self.lyrics_status = "Pick a match to add its lyrics.".into();
                    self.finder = Some(Finder { query, message, results: all });
                }
                Ok(Found::Nothing) => {
                    let what = if query.title.trim().is_empty() { "this song".to_string() } else { format!("\"{}\"", query.title.trim()) };
                    self.lyrics_say(format!("No lyrics were found for {what}. Try another spelling, or paste them."));
                }
                Err(Problem::Offline) => self.lyrics_say("LRCLIB can't be reached. Are you offline? You can still paste the lyrics."),
                Err(Problem::Busy(secs)) => {
                    let wait = if secs < 90 { format!("{secs} seconds") } else { format!("{} minutes", secs.div_ceil(60)) };
                    self.lyrics_say(format!("LRCLIB is too busy right now. Try again in {wait}, or paste the lyrics."));
                }
                Err(Problem::Server(_)) => self.lyrics_say("LRCLIB had a problem answering. Try again later, or paste the lyrics."),
                Err(Problem::Dropped) => self.lyrics_status.clear(),
            }
        }
    }

    pub fn use_record(&mut self, r: Record) {
        let name = if r.artist().is_empty() { r.title().to_string() } else { format!("{} by {}", r.title(), r.artist()) };
        let Some(words) = r.words().map(str::to_string) else {
            return self.lyrics_say(if r.instrumental {
                format!("{name} is instrumental, so it has no lyrics.")
            } else {
                format!("LRCLIB knows {name}, but has no lyrics for it yet.")
            });
        };
        self.finder = None;
        self.lyrics_status = format!("Lyrics from LRCLIB: {name}.");
        let about = (r.title().to_string(), r.artist().to_string(), r.album_name.clone().unwrap_or_default());
        self.offer_lyrics(words, Some(about));
    }

    /// Puts lyrics on the track, asking first when the person already has some.
    pub fn offer_lyrics(&mut self, words: String, about: Option<(String, String, String)>) {
        let sample = self.project.song.as_deref() == Some(SAMPLE) && self.project.lines == Project::sample().lines;
        let new = Replacement { words, about };
        if self.project.lines.is_empty() || sample {
            self.place_lyrics(new);
        } else {
            self.replacement = Some(new);
        }
    }

    fn place_lyrics(&mut self, new: Replacement) {
        self.tapping = None;
        if let Some((title, artist, album)) = new.about {
            // Names the person already has stay as they are.
            let p = &mut self.project;
            for (mine, theirs) in [(&mut p.title, title), (&mut p.artist, artist), (&mut p.album, album)] {
                if mine.trim().is_empty() {
                    *mine = theirs;
                }
            }
        }
        self.use_lyrics(&new.words);
    }

    pub fn lyrics_windows(&mut self, ctx: &Context) {
        self.finder_window(ctx);
        self.contact_window(ctx);
        if let Some(new) = self.replacement.take() {
            let mut keep = true;
            let shown = dialog("replace").show(ctx, |ui| {
                ui.set_width(380.0);
                ui.heading("Replace your lyrics?");
                note(ui, &format!("This project already has {} line{}. The new lyrics would take their place.", self.project.lines.len(), if self.project.lines.len() == 1 { "" } else { "s" }));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if primary(ui, "Replace").clicked() {
                        self.place_lyrics(Replacement { words: new.words.clone(), about: new.about.clone() });
                        keep = false;
                    }
                    if ui.button("Keep mine").clicked() {
                        keep = false;
                        self.lyrics_status = "Your own lyrics were kept.".into();
                    }
                });
            });
            if keep && !shown.should_close() {
                self.replacement = Some(new);
            }
        }
    }

    fn finder_window(&mut self, ctx: &Context) {
        // The question for a contact, or before replacing, comes first.
        if self.ask_contact.is_some() || self.replacement.is_some() {
            return;
        }
        let Some(mut f) = self.finder.take() else { return };
        let (mut keep, mut search, mut pick) = (true, false, None);
        let busy = self.looking.is_some();
        let shown = dialog("finder").show(ctx, |ui| {
            ui.set_width(540.0);
            ui.heading("Search lyrics");
            if !f.message.is_empty() {
                ui.label(RichText::new(&f.message).color(TEXT));
            }
            let before = (f.query.title.clone(), f.query.artist.clone());
            for (label, v) in [("Song title", &mut f.query.title), ("Artist", &mut f.query.artist), ("Album", &mut f.query.album)] {
                let r = row(ui, label, |ui| ui.add(TextEdit::singleline(v).desired_width(f32::INFINITY).margin(vec2(10.0, 7.0))));
                search |= r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            }
            if before != (f.query.title.clone(), f.query.artist.clone()) {
                f.results.clear();
            }
            ui.horizontal(|ui| {
                let ready = !busy && !f.query.title.trim().is_empty();
                search = ui.add_enabled_ui(ready, |ui| primary(ui, "Search")).inner.clicked() || search && ready;
                if ui.button("Paste instead").clicked() {
                    self.paste = Some(String::new());
                    keep = false;
                }
                if ui.button("Close").clicked() {
                    keep = false;
                }
                if busy {
                    ui.spinner();
                    note(ui, &self.lyrics_status);
                }
            });
            if !f.results.is_empty() {
                note(ui, &format!("Your song is {} long. Times fit best when the length matches.", length_text(f.query.duration)));
                ScrollArea::vertical().max_height(330.0).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 5.0;
                    for (i, r) in f.results.iter().enumerate() {
                        if result(ui, r, f.query.duration) {
                            pick = Some(i);
                        }
                    }
                });
            }
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                note(ui, "Title, artist, album, length and your contact are sent to lrclib.net.");
                if !self.settings.contact.is_empty() && ui.link("Change contact").clicked() {
                    self.ask_contact = Some(AskContact { text: self.settings.contact.clone(), wrong: false, then: None });
                }
            });
        });
        if !keep || shown.should_close() {
            if busy {
                if let Some(l) = &self.lookup {
                    l.stop();
                }
                self.looking = None;
                self.lyrics_status.clear();
            }
            return;
        }
        if let Some(i) = pick {
            let r = f.results[i].clone();
            self.finder = Some(f);
            return self.use_record(r);
        }
        let query = f.query.clone();
        self.finder = Some(f);
        if search {
            // A corrected name is the song's name from now on.
            if !query.browse {
                self.project.title = query.title.trim().into();
                self.project.artist = query.artist.trim().into();
                self.project.album = query.album.trim().into();
            }
            self.look_up(query, ctx, false);
        }
    }

    fn contact_window(&mut self, ctx: &Context) {
        let Some(mut a) = self.ask_contact.take() else { return };
        let (mut keep, mut ok, mut later) = (true, false, false);
        let shown = dialog("contact").show(ctx, |ui| {
            ui.set_width(440.0);
            ui.heading("Your contact for LRCLIB");
            ui.label("Lyrics come from LRCLIB, a free lyrics database. It asks every app for a web link or email address, so its owners can reach someone if something goes wrong.");
            note(ui, "It's sent to lrclib.net with each lyrics search and kept on this computer. A web link keeps your email private.");
            let edit = TextEdit::singleline(&mut a.text).desired_width(f32::INFINITY).margin(vec2(10.0, 8.0)).hint_text("Web link or email address");
            let r = ui.add(edit);
            if ui.memory(|m| m.focused().is_none()) {
                r.request_focus();
            }
            if a.wrong {
                ui.label(RichText::new("That doesn't look like a web link or an email address.").color(OLIVE));
            }
            ui.horizontal(|ui| {
                let enter = ui.input(|i| i.key_pressed(Key::Enter));
                ok = primary(ui, if a.then.is_some() { "Save and search" } else { "Save" }).clicked() || enter;
                later = ui.button("Not now").clicked();
            });
        });
        if ok {
            if let Some(c) = lrclib::contact(&a.text) {
                self.settings.contact = c;
                self.save_settings();
                if let Some(q) = a.then.take() {
                    self.look_up(q, ctx, false);
                }
                keep = false;
            } else {
                a.wrong = true;
            }
        } else if later || shown.should_close() {
            if a.then.is_some() {
                self.settings.contact_later = true;
                self.save_settings();
                self.lyrics_status = "Lyrics weren't searched for. You can still paste them.".into();
            }
            keep = false;
        }
        if keep {
            self.ask_contact = Some(a);
        }
    }

    pub fn save_settings(&mut self) {
        if !self.settings.save(&self.library.settings) {
            self.say("That choice couldn't be saved for next time.");
        }
    }

    /// The part of the Lyrics panel about searching.
    pub fn lyrics_search_row(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            if ui.add_enabled(self.looking.is_none(), Button::new("Search lyrics")).on_hover_text("Find this song's lyrics on lrclib.net").clicked() {
                self.open_finder();
            }
            if ui.checkbox(&mut self.settings.auto_lyrics, "Search when I add a song").changed() {
                self.save_settings();
            }
        });
        if !self.lyrics_status.is_empty() {
            ui.horizontal(|ui| {
                if self.looking.is_some() {
                    ui.add(Spinner::new().size(14.0));
                }
                ui.add(Label::new(RichText::new(&self.lyrics_status).size(13.5).color(MUTED)).wrap());
            });
        }
    }

    /// The new windows with made-up songs, for `--show search` and `--show contact`.
    pub fn show_example(&mut self, contact: bool) {
        self.open_finder();
        if contact {
            self.ask_contact = Some(AskContact { text: String::new(), wrong: false, then: Some(Query::default()) });
            return;
        }
        let song = |title: &str, album: &str, duration, synced: bool, instrumental: bool| Record {
            track_name: Some(title.into()),
            artist_name: Some("Lyrica sample".into()),
            album_name: Some(album.into()),
            duration: Some(duration),
            instrumental,
            plain_lyrics: (!instrumental).then(|| "words".into()),
            synced_lyrics: synced.then(|| "[00:01.00] words".into()),
        };
        if let Some(f) = &mut self.finder {
            f.message = "There's no exact match. Is it one of these?".into();
            f.results = vec![
                song("Paper Moon", "First Songs", 27.5, true, false),
                song("Paper Moon (Live)", "On Stage", 212.0, false, false),
                song("Paper Moon (Karaoke)", "", 28.0, false, true),
            ];
        }
    }
}

/// One song in the list of matches. True when it's clicked.
fn result(ui: &mut Ui, r: &Record, mine: f32) -> bool {
    let (rect, click) = ui.allocate_exact_size(vec2(ui.available_width() - 8.0, 58.0), Sense::click());
    click.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{} {}", r.title(), r.artist())));
    ui.painter().rect_filled(rect, 4.0, if click.hovered() { HOVER } else { CARD });
    let p = ui.painter().with_clip_rect(Rect::from_min_max(rect.min, pos2(rect.right() - 128.0, rect.bottom())));
    p.text(rect.left_top() + vec2(12.0, 18.0), Align2::LEFT_CENTER, r.title(), FontId::proportional(16.0), TEXT);
    let from = [r.artist(), r.album_name.as_deref().unwrap_or("")].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ");
    p.text(rect.left_top() + vec2(12.0, 41.0), Align2::LEFT_CENTER, from, FontId::proportional(13.5), MUTED);
    let side = rect.right() - 12.0;
    if let Some(d) = r.duration {
        let near = (d - mine).abs() <= 2.5;
        ui.painter().text(pos2(side, rect.top() + 18.0), Align2::RIGHT_CENTER, length_text(d), FontId::proportional(14.0), if near { TEAL } else { MUTED });
    }
    let kind = match (r.synced(), r.words(), r.instrumental) {
        (Some(_), _, _) => "with times",
        (_, Some(_), _) => "words only",
        (_, _, true) => "instrumental",
        _ => "no lyrics",
    };
    ui.painter().text(pos2(side, rect.top() + 41.0), Align2::RIGHT_CENTER, kind, FontId::proportional(13.0), OLIVE);
    click.clicked()
}
