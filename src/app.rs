//! The window: what is open, what happens on each click, and the preview.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

use eframe::egui::{Align, Panel as Panels, *};
use tiny_skia::Pixmap;

use crate::audio::{Levels, Player, Song, BANDS};
use crate::export::{self, Job, Settings};
use crate::finder::{self, AskContact, Finder, Replacement};
use crate::library::{safe_name, unused, Entry, Library};
use crate::lrclib::{self, Lookup, Query};
use crate::media::{MediaStore, Preview, Thumbs};
use crate::model::{Style, *};
use crate::render::Renderer;
use crate::theme::*;
use crate::timeline::{drag_span, Grab, Timeline, SHORTEST};
use crate::{lyrics, pages, panels, timeline, Launch};

use crate::safety::{self, PICTURE_FILES as PICTURES, SONG_FILES as SONGS, VIDEO_FILES as VIDEOS};
const WORDS: &[&str] = &["txt", "lrc", "srt"];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Panel {
    Song,
    Lyrics,
    Looks,
    Text,
    Scene,
}

impl Panel {
    pub const ALL: [Panel; 5] = [Panel::Song, Panel::Lyrics, Panel::Looks, Panel::Text, Panel::Scene];
    pub fn label(self) -> &'static str {
        match self {
            Panel::Song => "Song",
            Panel::Lyrics => "Lyrics",
            Panel::Looks => "Looks",
            Panel::Text => "Text",
            Panel::Scene => "Scene",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Page {
    Editor,
    Projects,
    Videos,
    Backup,
    Help,
}

/// What is chosen on the tracks.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Picked {
    Media(usize),
    Line(usize),
}

/// What a chosen video is for.
#[derive(Clone, Copy, PartialEq)]
pub enum VideoFor {
    /// Its picture, on the picture track.
    Clip,
    /// Its sound and picture, to start a project with.
    Start,
}

/// Something that would throw away unsaved work, waiting for an answer.
#[derive(Clone, PartialEq)]
enum Leaving {
    Close,
    New,
    Open(PathBuf),
}

/// A project whose files are partly on other computers, waiting for an answer.
struct Elsewhere {
    project: Project,
    file: PathBuf,
    hosts: Vec<String>,
}

struct ExportWindow {
    short_side: u32,
    fps: u32,
    job: Option<(Arc<Job>, PathBuf)>,
    done: Option<Result<PathBuf, String>>,
}

/// How to use a song once it has been read.
#[derive(Clone, Copy, PartialEq)]
enum SongFor {
    /// A project that was just opened.
    Reopen,
    New,
    NewWithVideo,
}

type Loaded = (String, SongFor, Result<Song, String>);

/// The state of the My projects and My videos pages.
#[derive(Default)]
pub struct Lists {
    pub entries: Vec<Entry>,
    pub search: Option<String>,
    pub checked: HashSet<PathBuf>,
    pub renaming: Option<(PathBuf, String)>,
    pub deleting: Vec<PathBuf>,
}

pub struct App {
    pub project: Project,
    pub song: Arc<Song>,
    pub player: Player,
    pub renderer: Renderer,
    pub page: Page,
    pub menu_open: bool,
    pub panel: Option<Panel>,
    pub picked: Option<Picked>,
    pub scroll_to_line: bool,
    pub focus_line: Option<usize>,
    pub timeline: Timeline,
    pub looks: Vec<(Style, TextureHandle)>,
    /// The next line to time while tapping along.
    pub tapping: Option<usize>,
    pub paste: Option<String>,
    pub choosing_video: Option<VideoFor>,
    /// None when Lyrica is only being checked, so checks never go online.
    pub lookup: Option<Lookup>,
    pub settings: finder::Settings,
    pub finder: Option<Finder>,
    pub ask_contact: Option<AskContact>,
    pub replacement: Option<Replacement>,
    /// The search under way.
    pub looking: Option<Query>,
    /// How the last search went, for the Lyrics panel.
    pub lyrics_status: String,
    pub thumbs: Thumbs,
    pub library: Library,
    pub lists: Lists,
    /// A backup being saved or brought back.
    pub task: Option<Receiver<Result<String, String>>>,
    /// A short message and how many more seconds it stays.
    pub notice: Option<(String, f32)>,
    moments: Preview,
    logo: TextureHandle,
    preview: Option<TextureHandle>,
    drawn: Option<(Project, f32, u32, u32, usize)>,
    loading: Option<Receiver<Loaded>>,
    export: Option<ExportWindow>,
    file: Option<PathBuf>,
    saved: Project,
    leaving: Option<Leaving>,
    elsewhere: Option<Elsewhere>,
    settled: Project,
    undo: Vec<Project>,
    redo: Vec<Project>,
    shot: Option<String>,
    frames: u32,
}

impl App {
    pub fn new(ctx: &Context, launch: Launch) -> Self {
        apply(ctx);
        let mut renderer = Renderer::new();
        let logo = renderer.logo(80.0, [255, 255, 255]);
        let logo = ctx.load_texture("logo", to_image(&logo), TextureOptions::LINEAR);

        let mut demo = Project::default();
        demo.lines = vec![Line { start: 0.0, end: 3.0, text: "Sing it loud".into() }];
        let mut bands = [0.0; BANDS];
        bands.iter_mut().enumerate().for_each(|(i, b)| *b = 0.35 + 0.35 * (i as f32 * 0.9).sin().abs());
        let levels = Levels { bands, bass: 0.6 };
        let looks = templates()
            .into_iter()
            .map(|style| {
                demo.style = Style { size: style.size * 1.45, ..style.clone() };
                let pm = renderer.frame(&demo, (0.0, 3.0), &levels, 1.55, 340, 192, None);
                let tex = ctx.load_texture(&style.template, to_image(&pm), TextureOptions::LINEAR);
                (style, tex)
            })
            .collect();

        let library = launch.library.unwrap_or_else(Library::of_this_person);
        let project = Project::default();
        let mut app = App {
            saved: project.clone(),
            settled: project.clone(),
            project,
            song: Arc::new(Song::new(vec![], 44100)),
            player: Player::new(!launch.quiet),
            renderer,
            page: Page::Editor,
            menu_open: false,
            panel: None,
            picked: None,
            scroll_to_line: false,
            focus_line: None,
            timeline: Timeline::default(),
            looks,
            tapping: None,
            paste: None,
            choosing_video: None,
            lookup: match launch.lyrics_server {
                Some((server, agent)) => Some(Lookup::new(&server, agent)),
                None => (!launch.quiet).then(|| Lookup::new(lrclib::SERVER, None)),
            },
            settings: finder::Settings::load(&library.settings),
            finder: None,
            ask_contact: None,
            replacement: None,
            looking: None,
            lyrics_status: String::new(),
            thumbs: Thumbs::new(),
            library,
            lists: Lists::default(),
            task: None,
            notice: None,
            moments: Preview::new(),
            logo,
            preview: None,
            drawn: None,
            loading: None,
            export: None,
            file: None,
            leaving: None,
            elsewhere: None,
            undo: vec![],
            redo: vec![],
            shot: launch.screenshot,
            frames: 0,
        };
        if launch.sample {
            app.use_sample();
        }
        for f in &launch.open {
            app.open_any(Path::new(f));
        }
        if let Some(i) = launch.look.filter(|i| *i < app.looks.len()) {
            app.use_look(i);
        }
        if let Some(t) = launch.at {
            app.player.seek(t);
        }
        if let Some(name) = launch.show {
            app.show_first(&name);
        }
        app
    }

    fn show_first(&mut self, name: &str) {
        match name {
            "menu" => self.menu_open = true,
            "projects" => self.go_to(Page::Projects),
            "videos" => self.go_to(Page::Videos),
            "backup" => self.go_to(Page::Backup),
            "help" => self.go_to(Page::Help),
            "export" => self.open_export(),
            "paste" => self.paste = Some(String::new()),
            "search" => self.show_example(false),
            "contact" => self.show_example(true),
            "video" => self.choosing_video = Some(VideoFor::Start),
            "unsaved" => self.leaving = Some(Leaving::New),
            "tap" => (self.panel, self.tapping) = (Some(Panel::Lyrics), Some(2)),
            _ => {
                self.panel = Panel::ALL.into_iter().find(|p| p.label().eq_ignore_ascii_case(name));
                self.picked = (self.panel == Some(Panel::Lyrics)).then_some(Picked::Line(1));
            }
        }
    }

    pub fn has_song(&self) -> bool {
        self.project.song.is_some()
    }

    pub fn range(&self) -> (f32, f32) {
        self.project.range(self.song.duration())
    }

    pub fn loading_song(&self) -> bool {
        self.loading.is_some()
    }

    pub fn say(&mut self, text: impl Into<String>) {
        self.notice = Some((text.into(), 5.0));
    }

    pub fn toggle_panel(&mut self, p: Panel) {
        self.panel = if self.panel == Some(p) { None } else { Some(p) };
    }

    pub fn go_to(&mut self, page: Page) {
        self.menu_open = false;
        self.player.set_playing(false);
        self.page = page;
        self.lists = Lists::default();
        self.refresh();
    }

    pub fn refresh(&mut self) {
        self.lists.entries = match self.page {
            Page::Projects => self.library.list_projects(),
            Page::Videos => self.library.list_videos(),
            _ => vec![],
        };
    }

    pub fn toggle_play(&mut self) {
        if !self.has_song() {
            return;
        }
        let (a, b) = self.range();
        let on = !self.player.playing();
        if on && (self.player.pos() >= b - 0.05 || self.player.pos() < a) {
            self.player.seek(a);
        }
        self.player.set_playing(on);
    }

    pub fn use_look(&mut self, i: usize) {
        let old = &self.project.style;
        // How the person's pictures are shown isn't part of a look.
        let (picture_dim, picture_zoom, picture_fit) = (old.picture_dim, old.picture_zoom, old.picture_fit);
        self.project.style = Style { picture_dim, picture_zoom, picture_fit, ..self.looks[i].0.clone() };
    }

    pub fn use_sample(&mut self) {
        self.stop_lookup();
        let keep = self.project.style.clone();
        self.project = Project { style: keep, ..Project::sample() };
        self.saved = self.project.clone();
        self.settled = self.project.clone();
        self.set_song(Song::sample());
        self.player.seek(3.7);
    }

    fn set_song(&mut self, song: Song) {
        self.song = Arc::new(song);
        self.player.set_song(self.song.clone());
        self.timeline.left = 0.0;
    }

    // Lines and timing.

    pub fn picked_line(&self) -> Option<usize> {
        match self.picked {
            Some(Picked::Line(i)) if i < self.project.lines.len() => Some(i),
            _ => None,
        }
    }

    pub fn picked_media(&self) -> Option<usize> {
        match self.picked {
            Some(Picked::Media(i)) if i < self.project.media.len() => Some(i),
            _ => None,
        }
    }

    pub fn remove_picked(&mut self) {
        if let Some(i) = self.picked_line() {
            self.project.lines.remove(i);
        } else if let Some(i) = self.picked_media() {
            self.project.media.remove(i);
        }
        self.picked = None;
    }

    pub fn add_line(&mut self) {
        let t = self.player.pos();
        let duration = self.song.duration();
        let lines = &mut self.project.lines;
        // Inside another line, the new one takes over from the playhead on.
        if let Some(l) = lines.iter_mut().find(|l| t > l.start && t < l.end) {
            if t - l.start >= SHORTEST {
                l.end = t;
            }
        }
        let start = lines.iter().find(|l| t >= l.start && t < l.end).map_or(t, |l| l.end);
        let limit = lines.iter().map(|l| l.start).filter(|s| *s >= start).fold(duration, f32::min);
        let end = (start + 2.5).min(limit);
        if end - start < SHORTEST {
            self.say("There's no room for a line here. Move the playhead to a gap first.");
            return;
        }
        lines.push(Line { start, end, text: "New line".into() });
        self.project.sort();
        let i = self.project.lines.iter().position(|l| l.start == start);
        self.picked = i.map(Picked::Line);
        self.focus_line = i;
        self.scroll_to_line = true;
        self.panel = Some(Panel::Lyrics);
    }

    fn move_edge(&mut self, grab: Grab) {
        let spans: Vec<_> = self.project.lines.iter().map(|l| (l.start, l.end)).collect();
        let moved = drag_span(&spans, grab, self.player.pos(), self.song.duration());
        for (l, s) in self.project.lines.iter_mut().zip(moved) {
            (l.start, l.end) = s;
        }
    }

    /// The `{` tool.
    pub fn mark_start(&mut self) {
        if self.tapping.is_some() {
            self.tap();
        } else if let Some(i) = self.picked_line() {
            self.move_edge(Grab::Start(i));
        } else {
            self.add_line();
        }
    }

    /// The `}` tool.
    pub fn mark_end(&mut self) {
        if self.tapping.is_some() {
            return self.tap_end();
        }
        let t = self.player.pos();
        match self.picked_line().or_else(|| self.project.lines.iter().rposition(|l| l.start < t)) {
            Some(i) => {
                self.move_edge(Grab::End(i));
                // Ready for `{` to begin the next line.
                self.picked = None;
            }
            None => self.say("Mark where a line starts first, with {"),
        }
    }

    pub fn start_tapping(&mut self) {
        let start = self.range().0;
        self.player.seek(start);
        self.player.set_playing(true);
        self.tapping = Some(0);
        self.picked = None;
    }

    pub fn tap(&mut self) {
        let t = self.player.pos();
        let duration = self.song.duration();
        if let Some(i) = self.tapping {
            if tap_line(&mut self.project.lines, i, t, duration) {
                self.tapping = Some(i + 1);
                if i + 1 >= self.project.lines.len() {
                    self.tapping = None;
                    self.say("All lines are timed. Play it back to check.");
                }
            }
        }
    }

    pub fn tap_end(&mut self) {
        let t = self.player.pos();
        if let Some(l) = self.tapping.and_then(|i| i.checked_sub(1)).and_then(|i| self.project.lines.get_mut(i)) {
            if t > l.start + SHORTEST {
                l.end = l.end.min(t);
            }
        }
    }

    // Files.

    pub fn pick_song(&mut self) {
        if let Some(f) = rfd::FileDialog::new().add_filter("Songs", SONGS).pick_file() {
            self.load_song(&f, SongFor::New);
        }
    }

    fn load_song(&mut self, path: &Path, what: SongFor) {
        self.stop_lookup();
        self.player.set_playing(false);
        self.tapping = None;
        let (tx, rx) = channel();
        let path = path.to_string_lossy().to_string();
        std::thread::spawn(move || {
            let song = Song::open(&path);
            let _ = tx.send((path, what, song));
        });
        self.loading = Some(rx);
    }

    fn song_loaded(&mut self, (path, what, song): Loaded, ctx: &Context) {
        let song = match song {
            Ok(s) => s,
            Err(_) if what == SongFor::NewWithVideo => {
                return self.say("That video has no sound Lyrica can read. Choose a song first, then add the video as a clip.")
            }
            Err(e) if what == SongFor::New => return self.say(e),
            Err(_) => {
                // A project whose song was moved still opens, silently.
                let end = self.project.lines.last().map_or(10.0, |l| l.end + 2.0);
                self.say("The project's song couldn't be found. Choose it again with the music sign.");
                Song::new(vec![0.0; (end * 44100.0) as usize * 2], 44100)
            }
        };
        self.set_song(song);
        if what == SongFor::Reopen {
            return;
        }
        if self.project.song.as_deref() == Some(SAMPLE) {
            self.project = Project { style: self.project.style.clone(), ratio: self.project.ratio, ..Default::default() };
            self.picked = None;
        }
        self.project.song = Some(path.clone());
        self.project.clip = None;
        let duration = self.song.duration();
        self.project.lines.retain(|l| l.start < duration - SHORTEST);
        self.project.lines.iter_mut().for_each(|l| l.end = l.end.min(duration));
        self.project.media.retain(|m| m.start < duration - SHORTEST);
        self.project.media.iter_mut().for_each(|m| m.end = m.end.min(duration));
        if what == SongFor::NewWithVideo && self.project.media.is_empty() {
            self.project.media.push(Media { start: 0.0, end: duration, path: path.clone() });
        }
        let tags = self.song.tags.clone();
        let (artist, title) = lrclib::guess(&Path::new(&path).file_stem().unwrap_or_default().to_string_lossy());
        // Without a title in the tags the file name has to do.
        let from_tags = !tags.title.is_empty();
        let title = if from_tags { tags.title } else { title };
        let artist = if from_tags || !tags.artist.is_empty() { tags.artist } else { artist };
        let query = Query { title, artist, album: tags.album, duration, browse: false };
        if self.project.title.is_empty() {
            self.project.title = query.title.clone();
            self.project.artist = query.artist.clone();
            self.project.album = query.album.clone();
        }
        let beside = Path::new(&path).with_extension("lrc");
        self.stop_lookup();
        if self.project.lines.is_empty() {
            self.panel = Some(Panel::Lyrics);
            if beside.exists() {
                return self.open_lyrics(&beside);
            }
            self.say("Song ready. Search for the lyrics or paste them.");
        }
        self.lyrics_for_new_song(query, from_tags, ctx);
    }

    pub fn pick_lyrics(&mut self) {
        if let Some(f) = rfd::FileDialog::new().add_filter("Lyrics", WORDS).pick_file() {
            self.open_lyrics(&f);
        }
    }

    fn open_lyrics(&mut self, path: &Path) {
        match safety::read_small(path) {
            Some(bytes) => self.offer_lyrics(decode_text(&bytes), None),
            None => self.say("That lyrics file couldn't be opened, or it's far too big."),
        }
    }

    pub fn use_lyrics(&mut self, text: &str) {
        let duration = self.song.duration();
        let mut found = lyrics::parse(text, duration);
        let all = found.lines.len();
        found.lines.retain(|l| l.start < duration - SHORTEST);
        found.lines.iter_mut().for_each(|l| l.end = l.end.min(duration));
        if found.lines.is_empty() {
            self.say(if all > 0 { "Those lyrics start after this song ends." } else { "No lyrics were found in that." });
            return;
        }
        if let Some(t) = found.title {
            self.project.title = t;
        }
        if let Some(a) = found.artist {
            self.project.artist = a;
        }
        self.project.lines = found.lines;
        self.panel = Some(Panel::Lyrics);
        self.picked = None;
        self.say(if found.timed {
            "Lyrics added with their own times."
        } else {
            "Lyrics added with rough times. Use Tap to time to match the song."
        });
    }

    pub fn save_lyrics(&mut self) {
        let name = format!("{}.lrc", safe_name(&self.project.title));
        if let Some(f) = rfd::FileDialog::new().add_filter("Timed lyrics", &["lrc"]).set_file_name(name).save_file() {
            let text = lyrics::to_lrc(&self.project.title, &self.project.artist, &self.project.lines);
            match safety::write_whole(&f, text.as_bytes()) {
                Ok(_) => self.say("Lyrics saved."),
                Err(_) => self.say("The lyrics couldn't be saved there."),
            }
        }
    }

    fn pick_picture(&mut self) {
        if let Some(files) = rfd::FileDialog::new().add_filter("Pictures", PICTURES).pick_files() {
            files.iter().for_each(|f| self.add_media(f));
        }
    }

    fn pick_gif(&mut self) {
        if let Some(f) = rfd::FileDialog::new().add_filter("GIFs", &["gif"]).pick_file() {
            self.add_media(&f);
        }
    }

    fn pick_video(&mut self, what: VideoFor, folder: Option<PathBuf>) {
        let mut d = rfd::FileDialog::new().add_filter("Videos", VIDEOS);
        if let Some(f) = folder {
            d = d.set_directory(f);
        }
        let Some(f) = d.pick_file() else { return };
        match what {
            VideoFor::Clip => self.add_media(&f),
            VideoFor::Start => self.load_song(&f, SongFor::NewWithVideo),
        }
    }

    /// Put a picture, GIF or video clip on the picture track.
    pub fn add_media(&mut self, f: &Path) {
        let path = f.to_string_lossy().to_string();
        let ok = MediaStore::default().moment(&path, 0.0, 32, 18, false).is_some();
        if !ok {
            let kind = if kind_of(&path) == MediaKind::Video { "video" } else { "picture" };
            return self.say(format!("Lyrica can't read that {kind}. Try another format."));
        }
        match insert_media(&mut self.project.media, path, self.player.pos(), self.song.duration()) {
            Some(i) => self.picked = Some(Picked::Media(i)),
            None => self.say("There's no room for a picture here. Move the playhead first."),
        }
    }

    fn open_any(&mut self, f: &Path) {
        let ext = f.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        let is = |list: &[&str]| list.contains(&ext.as_str());
        if ext == "lyrica" {
            self.leave(Leaving::Open(f.into()));
        } else if is(SONGS) {
            self.load_song(f, SongFor::New);
        } else if is(VIDEOS) && !self.has_song() {
            self.load_song(f, SongFor::NewWithVideo);
        } else if !self.has_song() && (is(WORDS) || is(PICTURES) || ext == "gif") {
            self.say("Choose a song first, then add that.");
        } else if is(WORDS) {
            self.open_lyrics(f);
        } else if is(PICTURES) || is(VIDEOS) || ext == "gif" {
            self.add_media(f);
        } else {
            self.say("Lyrica can't open that kind of file.");
        }
    }

    // Projects.

    pub fn save(&mut self) -> bool {
        let folder_ok = std::fs::create_dir_all(&self.library.projects).is_ok();
        let file = self.file.clone().unwrap_or_else(|| unused(&self.library.projects, &safe_name(&self.project.title), "lyrica"));
        let ok = folder_ok && serde_json::to_string_pretty(&self.project).is_ok_and(|s| safety::write_whole(&file, s.as_bytes()).is_ok());
        if ok {
            self.saved = self.project.clone();
            self.file = Some(file);
            self.say("Saved in My projects.");
        } else {
            self.say("The project couldn't be saved. Is the disk full?");
        }
        ok
    }

    /// Keep saving to the right place when a project is renamed or deleted in the list.
    pub fn file_moved(&mut self, from: &Path, to: Option<PathBuf>) {
        if self.file.as_deref() == Some(from) {
            if to.is_none() {
                // The open project is now the only copy, so it counts as unsaved.
                self.saved = Project::default();
            }
            self.file = to;
        }
    }

    fn leave(&mut self, to: Leaving) {
        if self.project != self.saved {
            self.leaving = Some(to);
        } else {
            self.go(to);
        }
    }

    pub fn new_project(&mut self) {
        self.leave(Leaving::New);
    }

    pub fn open_project(&mut self, f: &Path) {
        self.leave(Leaving::Open(f.into()));
    }

    fn go(&mut self, to: Leaving) {
        self.leaving = None;
        match to {
            Leaving::Close => {}
            Leaving::New => self.load_project(Project::default(), None),
            Leaving::Open(f) => {
                let Some(p) = safety::read_project(&f) else {
                    return self.say("That file isn't a Lyrica project, or it's damaged.");
                };
                // Just looking at a file on another computer signs in there, so that's asked first.
                let hosts: Vec<String> = safety::other_computers(&p).into_iter().filter(|h| !self.settings.trusted.contains(h)).collect();
                if hosts.is_empty() {
                    self.load_project(p, Some(f));
                } else {
                    self.elsewhere = Some(Elsewhere { project: p, file: f, hosts });
                }
            }
        }
    }

    fn elsewhere_window(&mut self, ctx: &Context) {
        let Some(e) = self.elsewhere.take() else { return };
        let (mut open, mut without) = (false, false);
        let shown = dialog("elsewhere").show(ctx, |ui| {
            ui.set_width(430.0);
            ui.heading("Open files from another computer?");
            ui.label(format!("This project uses files on: {}", e.hosts.iter().take(5).map(|h| safety::clean_name(h)).collect::<Vec<_>>().join(", ")));
            note(ui, "Only do this if you know that computer, for example your own network drive. Opening them makes Windows sign in there.");
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                without = primary(ui, "Leave them out").clicked();
                open = ui.button("Open them").clicked();
            });
        });
        if open {
            self.settings.trusted.extend(e.hosts);
            self.save_settings();
            self.load_project(e.project, Some(e.file));
        } else if without {
            let mut p = e.project;
            safety::only_here(&mut p);
            // Saved under a new name, so the original keeps its files.
            self.load_project(p, None);
        } else if !shown.should_close() {
            self.elsewhere = Some(e);
        }
    }

    fn load_project(&mut self, mut p: Project, file: Option<PathBuf>) {
        safety::tidy(&mut p);
        // Words without their song still need a track to sit on.
        let silent = p.song.is_none() && !p.lines.is_empty();
        if silent {
            p.song = Some(SAMPLE.into());
        }
        self.player.set_playing(false);
        self.page = Page::Editor;
        self.menu_open = false;
        self.tapping = None;
        self.picked = None;
        self.panel = None;
        self.loading = None;
        self.stop_lookup();
        self.timeline = Timeline::default();
        self.undo.clear();
        self.redo.clear();
        self.settled = p.clone();
        self.saved = p.clone();
        self.file = file;
        match p.song.as_deref() {
            Some(SAMPLE) => self.set_song(Song::sample()),
            Some(s) => self.load_song(Path::new(s), SongFor::Reopen),
            None => self.set_song(Song::new(vec![], 44100)),
        }
        self.project = p;
        if silent {
            self.say("This project's song was left out, so the sample tune stands in. Choose the song with the music sign.");
        }
    }

    fn open_export(&mut self) {
        self.player.set_playing(false);
        self.export = Some(ExportWindow { short_side: 1080, fps: 30, job: None, done: None });
    }

    #[cfg(test)]
    pub fn export_choice(&self) -> Option<(u32, u32)> {
        self.export.as_ref().map(|e| (e.short_side, e.fps))
    }

    #[cfg(test)]
    pub fn export_result(&self) -> Option<Result<PathBuf, String>> {
        self.export.as_ref().and_then(|e| e.done.clone())
    }

    // Each frame.

    fn keys(&mut self, ctx: &Context) {
        let cmd = |k| KeyboardShortcut::new(Modifiers::COMMAND, k);
        if ctx.input_mut(|i| i.consume_shortcut(&cmd(Key::S))) && self.has_song() {
            self.save();
        }
        let busy = self.paste.is_some() || self.export.is_some() || self.leaving.is_some() || self.choosing_video.is_some()
            || self.finder.is_some() || self.ask_contact.is_some() || self.replacement.is_some() || self.elsewhere.is_some();
        if ctx.egui_wants_keyboard_input() || busy || self.page != Page::Editor {
            return;
        }
        if ctx.input_mut(|i| i.consume_shortcut(&cmd(Key::Z))) {
            self.step_back(false);
        }
        if ctx.input_mut(|i| i.consume_shortcut(&cmd(Key::Y))) {
            self.step_back(true);
        }
        let press = |k| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k));
        if press(Key::Escape) {
            self.menu_open = false;
            self.tapping = None;
        }
        if !self.has_song() || self.menu_open {
            return;
        }
        if press(Key::Space) {
            if self.tapping.is_some() {
                self.tap();
            } else {
                self.toggle_play();
            }
        }
        // Read as typed text, since these signs sit on different keys around the world.
        let typed = |a: &str, b: &str| ctx.input(|i| i.events.iter().any(|e| matches!(e, Event::Text(t) if t == a || t == b)));
        if typed("{", "[") {
            self.mark_start();
        }
        if typed("}", "]") {
            self.mark_end();
        }
        if self.tapping.is_some() {
            if press(Key::E) {
                self.tap_end();
            }
            return;
        }
        for (k, d) in [(Key::ArrowLeft, -1.0), (Key::ArrowRight, 1.0)] {
            if press(k) {
                self.player.seek((self.player.pos() + d).clamp(0.0, self.song.duration()));
            }
        }
        if press(Key::Home) {
            self.player.seek(self.range().0);
        }
        if press(Key::Delete) {
            self.remove_picked();
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn step_back(&mut self, forward: bool) {
        let (from, to) = if forward { (&mut self.redo, &mut self.undo) } else { (&mut self.undo, &mut self.redo) };
        let Some(p) = from.pop() else { return };
        to.push(self.project.clone());
        // Undo changes the work, never which song is loaded.
        let song = self.project.song.clone();
        self.project = Project { song, ..p };
        self.settled = self.project.clone();
        self.picked = None;
    }

    /// Remember a step once the person lets go of the mouse or leaves a text box.
    fn remember(&mut self, ctx: &Context) {
        let busy = ctx.input(|i| i.pointer.any_down()) || ctx.egui_wants_keyboard_input() || self.tapping.is_some();
        if busy || self.project == self.settled {
            return;
        }
        let old = std::mem::replace(&mut self.settled, self.project.clone());
        // Choosing a song starts the history afresh.
        if old.song == self.project.song {
            self.undo.push(old);
            if self.undo.len() > 100 {
                self.undo.remove(0);
            }
        } else {
            self.undo.clear();
        }
        self.redo.clear();
    }

    fn top(&mut self, ui: &mut Ui) {
        let on = self.has_song();
        let size = 28.0;
        ui.horizontal_centered(|ui| {
            if icon_button(ui, icon::MENU, 32.0, true, "Menu") {
                self.menu_open = true;
            }
            let [w, h] = self.logo.resolution();
            let tall = 54.0;
            ui.image((self.logo.id(), vec2(w as f32 / h as f32 * tall, tall)));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let make = Button::new(RichText::new("Make video").size(16.0).color(if on { ON_ACCENT } else { MUTED }));
                let make = make.fill(if on { ACCENT } else { CARD }).min_size(vec2(118.0, 38.0));
                if ui.add_enabled(on && self.loading.is_none(), make).clicked() {
                    self.open_export();
                }
                ui.add_space(10.0);
                if icon_button(ui, icon::CAMERA, size, true, "Start from a video") {
                    self.choosing_video = Some(VideoFor::Start);
                }
                if icon_button(ui, icon::MUSIC, size, true, "Song") {
                    if on {
                        self.toggle_panel(Panel::Song);
                    } else {
                        self.pick_song();
                    }
                }
                if icon_button(ui, icon::LYRICS, size, on, "Lyrics") {
                    self.toggle_panel(Panel::Lyrics);
                }
                if icon_button(ui, icon::PICTURE, size, on, "Add pictures") {
                    self.pick_picture();
                }
                if icon_button(ui, icon::FILM, size, on, "Add a video clip") {
                    self.choosing_video = Some(VideoFor::Clip);
                }
                if icon_button(ui, icon::GIF, size, on, "Add a GIF") {
                    self.pick_gif();
                }
                if on && self.project != self.saved && icon_button(ui, icon::SAVE, 24.0, true, "Save (Ctrl+S)") {
                    self.save();
                }
            });
        });
    }

    fn welcome(&mut self, ui: &mut Ui) {
        let area = ui.available_rect_before_wrap();
        let mut ui = ui.new_child(UiBuilder::new().max_rect(Rect::from_center_size(area.center(), vec2(420.0, 190.0))));
        ui.vertical_centered(|ui| {
            if self.loading.is_some() {
                ui.add_space(50.0);
                ui.spinner();
                note(ui, "Reading the sound…");
                return;
            }
            ui.label(RichText::new("Start with a song or a video").size(22.0));
            ui.add_space(4.0);
            ui.scope(|ui| {
                ui.set_max_width(250.0);
                if choice(ui, icon::MUSIC, "CHOOSE A SONG") {
                    self.pick_song();
                }
                if choice(ui, icon::CAMERA, "CHOOSE A VIDEO") {
                    self.choosing_video = Some(VideoFor::Start);
                }
            });
            if ui.link(RichText::new("or try it with the sample song").color(MUTED)).clicked() {
                self.use_sample();
            }
        });
    }

    fn show_preview(&mut self, ui: &mut Ui) {
        if !self.has_song() {
            return self.welcome(ui);
        }
        let area = ui.available_rect_before_wrap();
        let aspect = self.project.ratio.aspect();
        let h = area.height().min(area.width() / aspect);
        let rect = Rect::from_center_size(area.center(), vec2(h * aspect, h));
        let short = rect.width().min(rect.height()) * ui.ctx().pixels_per_point();
        let (w, h) = self.project.ratio.size((short as u32).clamp(90, 900));
        let t = self.player.pos();
        let media: Option<Arc<Pixmap>> = self.moments.get(ui.ctx(), &self.project, t, w, h);
        let id = media.as_ref().map_or(0, |m| Arc::as_ptr(m) as usize);
        let same = self.drawn.as_ref().is_some_and(|d| d.1 == t && (d.2, d.3, d.4) == (w, h, id) && d.0 == self.project);
        if !same {
            let clip = self.range();
            let pm = self.renderer.frame(&self.project, clip, &self.song.levels(t), t, w, h, media.as_deref());
            let img = to_image(&pm);
            match &mut self.preview {
                Some(tex) => tex.set(img, TextureOptions::LINEAR),
                None => self.preview = Some(ui.ctx().load_texture("preview", img, TextureOptions::LINEAR)),
            }
            self.drawn = Some((self.project.clone(), t, w, h, id));
        }
        let r = ui.allocate_rect(rect, Sense::click());
        if let Some(tex) = &self.preview {
            Image::new((tex.id(), rect.size())).paint_at(ui, rect);
        }
        if r.on_hover_cursor(CursorIcon::PointingHand).clicked() && self.tapping.is_none() {
            self.toggle_play();
        }
    }

    fn show_notice(&mut self, ctx: &Context) {
        let place = if self.page == Page::Editor { -(self.tracks_height() + TOOLS_AND_GAP) } else { -30.0 };
        let Some((text, left)) = &mut self.notice else { return };
        *left -= ctx.input(|i| i.stable_dt).min(0.1);
        let gone = *left <= 0.0;
        Area::new(Id::unique("notice")).order(Order::Tooltip).interactable(false).anchor(Align2::CENTER_BOTTOM, vec2(0.0, place)).show(ctx, |ui| {
            Frame::new().fill(RAISED).corner_radius(4).inner_margin(Margin::symmetric(18, 12)).show(ui, |ui| {
                ui.set_max_width(520.0);
                ui.label(RichText::new(text.as_str()).color(TEXT));
            });
        });
        if gone {
            self.notice = None;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }

    fn windows(&mut self, ctx: &Context) {
        if let Some(what) = self.choosing_video {
            let mut from = None;
            let shown = dialog("video").show(ctx, |ui| {
                ui.set_width(360.0);
                ui.label(RichText::new("Choose video from:").size(20.0));
                ui.add_space(8.0);
                if choice(ui, icon::VIDEOS, "MY VIDEOS FOLDER") {
                    from = Some(dirs::video_dir());
                }
                if choice(ui, icon::FOLDER, "OTHER") {
                    from = Some(None);
                }
            });
            if shown.should_close() || from.is_some() {
                self.choosing_video = None;
            }
            if let Some(folder) = from {
                self.pick_video(what, folder);
            }
        }

        if let Some(mut text) = self.paste.take() {
            let mut keep = true;
            let shown = dialog("paste").show(ctx, |ui| {
                ui.set_width(460.0);
                ui.heading("Paste lyrics");
                note(ui, "One line of the song on each line. Lyrics that come with times (LRC or SRT) keep them.");
                ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                    let edit = TextEdit::multiline(&mut text).desired_rows(13).desired_width(f32::INFINITY).margin(vec2(12.0, 10.0));
                    let r = ui.add(edit.hint_text("Paste or type the words here"));
                    if ui.memory(|m| m.focused().is_none()) {
                        r.request_focus();
                    }
                });
                ui.horizontal(|ui| {
                    if ui.add_enabled_ui(!text.trim().is_empty(), |ui| primary(ui, "Use these lyrics")).inner.clicked() {
                        self.offer_lyrics(text.clone(), None);
                        keep = false;
                    }
                    if ui.button("Cancel").clicked() {
                        keep = false;
                    }
                });
            });
            if keep && !shown.should_close() {
                self.paste = Some(text);
            }
        }

        if let Some(to) = self.leaving.clone() {
            dialog("leaving").show(ctx, |ui| {
                ui.set_width(360.0);
                ui.heading("Save your work first?");
                note(ui, "This project has changes that aren't saved yet.");
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let mut go = false;
                    if primary(ui, "Save").clicked() {
                        go = self.save();
                    }
                    if ui.button("Don't save").clicked() {
                        self.saved = self.project.clone();
                        go = true;
                    }
                    if ui.button("Keep editing").clicked() {
                        self.leaving = None;
                    }
                    if go {
                        if to == Leaving::Close {
                            ui.ctx().send_viewport_cmd(ViewportCommand::Close);
                        }
                        self.go(to.clone());
                    }
                });
            });
        }
        self.elsewhere_window(ctx);
        self.lyrics_windows(ctx);
        self.export_window(ctx);
    }

    fn export_window(&mut self, ctx: &Context) {
        let Some(mut win) = self.export.take() else { return };
        let mut keep = true;
        if let Some((job, path)) = &win.job {
            let result = job.result.lock().unwrap().take();
            if let Some(r) = result {
                win.done = Some(r.map(|_| path.clone()));
                win.job = None;
            }
        }
        let range = self.range();
        let secs = range.1 - range.0;
        let shown = dialog("export").show(ctx, |ui| {
            ui.set_width(440.0);
            if let Some((job, _)) = &win.job {
                let (done, total) = (job.done.load(Relaxed), job.total.load(Relaxed).max(1));
                ui.heading("Making your video");
                ui.add_space(4.0);
                ui.add(ProgressBar::new(done as f32 / total as f32).fill(ACCENT).desired_height(10.0));
                note(ui, &format!("{} of {} seconds done", done / win.fps, total / win.fps));
                let stopping = job.cancel.load(Relaxed);
                if ui.add_enabled(!stopping, Button::new(if stopping { "Stopping…" } else { "Cancel" })).clicked() {
                    job.cancel.store(true, Relaxed);
                }
                ctx.request_repaint_after(std::time::Duration::from_millis(60));
                return;
            }
            match win.done.clone() {
                Some(Ok(path)) => {
                    ui.heading("Your video is ready");
                    note(ui, "You'll find it under My videos in the menu.");
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if primary(ui, "Play it").clicked() {
                            play_file(&path);
                        }
                        if ui.button("Show in folder").clicked() {
                            show_in_folder(&path);
                        }
                        if ui.button("Close").clicked() {
                            keep = false;
                        }
                    });
                    return;
                }
                Some(Err(e)) => {
                    ui.label(RichText::new(e).color(OLIVE));
                }
                None => {}
            }
            ui.heading("Make video");
            row(ui, "Shape", |ui| chips(ui, &mut self.project.ratio, Ratio::ALL, Ratio::label));
            row(ui, "Quality", |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for (s, name) in [(720, "HD"), (1080, "Full HD"), (2160, "4K")] {
                    if chip(ui, win.short_side == s, name).clicked() {
                        win.short_side = s;
                    }
                }
            });
            row(ui, "Smoothness", |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for f in [24, 30, 60] {
                    if chip(ui, win.fps == f, &f.to_string()).clicked() {
                        win.fps = f;
                    }
                }
                note(ui, "pictures a second");
            });
            let (w, h) = self.project.ratio.size(win.short_side);
            let mb = (export::video_bitrate(w, h, win.fps) as f32 + 192_000.0) * secs / 8e6;
            note(ui, &format!("{w} by {h}, {secs:.0} seconds, at most about {:.0} MB. Saved as an MP4 with sound.", mb.max(1.0)));
            if self.project.lines.is_empty() {
                note(ui, "This project has no lyrics yet, so the video will only show the pictures.");
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if primary(ui, "Make it").clicked() {
                    let _ = std::fs::create_dir_all(&self.library.videos);
                    let path = unused(&self.library.videos, &safe_name(&self.project.title), "mp4");
                    let settings = Settings { short_side: win.short_side, fps: win.fps, path: path.clone() };
                    win.done = None;
                    win.job = Some((export::start(self.project.clone(), self.song.clone(), settings), path));
                }
                if ui.button("Cancel").clicked() {
                    keep = false;
                }
            });
        });
        if win.job.is_some() || (keep && !shown.should_close()) {
            self.export = Some(win);
        }
    }

    /// The `--screenshot` option: draw a while, save the picture, exit.
    fn take_shot(&mut self, ctx: &Context) {
        let Some(path) = self.shot.clone() else { return };
        ctx.request_repaint();
        if self.frames == 120 {
            ctx.request_screenshot(move |img| {
                let [w, h] = img.resolution();
                let bytes: Vec<u8> = img.pixels().iter().flat_map(|p| [p.r(), p.g(), p.b()]).collect();
                if let Some(dir) = Path::new(&path).parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let ok = image::save_buffer(&path, &bytes, w as u32, h as u32, image::ExtendedColorType::Rgb8).is_ok();
                std::process::exit(if ok { 0 } else { 1 });
            });
        }
        if self.frames > 1500 {
            std::process::exit(2);
        }
    }

    fn tracks_height(&self) -> f32 {
        if self.has_song() { 226.0 } else { 270.0 }
    }

    fn background_work(&mut self, ctx: &Context) {
        self.player.tick(ctx.input(|i| i.stable_dt).min(0.1));
        if self.player.playing() {
            let end = if self.tapping.is_some() { self.song.duration() } else { self.range().1 };
            if self.player.pos() >= end {
                self.player.set_playing(false);
                self.player.seek(end);
            }
            ctx.request_repaint();
        }
        if let Some(rx) = &self.loading {
            if let Ok(loaded) = rx.try_recv() {
                self.loading = None;
                self.song_loaded(loaded, ctx);
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(60));
        }
        self.lyrics_arrive();
        if let Some(rx) = &self.task {
            if let Ok(done) = rx.try_recv() {
                self.task = None;
                self.say(done.unwrap_or_else(|e| e));
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(60));
        }
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        for f in dropped {
            self.open_any(&f);
        }
        if ctx.input(|i| i.viewport().close_requested()) && self.shot.is_none() && self.project != self.saved {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.leaving = Some(Leaving::Close);
        }
    }

    pub fn draw(&mut self, ui: &mut Ui) {
        let ctx = &ui.ctx().clone();
        self.frames += 1;
        self.background_work(ctx);
        self.keys(ctx);
        let bar = |x, y| Frame::new().fill(GROUND).inner_margin(Margin::symmetric(x, y));
        if self.page == Page::Editor {
            Panels::top("top").exact_size(66.0).show_separator_line(false).frame(bar(8, 2)).show(ui, |ui| self.top(ui));
            let tall = self.tracks_height();
            Panels::bottom("tracks").exact_size(tall).show_separator_line(false).frame(bar(0, 0)).show(ui, |ui| timeline::tracks(self, ui));
            Panels::bottom("tools").exact_size(timeline::TOOLS).show_separator_line(false).frame(bar(0, 0)).show(ui, |ui| timeline::tools(self, ui));
            if self.panel.is_some() && self.has_song() {
                let frame = Frame::new().fill(PANEL).inner_margin(Margin::symmetric(14, 10));
                Panels::right("panel").exact_size(400.0).resizable(false).show_separator_line(false).frame(frame).show(ui, |ui| panels::show(self, ui));
            }
            CentralPanel::default().frame(bar(12, 6)).show(ui, |ui| self.show_preview(ui));
        } else {
            CentralPanel::default().frame(bar(12, 8)).show(ui, |ui| pages::show(self, ui));
        }
        pages::menu(self, ctx);
        self.windows(ctx);
        self.show_notice(ctx);
        self.remember(ctx);
        self.take_shot(ctx);
    }
}

const TOOLS_AND_GAP: f32 = timeline::TOOLS + 18.0;

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        self.draw(ui);
    }
}

/// Add a picture at `t`. The first one covers the whole song; later ones take
/// over from the playhead until the next. Returns its place in the list.
pub fn insert_media(media: &mut Vec<Media>, path: String, t: f32, duration: f32) -> Option<usize> {
    let mut start = if media.is_empty() { 0.0 } else { t };
    let mut end = media.iter().map(|m| m.start).filter(|s| *s > start).fold(duration, f32::min);
    if let Some(i) = media.iter().position(|m| start >= m.start && start < m.end) {
        let m = &mut media[i];
        if start - m.start < SHORTEST {
            // At the very start of a picture, the new one goes after it.
            let half = (m.start + m.end) / 2.0;
            (start, end) = (half, m.end);
        } else {
            end = m.end;
        }
        if end - start < SHORTEST {
            return None;
        }
        m.end = start;
    }
    if end - start < SHORTEST {
        return None;
    }
    let i = media.iter().position(|m| m.start > start).unwrap_or(media.len());
    media.insert(i, Media { start, end, path });
    Some(i)
}

/// Time line `i` to start at `t`. Lines still to come wait after it in order.
/// Returns false when the tap came too soon after the previous one.
pub fn tap_line(lines: &mut [Line], i: usize, t: f32, duration: f32) -> bool {
    if i >= lines.len() || t > duration - SHORTEST {
        return false;
    }
    if i > 0 {
        let prev = &mut lines[i - 1];
        if t < prev.start + SHORTEST {
            return false;
        }
        prev.end = if prev.end < t - 0.05 { prev.end } else { t };
    }
    // Until the next tap, the lines to come share the rest of the song.
    lines[i].start = t;
    let rest = lines.len() - i - 1;
    if rest == 0 {
        lines[i].end = (t + 5.0).min(duration);
    } else {
        let step = (duration - t) / (rest + 1) as f32;
        for (k, l) in lines[i..].iter_mut().enumerate() {
            l.start = t + step * k as f32;
            l.end = t + step * (k + 1) as f32;
        }
    }
    true
}

fn decode_text(bytes: &[u8]) -> String {
    let wide = |f: fn([u8; 2]) -> u16| String::from_utf16_lossy(&bytes[2..].chunks_exact(2).map(|b| f([b[0], b[1]])).collect::<Vec<_>>());
    match bytes {
        [0xff, 0xfe, ..] => wide(u16::from_le_bytes),
        [0xfe, 0xff, ..] => wide(u16::from_be_bytes),
        _ => match std::str::from_utf8(bytes) {
            Ok(s) => s.to_string(),
            // Old Western European files: each byte is one letter.
            Err(_) => bytes.iter().map(|b| *b as char).collect(),
        },
    }
}

pub fn play_file(path: &Path) {
    let _ = std::process::Command::new(safety::windows_program("explorer.exe")).arg(path).spawn();
}

pub fn show_in_folder(path: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new(safety::windows_program("explorer.exe")).raw_arg(format!("/select,\"{}\"", path.display())).spawn();
    }
    #[cfg(not(windows))]
    let _ = path;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tapping_times_lines_in_order() {
        let mut l = lyrics::parse("one\ntwo\nthree", 30.0).lines;
        assert!(tap_line(&mut l, 0, 2.0, 30.0));
        assert!(!tap_line(&mut l, 1, 2.05, 30.0));
        assert!(tap_line(&mut l, 1, 6.0, 30.0));
        assert_eq!((l[0].start, l[0].end), (2.0, 6.0));
        // A pause marked before the next tap is kept.
        l[1].end = 8.0;
        assert!(tap_line(&mut l, 2, 12.0, 30.0));
        assert_eq!((l[1].end, l[2].start, l[2].end), (8.0, 12.0, 17.0));
    }

    #[test]
    fn pictures_take_turns_and_never_overlap() {
        let mut m = vec![];
        let spans = |m: &[Media]| m.iter().map(|m| (m.path.clone(), m.start, m.end)).collect::<Vec<_>>();
        assert_eq!(insert_media(&mut m, "a".into(), 12.0, 60.0), Some(0));
        assert_eq!(spans(&m), [("a".into(), 0.0, 60.0)]);
        assert_eq!(insert_media(&mut m, "b".into(), 20.0, 60.0), Some(1));
        assert_eq!(insert_media(&mut m, "c".into(), 10.0, 60.0), Some(1));
        assert_eq!(insert_media(&mut m, "d".into(), 20.0, 60.0), Some(3));
        assert_eq!(spans(&m), [("a".into(), 0.0, 10.0), ("c".into(), 10.0, 20.0), ("b".into(), 20.0, 40.0), ("d".into(), 40.0, 60.0)]);
        // A gap is filled up to the next picture.
        m.remove(1);
        assert_eq!(insert_media(&mut m, "e".into(), 15.0, 60.0), Some(1));
        assert_eq!((m[1].start, m[1].end), (15.0, 20.0));
        assert_eq!(insert_media(&mut m, "f".into(), 60.0, 60.0), None);
    }

    #[test]
    fn projects_survive_saving() {
        let mut p = Project { clip: Some((1.0, 9.0)), ..Project::sample() };
        p.media.push(Media { start: 0.0, end: 4.0, path: "a.gif".into() });
        let s = serde_json::to_string(&p).unwrap();
        assert_eq!(serde_json::from_str::<Project>(&s).unwrap(), p);
        assert!(serde_json::from_str::<Project>("{}").is_ok());
    }

    #[test]
    fn text_files_in_older_encodings_open() {
        assert_eq!(decode_text(&[0xff, 0xfe, b'h', 0, b'i', 0]), "hi");
        assert_eq!(decode_text(&[b'c', b'a', b'f', 0xe9]), "café");
    }
}
