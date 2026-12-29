//! Tests that use the real window code with a pretend mouse and keyboard.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use eframe::egui::*;

use crate::app::{App, Page, Panel, Picked};
use crate::library::Library;
use crate::model::{Motion, Project, Ratio, Viz};
use crate::theme::icon;
use crate::Launch;

struct Hand {
    ctx: Context,
    app: App,
    time: f64,
    shapes: Vec<epaint::ClippedShape>,
}

#[derive(Debug)]
struct Dropped(PathBuf);

impl DroppedFile for Dropped {
    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

/// Draws the window once; there is no real screen to send pictures to.
fn drawn(ctx: &Context, app: &mut App, input: RawInput) -> Vec<epaint::ClippedShape> {
    let mut out = ctx.run_ui(input, |ui| app.draw(ui));
    out.textures_delta.clear();
    std::mem::take(&mut out.shapes)
}

/// A folder of its own for each test, inside the build folder.
fn folder(name: &str) -> PathBuf {
    let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("test-files").join(format!("{name}-{stamp}"));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

impl Hand {
    fn start(sample: bool, library: &Path) -> Self {
        let ctx = Context::default();
        let library = Some(Library::inside(library));
        let app = App::new(&ctx, Launch { quiet: true, sample, library, ..Default::default() });
        let mut h = Hand { ctx, app, time: 0.0, shapes: vec![] };
        h.wait(3);
        h
    }

    fn sample() -> Self {
        Self::start(true, &folder("clicks"))
    }

    fn wait(&mut self, frames: u32) {
        for _ in 0..frames {
            self.step(vec![]);
        }
    }

    /// Keep drawing until something finishes on another thread.
    fn until(&mut self, what: &str, ready: impl Fn(&App) -> bool) {
        let began = Instant::now();
        while !ready(&self.app) {
            assert!(began.elapsed() < Duration::from_secs(40), "waited too long for {what}");
            std::thread::sleep(Duration::from_millis(5));
            self.step(vec![]);
        }
        self.wait(2);
    }

    fn step(&mut self, events: Vec<Event>) {
        self.time += 1.0 / 60.0;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1180.0, 900.0))),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let app = &mut self.app;
        self.shapes = drawn(&self.ctx, app, input);
    }

    fn texts(&self) -> Vec<(String, Pos2)> {
        fn look(s: &Shape, clip: Rect, out: &mut Vec<(String, Pos2)>) {
            match s {
                Shape::Text(t) => {
                    // The middle of the part that can be seen.
                    let seen = t.galley.rect.translate(t.pos.to_vec2()).intersect(clip);
                    let p = seen.center();
                    if seen.is_positive() {
                        out.push((t.galley.text().to_string(), p));
                    }
                }
                Shape::Vec(v) => v.iter().for_each(|s| look(s, clip, out)),
                _ => {}
            }
        }
        let mut out = vec![];
        self.shapes.iter().for_each(|c| look(&c.shape, c.clip_rect, &mut out));
        out
    }

    fn sees(&self, text: &str) -> bool {
        self.texts().iter().any(|t| t.0 == text)
    }

    /// The last match is the one on top.
    fn find(&self, text: &str) -> Pos2 {
        let all = self.texts();
        all.iter().rev().find(|t| t.0 == text).unwrap_or_else(|| panic!("\"{text}\" isn't among {all:?}")).1
    }

    fn button(pos: Pos2, pressed: bool) -> Event {
        Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }
    }

    fn click_at(&mut self, p: Pos2) {
        self.step(vec![Event::PointerMoved(p)]);
        self.step(vec![Self::button(p, true)]);
        self.step(vec![Self::button(p, false)]);
        self.wait(3);
    }

    fn click(&mut self, text: &str) {
        let p = self.find(text);
        self.click_at(p);
    }

    fn drag(&mut self, from: Pos2, to: Pos2) {
        self.step(vec![Event::PointerMoved(from)]);
        self.step(vec![Self::button(from, true)]);
        for i in 1..=8 {
            self.step(vec![Event::PointerMoved(from + (to - from) * i as f32 / 8.0)]);
        }
        self.step(vec![Self::button(to, false)]);
        self.wait(1);
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) {
        for pressed in [true, false] {
            self.step(vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }]);
        }
        self.wait(1);
    }

    fn menu(&mut self, item: &str) {
        self.click(icon::MENU);
        self.click(item);
    }
}

#[test]
fn starts_empty_with_only_song_and_video_ready() {
    let mut h = Hand::start(false, &folder("empty"));
    assert!(h.sees("Start with a song or a video"));
    for sign in [icon::PICTURE, icon::EDIT, icon::REWIND, icon::START, icon::END] {
        h.click(sign);
        assert!(h.app.panel.is_none() && h.app.project == Project::default());
    }
    h.key(Key::Space, Modifiers::NONE);
    assert!(!h.app.player.playing());
    h.click(icon::CAMERA);
    assert!(h.sees("Choose video from:"));
    h.key(Key::Escape, Modifiers::NONE);
    assert!(!h.sees("Choose video from:"));
    h.click("or try it with the sample song");
    assert!(h.app.has_song() && h.app.project.lines.len() == 9);
}

#[test]
fn nothing_is_locked_or_advertised_on_any_page() {
    let mut h = Hand::sample();
    let clean = |h: &Hand, place: &str| {
        for (text, _) in h.texts() {
            let text = text.to_lowercase();
            for banned in ["coin", "premium", "upgrade", "unlock", "made with", "advert", "subscribe", "backup", "back up"] {
                assert!(!text.contains(banned), "{text} in {place}");
            }
        }
    };
    h.click(icon::MENU);
    for item in ["My projects", "My videos", "Copy projects", "Help"] {
        assert!(h.sees(item));
    }
    clean(&h, "the menu");
    h.key(Key::Escape, Modifiers::NONE);
    for (item, page) in [("My projects", Page::Projects), ("My videos", Page::Videos), ("Copy projects", Page::Backup), ("Help", Page::Help)] {
        h.menu(item);
        assert_eq!(h.app.page, page);
        clean(&h, item);
        h.click(icon::BACK);
        assert_eq!(h.app.page, Page::Editor);
    }
    h.click(icon::LYRICS);
    for name in ["Song", "Lyrics", "Text", "Scene", "Looks"] {
        h.click(name);
        assert_eq!(h.app.panel.map(Panel::label), Some(name));
        clean(&h, name);
    }
    h.click("Make video");
    clean(&h, "Make video");
}

#[test]
fn choices_apply_and_undo() {
    let mut h = Hand::sample();
    h.click(icon::SPARKLE);
    assert_eq!(h.app.panel, Some(Panel::Looks));
    h.click("Hot Pink");
    assert!(h.app.project.style.italic);
    h.click("Text");
    h.click("Lobster");
    assert_eq!(h.app.project.style.font, "Lobster");
    h.click(icon::UNDO);
    assert_eq!(h.app.project.style.font, "Delius");
    h.click(icon::UNDO);
    assert_eq!(h.app.project.style.template, "Sky Blue");
    h.key(Key::Y, Modifiers::COMMAND);
    assert_eq!(h.app.project.style.template, "Hot Pink");
    h.click("Scene");
    h.click("Snow");
    let over = h.find("Snow");
    h.step(vec![Event::PointerMoved(over)]);
    h.step(vec![Event::MouseWheel { unit: MouseWheelUnit::Point, phase: TouchPhase::Move, source: MouseWheelSource::Wheel, delta: vec2(0.0, -900.0), modifiers: Modifiers::NONE }]);
    h.wait(30);
    h.click("Ring");
    assert_eq!((h.app.project.style.motion, h.app.project.style.viz), (Motion::Snow, Viz::Ring));
    h.click("Song");
    h.click("Part of it");
    assert_eq!(h.app.project.clip, Some((3.7, 27.5)));
    h.click("Make video");
    h.click("1:1");
    assert_eq!(h.app.project.ratio, Ratio::Square);
}

#[test]
fn pasting_then_tapping_times_a_song() {
    let mut h = Hand::sample();
    h.click(icon::LYRICS);
    h.click("Paste lyrics");
    h.step(vec![Event::Paste("first words\nsecond words\nthird words".into())]);
    h.wait(1);
    h.click("Use these lyrics");
    let texts: Vec<_> = h.app.project.lines.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(texts, ["first words", "second words", "third words"]);
    let rough = h.app.project.lines.clone();
    h.click("Tap to time");
    assert!(h.app.player.playing());
    for t in [2.0, 5.0, 9.0] {
        h.app.player.seek(t);
        h.key(Key::Space, Modifiers::NONE);
    }
    assert!(h.app.tapping.is_none());
    for (l, t) in h.app.project.lines.iter().zip([2.0, 5.0, 9.0]) {
        assert!((l.start - t).abs() < 0.1, "{l:?}");
    }
    h.key(Key::Space, Modifiers::NONE);
    assert!(!h.app.player.playing());
    // All the taps are undone together.
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.app.project.lines, rough);
}

#[test]
fn braces_mark_where_a_line_starts_and_ends() {
    let mut h = Hand::sample();
    h.app.project.lines.clear();
    h.app.player.seek(4.0);
    h.click(icon::START);
    assert_eq!(h.app.picked, Some(Picked::Line(0)));
    // The new line is ready to be typed into.
    h.step(vec![Event::Text("hello".into())]);
    assert!(h.app.project.lines[0].text.contains("hello"));
    h.app.player.seek(7.0);
    h.click(icon::END);
    let l = &h.app.project.lines[0];
    assert!((l.start - 4.0).abs() < 0.01 && (l.end - 7.0).abs() < 0.01, "{l:?}");
    // From the keyboard, on a line that's already there.
    h.app.picked = Some(Picked::Line(0));
    h.ctx.memory_mut(|m| m.stop_text_input());
    h.app.player.seek(5.0);
    h.step(vec![Event::Text("{".into())]);
    assert!((h.app.project.lines[0].start - 5.0).abs() < 0.01);
}

#[test]
fn tracks_scrub_move_and_play() {
    let mut h = Hand::sample();
    let y = h.find("Coffee cooling, paper moon").y;
    let zoom = h.app.timeline.zoom;
    let x = |t: f32| t * zoom;
    h.drag(pos2(x(6.0), y), pos2(x(6.5), y));
    let l = &h.app.project.lines;
    assert!((l[1].start - 5.5).abs() < 0.03 && (l[1].end - 8.0).abs() < 0.03, "{:?}", l[1]);
    assert!((l[2].start - 8.0).abs() < 0.03 && l[2].end == 10.0);
    h.click_at(pos2(x(15.0), y + 70.0));
    assert!((h.app.player.pos() - 15.0).abs() < 0.05);
    h.key(Key::Space, Modifiers::NONE);
    h.wait(30);
    assert!(h.app.player.playing() && h.app.player.pos() > 15.3);
    h.key(Key::Delete, Modifiers::NONE);
    assert_eq!(h.app.project.lines.len(), 8);
}

#[test]
fn pictures_go_on_their_track() {
    let dir = folder("pictures");
    let mut h = Hand::sample();
    for (i, c) in [[200u8, 30, 30, 255], [30, 30, 200, 255]].into_iter().enumerate() {
        let path = dir.join(format!("{i}.png"));
        image::RgbaImage::from_pixel(64, 36, image::Rgba(c)).save(&path).unwrap();
        h.app.player.seek(i as f32 * 10.0);
        h.app.add_media(&path);
    }
    h.wait(2);
    let m = &h.app.project.media;
    assert_eq!((m[0].start, m[0].end, m[1].start, m[1].end), (0.0, 10.0, 10.0, 27.5));
    let above = h.find("Coffee cooling, paper moon").y - 70.0;
    let zoom = h.app.timeline.zoom;
    h.drag(pos2(10.0 * zoom + 3.0, above), pos2(12.0 * zoom + 3.0, above));
    assert!((h.app.project.media[1].start - 12.0).abs() < 0.1, "{:?}", h.app.project.media);
    assert_eq!(h.app.picked, Some(Picked::Media(1)));
    h.key(Key::Delete, Modifiers::NONE);
    assert_eq!(h.app.project.media.len(), 1);
    h.app.add_media(Path::new("Cargo.toml"));
    assert_eq!(h.app.project.media.len(), 1);
}

#[test]
fn a_song_file_starts_a_project_and_lyrics_beside_it_load() {
    let dir = folder("song");
    let samples = crate::audio::Song::sample();
    let sound: Vec<u8> = samples.samples.iter().flat_map(|s| ((s * 32767.0) as i16).to_le_bytes()).collect();
    let mut w = b"RIFF".to_vec();
    w.extend((36 + sound.len() as u32).to_le_bytes());
    w.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
    w.extend(44100u32.to_le_bytes());
    w.extend((44100u32 * 4).to_le_bytes());
    w.extend(b"\x04\0\x10\0data");
    w.extend((sound.len() as u32).to_le_bytes());
    w.extend(sound);
    let song = dir.join("Some Artist - Some Song.wav");
    std::fs::write(&song, w).unwrap();
    std::fs::write(song.with_extension("lrc"), "[00:01.00]one\n[00:03.00]two").unwrap();
    let mut h = Hand::start(false, &dir);
    let file: DroppedFileHandle = std::sync::Arc::new(Dropped(song));
    let app = &mut h.app;
    drawn(&h.ctx, app, RawInput { dropped_files: vec![file], ..Default::default() });
    h.until("the song", |a| a.has_song());
    let p = &h.app.project;
    assert_eq!((p.artist.as_str(), p.title.as_str()), ("Some Artist", "Some Song"));
    assert_eq!(p.lines.len(), 2);
}

#[test]
fn projects_are_saved_listed_renamed_and_opened() {
    let dir = folder("projects");
    let mut h = Hand::start(true, &dir);
    h.menu("My projects");
    assert!(h.sees("No projects yet"));
    h.click(icon::BACK);
    h.menu("Save project");
    h.menu("My projects");
    h.click(icon::MORE);
    h.click("Rename");
    h.key(Key::A, Modifiers::COMMAND);
    h.step(vec![Event::Text("Moon song".into())]);
    h.click("Cancel");
    assert!(h.sees("Paper Moon"));
    h.click(icon::MORE);
    h.click("Rename");
    h.key(Key::A, Modifiers::COMMAND);
    h.step(vec![Event::Text("Moon song".into())]);
    h.key(Key::Enter, Modifiers::NONE);
    assert!(h.sees("Moon song") && !h.sees("Paper Moon"));
    h.click("Moon song");
    assert_eq!(h.app.page, Page::Editor);
    assert_eq!(h.app.project, Project::sample());
    // Saving again keeps to the same file.
    h.app.project.title = "Changed".into();
    h.key(Key::S, Modifiers::COMMAND);
    h.menu("My projects");
    assert_eq!(h.app.lists.entries.len(), 1);
    // Search and select.
    h.click(icon::SEARCH);
    h.step(vec![Event::Text("nothing like it".into())]);
    h.wait(1);
    assert!(h.sees("Nothing has that name."));
    h.click(icon::SELECT);
    assert_eq!(h.app.lists.checked.len(), 1);
}

#[test]
fn unsaved_work_is_never_dropped_silently() {
    let mut h = Hand::sample();
    h.click(icon::SPARKLE);
    h.click("Hot Pink");
    h.menu("New project");
    assert!(h.app.has_song());
    h.click("Keep editing");
    assert!(h.app.has_song());
    h.menu("New project");
    h.click("Don't save");
    assert!(!h.app.has_song() && h.app.project == Project::default());
}

#[test]
#[cfg(windows)]
fn a_video_is_made_and_listed_under_my_videos() {
    let mut h = Hand::sample();
    h.app.project.clip = Some((3.0, 5.0));
    h.click("Make video");
    h.click("4K");
    h.click("60");
    assert_eq!(h.app.export_choice(), Some((2160, 60)));
    h.click("HD");
    h.click("24");
    h.click("Make it");
    h.until("the video", |a| a.export_result().is_some());
    let path = h.app.export_result().unwrap().unwrap();
    assert!(path.exists());
    assert!(h.sees("Your video is ready"));
    h.click("Close");
    h.menu("My videos");
    let file = path.to_string_lossy().to_string();
    let began = Instant::now();
    while !h.sees("00:00:02") {
        assert!(began.elapsed() < Duration::from_secs(20), "no length for {file}");
        std::thread::sleep(Duration::from_millis(10));
        h.wait(1);
    }
    assert!(h.sees("Paper Moon"));
}

// Looking up lyrics, against a pretend LRCLIB on this computer.

use crate::lrclib::tests::{pretend, Seen, SONG};

/// A quiet song file of `secs` seconds, with tags when `tags` has them.
fn song_file(path: &Path, secs: u32, tags: &[(&[u8; 4], &str)]) {
    let rate = 8000u32;
    let mut info = b"INFO".to_vec();
    for (key, text) in tags {
        let mut t = text.as_bytes().to_vec();
        t.push(0);
        info.extend(*key);
        info.extend((t.len() as u32).to_le_bytes());
        t.resize(t.len().next_multiple_of(2), 0);
        info.extend(t);
    }
    let sound: Vec<u8> = (0..rate * secs).flat_map(|i| (((i as f32 * 0.2).sin() * 3000.0) as i16).to_le_bytes()).collect();
    let mut body = b"WAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
    body.extend(rate.to_le_bytes());
    body.extend((rate * 2).to_le_bytes());
    body.extend(b"\x02\0\x10\0");
    if !tags.is_empty() {
        body.extend(b"LIST");
        body.extend((info.len() as u32).to_le_bytes());
        body.extend(info);
    }
    body.extend(b"data");
    body.extend((sound.len() as u32).to_le_bytes());
    body.extend(sound);
    let mut file = b"RIFF".to_vec();
    file.extend((body.len() as u32).to_le_bytes());
    file.extend(body);
    std::fs::write(path, file).unwrap();
}

const TAGS: [(&[u8; 4], &str); 3] = [(b"INAM", "Paper Moon"), (b"IART", "The Testers"), (b"IPRD", "Tests")];

impl Hand {
    fn online(dir: &Path, server: &str, agent: Option<&str>, contact: &str) -> Self {
        let library = Library::inside(dir);
        crate::finder::Settings { contact: contact.into(), ..Default::default() }.save(&library.settings);
        let lyrics_server = Some((server.to_string(), agent.map(String::from)));
        let ctx = Context::default();
        let app = App::new(&ctx, Launch { quiet: true, library: Some(library), lyrics_server, ..Default::default() });
        let mut h = Hand { ctx, app, time: 0.0, shapes: vec![] };
        h.wait(3);
        h
    }

    fn drop_file(&mut self, path: &Path) {
        self.time += 1.0 / 60.0;
        let file: DroppedFileHandle = std::sync::Arc::new(Dropped(path.into()));
        let app = &mut self.app;
        drawn(&self.ctx, app, RawInput { dropped_files: vec![file], time: Some(self.time), ..Default::default() });
        let song = path.to_string_lossy().to_string();
        self.until("the song", |a| a.project.song.as_deref() == Some(&song));
    }

    fn sees_part(&self, text: &str) -> bool {
        self.texts().iter().any(|t| t.0.contains(text))
    }
}

fn missing_then(list: String) -> (String, Seen) {
    pretend(move |l, _| if l.contains("/api/get") { (404, String::new(), "{}".into()) } else { (200, String::new(), list.clone()) })
}

#[test]
fn a_tagged_song_gets_its_timed_lyrics_by_itself() {
    let dir = folder("lookup");
    let (server, seen) = pretend(|_, _| (200, String::new(), SONG.into()));
    let mut h = Hand::online(&dir, &server, None, "https://example.com");
    song_file(&dir.join("a.wav"), 27, &TAGS);
    h.drop_file(&dir.join("a.wav"));
    h.until("the lyrics", |a| !a.project.lines.is_empty());
    let p = &h.app.project;
    assert_eq!((p.title.as_str(), p.artist.as_str(), p.album.as_str()), ("Paper Moon", "The Testers", "Tests"));
    let times: Vec<_> = p.lines.iter().map(|l| (l.text.as_str(), l.start, l.end)).collect();
    // The empty lines at 4 and 9 seconds are pauses.
    assert_eq!(times, [("one", 2.0, 4.0), ("two", 6.5, 9.0)]);
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 1);
    assert!(seen[0].0.contains("album_name=Tests") && seen[0].0.contains("duration=27"), "{}", seen[0].0);
}

#[test]
fn matches_can_be_picked_and_plain_words_wait_for_tapping() {
    let dir = folder("matches");
    let other = SONG.replace("Paper Moon", "Paper Moon (Live)").replace(r#""syncedLyrics":"[00:02.00] one\n[00:04.00] \n[00:06.50] two\n[00:09.00] ""#, r#""syncedLyrics":null"#);
    let (server, seen) = missing_then(format!("[{SONG},{other}]"));
    let mut h = Hand::online(&dir, &server, None, "me@example.com");
    song_file(&dir.join("a.wav"), 27, &TAGS);
    h.drop_file(&dir.join("a.wav"));
    h.until("the matches", |a| a.finder.as_ref().is_some_and(|f| f.results.len() == 2));
    assert!(h.sees("The Testers, Tests") && h.sees("00:00:28") && h.sees("with times") && h.sees("words only"));
    h.click("Paper Moon (Live)");
    assert!(h.app.finder.is_none());
    let lines = &h.app.project.lines;
    assert_eq!(lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["one", "two"]);
    assert!(h.sees("Tap to time") && h.app.notice.as_ref().unwrap().0.contains("Tap to time"));
    assert_eq!(seen.lock().unwrap().len(), 2);
}

#[test]
fn a_guessed_name_is_shown_for_correction_before_anything_is_sent() {
    let dir = folder("guess");
    let (server, seen) = pretend(|_, _| (200, String::new(), SONG.into()));
    let mut h = Hand::online(&dir, &server, None, "https://example.com");
    let song = dir.join("01. The Testers - Papr Moon (Official Video).wav");
    song_file(&song, 27, &[]);
    h.drop_file(&song);
    h.wait(20);
    assert!(h.sees_part("this is a guess") && seen.lock().unwrap().is_empty());
    h.click("Papr Moon");
    h.key(Key::A, Modifiers::COMMAND);
    h.step(vec![Event::Text("Paper Moon".into())]);
    h.click("Search");
    h.until("the lyrics", |a| !a.project.lines.is_empty());
    assert_eq!(h.app.project.title, "Paper Moon");
    let line = seen.lock().unwrap()[0].0.clone();
    assert!(line.contains("Paper") && !line.contains("Papr") && line.contains("The"), "{line}");
}

#[test]
fn lyrics_already_there_are_only_replaced_after_a_yes() {
    let dir = folder("replace");
    let (server, _) = missing_then(format!("[{SONG}]"));
    let mut h = Hand::online(&dir, &server, None, "https://example.com");
    song_file(&dir.join("a.wav"), 27, &TAGS);
    std::fs::write(dir.join("a.lrc"), "[00:01.00]my own words").unwrap();
    h.drop_file(&dir.join("a.wav"));
    let mine = h.app.project.lines.clone();
    assert_eq!(mine.len(), 1);
    for (answer, count) in [("Keep mine", 1), ("Replace", 2)] {
        h.click("Search lyrics");
        h.click("Search");
        h.until("the matches", |a| a.finder.as_ref().is_some_and(|f| !f.results.is_empty()));
        h.click("The Testers, Tests");
        assert!(h.sees("Replace your lyrics?"));
        assert_eq!(h.app.project.lines, mine);
        h.click(answer);
        assert_eq!(h.app.project.lines.len(), count);
    }
    // Pasting asks as well.
    h.click("Paste lyrics");
    h.step(vec![Event::Paste("pasted".into())]);
    h.wait(1);
    h.click("Use these lyrics");
    h.click("Keep mine");
    assert_eq!(h.app.project.lines.len(), 2);
}

#[test]
fn instrumental_missing_and_offline_songs_are_explained() {
    let quiet = SONG.replace("\"instrumental\":false", "\"instrumental\":true").replace("\"one\\ntwo\"", "null").replace(r#""[00:02.00] one\n[00:04.00] \n[00:06.50] two\n[00:09.00] ""#, "null");
    let (instrumental, _) = pretend(move |_, _| (200, String::new(), quiet.clone()));
    let (missing, _) = missing_then("[]".into());
    for (server, text) in [(instrumental.as_str(), "is instrumental"), (missing.as_str(), "No lyrics were found"), ("https://lyrics.invalid", "Are you offline?"), ("http://127.0.0.1:9", "Are you offline?")] {
        let dir = folder("told");
        let mut h = Hand::online(&dir, server, None, "https://example.com");
        song_file(&dir.join("a.wav"), 27, &TAGS);
        h.drop_file(&dir.join("a.wav"));
        h.until("an answer", |a| a.looking.is_none());
        assert!(h.app.lyrics_status.contains(text), "{server}: {}", h.app.lyrics_status);
        assert!(h.app.project.lines.is_empty() && h.sees_part(text));
        // Everything else still works.
        h.click("Paste lyrics");
        h.step(vec![Event::Paste("my words".into())]);
        h.wait(1);
        h.click("Use these lyrics");
        assert_eq!(h.app.project.lines.len(), 1);
        h.click(icon::SAVE);
        assert_eq!(h.app.library.list_projects().len(), 1);
    }
}

#[test]
fn the_window_keeps_running_while_the_server_is_slow() {
    let dir = folder("slow");
    let (server, _) = pretend(|_, _| {
        std::thread::sleep(Duration::from_millis(1500));
        (200, String::new(), SONG.into())
    });
    let mut h = Hand::online(&dir, &server, None, "https://example.com");
    song_file(&dir.join("a.wav"), 27, &TAGS);
    h.drop_file(&dir.join("a.wav"));
    let mut slowest = Duration::ZERO;
    while h.app.looking.is_some() {
        let began = Instant::now();
        h.step(vec![]);
        slowest = slowest.max(began.elapsed());
    }
    println!("slowest picture while waiting: {slowest:?}");
    assert!(slowest < Duration::from_millis(400) && !h.app.project.lines.is_empty());
}

#[test]
fn nothing_is_sent_without_a_contact_or_with_the_switch_off() {
    let dir = folder("contact");
    let (server, seen) = pretend(|_, _| (200, String::new(), SONG.into()));
    let mut h = Hand::online(&dir, &server, None, "");
    song_file(&dir.join("a.wav"), 27, &TAGS);
    h.drop_file(&dir.join("a.wav"));
    h.wait(20);
    assert!(h.sees("Your contact for LRCLIB") && seen.lock().unwrap().is_empty());
    h.step(vec![Event::Text("nonsense".into())]);
    h.click("Save and search");
    assert!(h.sees_part("doesn't look like") && seen.lock().unwrap().is_empty());
    h.click("Not now");
    // Not asked again by itself, only when the person searches.
    h.drop_file(&{
        song_file(&dir.join("b.wav"), 27, &TAGS);
        dir.join("b.wav")
    });
    h.wait(20);
    assert!(!h.sees("Your contact for LRCLIB") && seen.lock().unwrap().is_empty());
    h.click("Search when I add a song");
    assert!(!crate::finder::Settings::load(&h.app.library.settings).auto_lyrics);
    h.click("Search lyrics");
    h.click("Search");
    h.step(vec![Event::Text("me@example.com".into())]);
    h.click("Save and search");
    h.until("the answer", |a| a.looking.is_none());
    assert_eq!(seen.lock().unwrap()[0].1, format!("Lyrica v{} (me@example.com)", env!("CARGO_PKG_VERSION")));
    assert_eq!(crate::finder::Settings::load(&h.app.library.settings).contact, "me@example.com");
    // Switched off, a new song sends nothing.
    let sent = seen.lock().unwrap().len();
    song_file(&dir.join("c.wav"), 27, &TAGS);
    h.app.finder = None;
    h.drop_file(&dir.join("c.wav"));
    h.wait(30);
    assert_eq!(seen.lock().unwrap().len(), sent);
}

/// The whole way, with the real LRCLIB; run on purpose with `cargo test live -- --ignored`.
#[test]
#[ignore]
fn live_song_fills_the_track() {
    let dir = folder("live");
    let mut h = Hand::online(&dir, crate::lrclib::SERVER, Some("lyrics-client-test/1.0"), "https://example.com");
    let song = dir.join("a.wav");
    song_file(&song, 233, &[(b"INAM", "I Want to Live"), (b"IART", "Borislav Slavov"), (b"IPRD", "Baldur's Gate 3 (Original Game Soundtrack)")]);
    h.drop_file(&song);
    h.until("the lyrics", |a| a.looking.is_none());
    println!("{}; {} lines, first from {:.2} to {:.2} s", h.app.lyrics_status, h.app.project.lines.len(), h.app.project.lines[0].start, h.app.project.lines[0].end);
    assert!(h.app.project.lines.len() > 10);

    let song = dir.join("b.wav");
    song_file(&song, 200, &[(b"INAM", "Zqxv Nonexistent Melody 48151623"), (b"IART", "Nobody Qwrtzp")]);
    h.app.project = Project::default();
    h.drop_file(&song);
    h.until("the answer", |a| a.looking.is_none());
    println!("{}", h.app.lyrics_status);
    assert!(h.app.project.lines.is_empty() && h.app.lyrics_status.contains("No lyrics were found"));
}

#[test]
fn files_on_another_computer_are_only_opened_after_a_yes() {
    let dir = folder("elsewhere");
    let mut h = Hand::start(false, &dir);
    // An address set aside for documentation, so nothing can answer there.
    let json = r#"{"title":"Shared","song":"sample tune","lines":[{"start":1,"end":2,"text":"hi"}],
        "media":[{"start":0,"end":5,"path":"\\\\192.0.2.1\\art\\a.png"}]}"#;
    let at = dir.join("shared.lyrica");
    std::fs::write(&at, json).unwrap();
    h.app.open_project(&at);
    h.wait(3);
    assert!(h.sees("Open files from another computer?") && h.sees_part("192.0.2.1"));
    assert!(!h.app.has_song());
    h.click("Leave them out");
    assert!(h.app.has_song() && h.app.project.media.is_empty() && h.app.project.lines.len() == 1);
    // The answer wasn't a yes, so the next time it's asked again.
    h.app.open_project(&at);
    h.wait(3);
    assert!(h.sees("Open files from another computer?"));
}
