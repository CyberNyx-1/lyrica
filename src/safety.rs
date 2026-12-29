//! Rules for anything Lyrica didn't make itself: projects, backups, songs, pictures and
//! replies from the internet may all come from strangers.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use crate::model::{kind_of, BgKind, MediaKind, Project, Style, SAMPLE};
use crate::render::BUILT_IN_FONTS;

/// The most a project, settings or lyrics file may hold, in bytes.
pub const MOST_TEXT: u64 = 8 * 1024 * 1024;
pub const MOST_LINES: usize = 5000;
const MOST_MEDIA: usize = 2000;
/// The longest row of lyrics, title or name kept, in letters.
pub const LONGEST_ROW: usize = 600;
const LONGEST_NAME: usize = 200;
/// Nothing on the tracks lies later than this, in seconds.
const LATEST: f32 = 24.0 * 3600.0;

pub const SONG_FILES: &[&str] = &["mp3", "m4a", "aac", "wav", "flac", "ogg"];
pub const PICTURE_FILES: &[&str] = &["png", "jpg", "jpeg", "webp", "bmp"];
pub const VIDEO_FILES: &[&str] = &["mp4", "mov", "m4v", "avi", "wmv", "3gp"];
pub const FONT_FILES: &[&str] = &["ttf", "otf"];

/// Where a file named inside a project lies.
#[derive(Debug, PartialEq)]
pub enum Place {
    /// On this computer.
    Here,
    /// On another computer, by name. Windows signs in there just by looking at it.
    Elsewhere(String),
    /// A web address, a device or something else that isn't a plain file.
    Nowhere,
}

pub fn place(path: &str) -> Place {
    let b = path.as_bytes();
    let slash = |c: u8| c == b'\\' || c == b'/';
    if path.len() > 1000 || path.chars().any(char::is_control) {
        return Place::Nowhere;
    }
    if b.len() > 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && slash(b[2]) {
        // A second colon would name a hidden stream inside a file.
        return if path[3..].contains(':') { Place::Nowhere } else { Place::Here };
    }
    if b.len() > 2 && slash(b[0]) && slash(b[1]) {
        let host = path[2..].split(['\\', '/']).next().unwrap_or("");
        // "\\.\" and "\\?\" reach devices instead of files.
        return if matches!(host, "" | "." | "?") || path.contains(':') { Place::Nowhere } else { Place::Elsewhere(host.to_lowercase()) };
    }
    if cfg!(not(windows)) && path.starts_with('/') {
        return Place::Here;
    }
    Place::Nowhere
}

pub fn has_ending(path: &str, endings: &[&str]) -> bool {
    Path::new(path).extension().and_then(|e| e.to_str()).is_some_and(|e| endings.iter().any(|k| k.eq_ignore_ascii_case(e)))
}

/// A picture, GIF, video, song or font: the only files a project has any business with.
pub fn is_project_file(path: &str) -> bool {
    has_ending(path, &["gif"]) || [SONG_FILES, PICTURE_FILES, VIDEO_FILES, FONT_FILES].iter().any(|l| has_ending(path, l))
}

/// Removes invisible characters that could garble or disguise text, and cuts it to size.
pub fn clean(text: &str, most: usize) -> String {
    text.chars()
        .map(|c| if c == '\t' { ' ' } else { c })
        .filter(|c| (!c.is_control() || *c == '\n') && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}'))
        .take(most)
        .collect()
}

/// A name on one line.
pub fn clean_name(text: &str) -> String {
    clean(&text.replace('\n', " "), LONGEST_NAME).trim().to_string()
}

/// Reads a small file, or nothing when it's too big to be what it claims.
pub fn read_small(path: &Path) -> Option<Vec<u8>> {
    let mut out = vec![];
    std::fs::File::open(path).ok()?.take(MOST_TEXT + 1).read_to_end(&mut out).ok()?;
    (out.len() as u64 <= MOST_TEXT).then_some(out)
}

/// Opens a project file and puts everything odd in it right.
pub fn read_project(path: &Path) -> Option<Project> {
    project_from(&read_small(path)?)
}

pub fn project_from(bytes: &[u8]) -> Option<Project> {
    let mut p: Project = serde_json::from_slice(bytes).ok()?;
    tidy(&mut p);
    Some(p)
}

/// Writes a file completely or not at all, so a crash never leaves half of one.
pub fn write_whole(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}.tmp", std::process::id()));
    let part = path.with_file_name(name);
    let write = || {
        let mut f = std::fs::File::create(&part)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&part, path)
    };
    write().inspect_err(|_| {
        let _ = std::fs::remove_file(&part);
    })
}

/// A program that belongs to Windows, by its full path so nothing else can pose as it.
pub fn windows_program(name: &str) -> PathBuf {
    windows_folder().join(name)
}

pub fn windows_folder() -> PathBuf {
    ["SystemRoot", "WINDIR"]
        .iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .find(|p| p.is_absolute())
        .unwrap_or_else(|| PathBuf::from("C:\\Windows"))
}

/// Runs something that reads a file; a damaged file that breaks the reader counts as unreadable.
pub fn steady<T>(work: impl FnOnce() -> Option<T>) -> Option<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).ok().flatten()
}

fn within(v: &mut f32, low: f32, high: f32, usual: f32) {
    *v = if v.is_finite() { v.clamp(low, high) } else { usual };
}

/// Puts a project from a file into a shape the rest of Lyrica can rely on.
pub fn tidy(p: &mut Project) {
    for name in [&mut p.title, &mut p.artist, &mut p.album] {
        *name = clean_name(name);
    }
    if p.song.as_deref().is_some_and(|s| s != SAMPLE && (place(s) == Place::Nowhere || !(has_ending(s, SONG_FILES) || has_ending(s, VIDEO_FILES)))) {
        p.song = None;
    }

    let fine = |a: f32, b: f32| a.is_finite() && b.is_finite() && a >= 0.0 && b > a && b <= LATEST;
    p.lines.retain(|l| fine(l.start, l.end));
    p.lines.truncate(MOST_LINES);
    p.lines.iter_mut().for_each(|l| l.text = clean(&l.text, LONGEST_ROW));
    p.sort();
    for i in 1..p.lines.len() {
        let next = p.lines[i].start;
        p.lines[i - 1].end = p.lines[i - 1].end.min(next);
    }
    p.lines.retain(|l| l.end > l.start);

    p.media.retain(|m| fine(m.start, m.end) && place(&m.path) != Place::Nowhere && is_media(&m.path));
    p.media.truncate(MOST_MEDIA);
    p.media.sort_by(|a, b| a.start.total_cmp(&b.start));
    for i in 1..p.media.len() {
        let next = p.media[i].start;
        p.media[i - 1].end = p.media[i - 1].end.min(next);
    }
    p.media.retain(|m| m.end > m.start);
    p.clip = p.clip.filter(|(a, b)| fine(*a, *b));

    let usual = Style::default();
    let s = &mut p.style;
    s.template = clean_name(&s.template);
    within(&mut s.size, 0.04, 0.3, usual.size);
    within(&mut s.row_gap, 0.9, 2.0, usual.row_gap);
    within(&mut s.vpos, 0.0, 1.0, usual.vpos);
    within(&mut s.anim_secs, 0.1, 1.5, usual.anim_secs);
    within(&mut s.bg_angle, 0.0, 360.0, usual.bg_angle);
    within(&mut s.picture_dim, 0.0, 0.9, 0.0);
    within(&mut s.motion_amount, 0.0, 1.0, usual.motion_amount);
    let built_in = BUILT_IN_FONTS.iter().any(|(n, _)| *n == s.font);
    if !built_in && (place(&s.font) == Place::Nowhere || !has_ending(&s.font, FONT_FILES)) {
        s.font = usual.font;
    }
    debug_assert!(BgKind::ALL.contains(&s.bg));
}

fn is_media(path: &str) -> bool {
    match kind_of(path) {
        MediaKind::Picture => has_ending(path, PICTURE_FILES),
        _ => true,
    }
}

/// The other computers a project's files are on.
pub fn other_computers(p: &Project) -> Vec<String> {
    let paths = p.song.iter().chain(p.media.iter().map(|m| &m.path)).chain([&p.style.font]);
    let mut out: Vec<String> = paths.filter_map(|f| if let Place::Elsewhere(h) = place(f) { Some(h) } else { None }).collect();
    out.sort();
    out.dedup();
    out
}

/// Leaves out everything that isn't on this computer.
pub fn only_here(p: &mut Project) {
    let here = |f: &str| place(f) == Place::Here;
    p.media.retain(|m| here(&m.path));
    if p.song.as_deref().is_some_and(|s| s != SAMPLE && !here(s)) {
        p.song = None;
    }
    if matches!(place(&p.style.font), Place::Elsewhere(_)) {
        p.style.font = Style::default().font;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Line, Media};

    #[test]
    fn only_plain_files_count_as_files() {
        for ok in [r"C:\Music\a.mp3", "d:/x/y.png", r"C:\Ünï\ö.mp3"] {
            assert_eq!(place(ok), Place::Here, "{ok}");
        }
        for (net, host) in [(r"\\Evil\share\a.mp3", "evil"), ("//10.0.0.1/a.png", "10.0.0.1"), (r"\/host\a.mp4", "host")] {
            assert_eq!(place(net), Place::Elsewhere(host.into()), "{net}");
        }
        for bad in ["http://evil/a.mp4", "https://evil/a.mp4", "file:///c:/a", r"\\.\pipe\x", r"\\?\C:\a.mp3", r"\\?\UNC\evil\a", r"C:\a.png:hidden", "a.mp3", r"..\a.mp3", r"C:a.mp3", "", r"\\", "C:\\a\n.mp3", r"\\evil@80:x\a"] {
            assert_eq!(place(bad), Place::Nowhere, "{bad:?}");
        }
    }

    #[test]
    fn a_hostile_project_is_made_harmless() {
        let json = r#"{"title":"a\u0000b\u202ec","song":"http://evil/x.mp3","clip":[5,-1],
            "lines":[{"start":5,"end":9,"text":"two"},{"start":1,"end":7,"text":"one"},{"start":-1,"end":2,"text":"x"},{"start":1,"end":1e39,"text":"x"}],
            "media":[{"start":0,"end":9,"path":"http://evil/x.mp4"},{"start":0,"end":9,"path":"C:\\Users\\me\\secret.txt"},{"start":0,"end":9,"path":"\\\\evil\\s\\a.png"},{"start":0,"end":9,"path":"C:\\a.png"}],
            "style":{"size":1e30,"row_gap":-5,"vpos":1e39,"font":"\\\\evil\\s\\a.exe","anim_secs":0,"picture_dim":99}}"#;
        let p = project_from(json.as_bytes()).unwrap();
        assert_eq!(p.title, "abc");
        assert!(p.song.is_none() && p.clip.is_none());
        assert_eq!(p.lines.iter().map(|l| (l.text.as_str(), l.start, l.end)).collect::<Vec<_>>(), [("one", 1.0, 5.0), ("two", 5.0, 9.0)]);
        assert!(p.media.iter().all(|m| m.path.ends_with("a.png")));
        assert_eq!((p.style.size, p.style.row_gap, p.style.anim_secs, p.style.picture_dim), (0.3, 0.9, 0.1, 0.9));
        assert!(p.style.vpos.is_finite() && p.style.font == Style::default().font);
    }

    #[test]
    fn an_ordinary_project_is_left_alone() {
        let mut p = Project::sample();
        p.lines.push(Line { start: 26.0, end: 27.0, text: "two\nrows ♪ 你好".into() });
        p.media.push(Media { start: 0.0, end: 4.0, path: r"C:\Pictures\a.GIF".into() });
        p.style.font = r"C:\Fonts\mine.ttf".into();
        assert_eq!(project_from(&serde_json::to_vec(&p).unwrap()).unwrap(), p);
        assert!(other_computers(&p).is_empty());
    }

    #[test]
    fn other_computers_are_named_and_can_be_left_out() {
        let mut p = Project::sample();
        p.media = vec![Media { start: 0.0, end: 1.0, path: r"\\NAS\art\a.png".into() }, Media { start: 1.0, end: 2.0, path: r"C:\a.png".into() }];
        assert_eq!(other_computers(&p), ["nas"]);
        only_here(&mut p);
        assert_eq!(p.media.len(), 1);
        assert!(p.song.is_some() && other_computers(&p).is_empty());
    }

    #[test]
    fn saving_replaces_whole_files_and_huge_ones_are_refused() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("test-files").join("safety");
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("a.json");
        write_whole(&f, b"first").unwrap();
        write_whole(&f, b"second").unwrap();
        assert_eq!(read_small(&f).unwrap(), b"second");
        assert_eq!(std::fs::read_dir(&dir).unwrap().filter(|e| e.as_ref().unwrap().path().extension().is_some_and(|x| x == "tmp")).count(), 0);
        let big = dir.join("big.json");
        std::fs::File::create(&big).unwrap().set_len(MOST_TEXT + 1).unwrap();
        assert!(read_small(&big).is_none());
        assert!(write_whole(&dir.join("missing").join("a"), b"x").is_err());
        assert_eq!(steady(|| -> Option<u8> { panic!("broken file") }), None);
    }

    /// Opens hundreds of files with random damage; run on purpose with `cargo test damaged -- --ignored`.
    /// Needs the files that the other tests leave behind.
    #[test]
    #[ignore]
    fn damaged_files_never_stop_lyrica() {
        use crate::{audio::Song, library::Library, media::MediaStore, render::Renderer};
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("test-files");
        let out = dir.join("damaged");
        std::fs::create_dir_all(&out).unwrap();
        let font = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets").join("fonts").join("Delius-Regular.ttf");
        let project = dir.join("whole.lyrica");
        std::fs::write(&project, serde_json::to_vec(&Project::sample()).unwrap()).unwrap();
        let lib = Library::inside(&out.join("library"));
        std::fs::create_dir_all(&lib.projects).unwrap();
        std::fs::copy(&project, lib.projects.join("a.lyrica")).unwrap();
        let backup = dir.join("whole.zip");
        lib.back_up(&backup).unwrap();
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed as usize
        };
        let sources = [dir.join("tagged.mp3"), dir.join("song.wav"), dir.join("sound.mp4"), dir.join("colours.mp4"), dir.join("halves.png"), dir.join("blink.gif"), font, project, backup];
        let began = std::time::Instant::now();
        let mut counts = vec![];
        for from in &sources {
            let whole = std::fs::read(from).unwrap();
            let ext = from.extension().unwrap().to_str().unwrap();
            // Songs take longest to read, so a short start of them is enough.
            let whole = &whole[..whole.len().min(400_000)];
            let (mut tried, mut opened) = (0, 0);
            let until = std::time::Instant::now() + std::time::Duration::from_secs(6);
            while std::time::Instant::now() < until && tried < 400 {
                let mut bad = whole.to_vec();
                // Half of the damage goes to the start, where files describe themselves.
                for _ in 0..1 + next() % 24 {
                    let reach = if next() % 2 == 0 { bad.len().min(600) } else { bad.len() };
                    let i = next() % reach;
                    bad[i] = [0, 0xff, 0x7f, 0x80, next() as u8][next() % 5];
                }
                if next() % 4 == 0 {
                    bad.truncate(1 + next() % whole.len());
                }
                let at = out.join(format!("d.{ext}"));
                std::fs::write(&at, &bad).unwrap();
                let path = at.to_str().unwrap();
                let ok = match ext {
                    "mp3" | "wav" => Song::open(path).is_ok(),
                    "lyrica" => read_project(&at).is_some(),
                    "zip" => lib.restore(&at).is_ok(),
                    "ttf" => {
                        let mut r = Renderer::new();
                        let mut p = Project::sample();
                        p.style.font = path.into();
                        r.frame(&p, (0.0, 27.5), &Default::default(), 4.4, 160, 90, None);
                        r.font_works(path)
                    }
                    _ => {
                        let mut s = MediaStore::default();
                        let len = s.length(path);
                        (0..3).any(|i| s.moment(path, len * i as f32 / 3.0, 64, 36, i == 1).is_some())
                    }
                };
                tried += 1;
                opened += ok as u32;
            }
            counts.push(format!("{}: {tried} tried, {opened} still opened", from.file_name().unwrap().to_str().unwrap()));
        }
        println!("{} in {:?}", counts.join("; "), began.elapsed());
    }
}
