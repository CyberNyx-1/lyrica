//! Where Lyrica keeps projects and finished videos, and backing them up.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::model::{Project, SAMPLE};
use crate::safety::{self, Place};

/// Limits for a backup, so one made to do harm can't fill the disk.
const MOST_ENTRIES: usize = 20_000;
const MOST_FILE: u64 = 16_000_000_000;
/// Files may always grow to this size, however small they were packed.
const MOST_SWELL: u64 = 50_000_000;

#[derive(Clone)]
pub struct Library {
    pub projects: PathBuf,
    pub videos: PathBuf,
    /// Songs and pictures that came out of a backup.
    media: PathBuf,
    /// Choices that belong to the app, not to one project.
    pub settings: PathBuf,
}

#[derive(Clone)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub size: u64,
    pub changed: SystemTime,
}

impl Library {
    pub fn of_this_person() -> Self {
        let home = dirs::home_dir().unwrap_or_default();
        let documents = dirs::document_dir().unwrap_or_else(|| home.join("Documents")).join("Lyrica");
        let videos = dirs::video_dir().unwrap_or_else(|| home.join("Videos")).join("Lyrica");
        Library { projects: documents.join("Projects"), videos, media: documents.join("Media"), settings: documents.join("settings.json") }
    }

    pub fn inside(dir: &Path) -> Self {
        Library { projects: dir.join("Projects"), videos: dir.join("Videos"), media: dir.join("Media"), settings: dir.join("settings.json") }
    }

    pub fn list_projects(&self) -> Vec<Entry> {
        list(&self.projects, "lyrica")
    }

    pub fn list_videos(&self) -> Vec<Entry> {
        let mut v = list(&self.videos, "mp4");
        v.retain(|e| !e.name.ends_with(".lyrica-part"));
        v
    }

    /// Every project with its songs and pictures, in one file.
    pub fn back_up(&self, to: &Path) -> Result<usize, String> {
        let fail = |_| "The copy couldn't be saved there.".to_string();
        let mut zip = zip::ZipWriter::new(std::fs::File::create(to).map_err(fail)?);
        let options = zip::write::SimpleFileOptions::default().large_file(true);
        let mut stored: HashMap<String, String> = HashMap::new();
        let mut count = 0;
        for e in self.list_projects() {
            let Some(mut p) = safety::read_project(&e.path) else { continue };
            for path in p.files_mut() {
                // A project from someone else could name a private file, hoping it gets shared this way.
                if !safety::is_project_file(path) || safety::place(path) != Place::Here {
                    continue;
                }
                if !stored.contains_key(path.as_str()) {
                    // A file that has since been moved or deleted is left out.
                    let Ok(mut file) = std::fs::File::open(path.as_str()) else { continue };
                    let base = Path::new(path.as_str()).file_name().unwrap_or_default().to_string_lossy();
                    let name = format!("media/{}-{base}", stored.len() + 1);
                    zip.start_file(name.as_str(), options).map_err(|_| "The copy couldn't be saved there.".to_string())?;
                    std::io::copy(&mut file, &mut zip).map_err(fail)?;
                    stored.insert(path.clone(), name);
                }
                *path = stored[path.as_str()].clone();
            }
            zip.start_file(format!("projects/{}.lyrica", e.name), options).map_err(|_| "The copy couldn't be saved there.".to_string())?;
            zip.write_all(serde_json::to_string_pretty(&p).unwrap_or_default().as_bytes()).map_err(fail)?;
            count += 1;
        }
        zip.finish().map_err(|_| "The copy couldn't be saved there.".to_string())?;
        Ok(count)
    }

    /// Adds the projects in a backup to the ones already here; nothing is replaced.
    pub fn restore(&self, from: &Path) -> Result<usize, String> {
        let mut made = vec![];
        let result = self.unpack(from, &mut made);
        if result.is_err() {
            // Nothing half-finished stays behind.
            for f in made {
                let _ = std::fs::remove_file(f);
            }
        }
        result
    }

    /// Notes every file it makes in `made`.
    fn unpack(&self, from: &Path, made: &mut Vec<PathBuf>) -> Result<usize, String> {
        let bad = || "That file isn't a copy of Lyrica projects.".to_string();
        let full = |_| "The copy couldn't be unpacked. Is the disk full?".to_string();
        let mut zip = zip::ZipArchive::new(std::fs::File::open(from).map_err(|_| bad())?).map_err(|_| bad())?;
        if zip.len() > MOST_ENTRIES {
            return Err(bad());
        }
        std::fs::create_dir_all(&self.projects).map_err(full)?;
        std::fs::create_dir_all(&self.media).map_err(full)?;
        let mut placed: HashMap<String, String> = HashMap::new();
        let mut projects = vec![];
        for i in 0..zip.len() {
            let mut f = zip.by_index(i).map_err(|_| bad())?;
            let name = f.name().map_err(|_| bad())?.to_string();
            // Only plain names inside the two known folders are accepted.
            let plain = |rest: &str| !rest.is_empty() && !rest.contains(['/', '\\', ':']) && rest != "..";
            if let Some(rest) = name.strip_prefix("media/").filter(|r| plain(r)) {
                // Never a program, a shortcut or anything else that could be started.
                if !safety::is_project_file(rest) {
                    continue;
                }
                let at = Path::new(rest);
                let stem = safe_name(&at.file_stem().unwrap_or_default().to_string_lossy());
                let to = unused(&self.media, &stem, &at.extension().unwrap_or_default().to_string_lossy());
                let mut out = std::fs::File::create_new(&to).map_err(full)?;
                made.push(to.clone());
                // Real songs and pictures barely shrink; a small entry that swells is a trap.
                let most = f.compressed_size().saturating_mul(100).max(MOST_SWELL).min(MOST_FILE);
                if std::io::copy(&mut f.by_ref().take(most + 1), &mut out).map_err(full)? > most {
                    return Err(bad());
                }
                placed.insert(name, to.to_string_lossy().to_string());
            } else if let Some(rest) = name.strip_prefix("projects/").and_then(|r| r.strip_suffix(".lyrica")).filter(|r| plain(r)) {
                let mut s = vec![];
                f.by_ref().take(safety::MOST_TEXT + 1).read_to_end(&mut s).map_err(|_| bad())?;
                if s.len() as u64 > safety::MOST_TEXT {
                    return Err(bad());
                }
                projects.push((safe_name(rest), serde_json::from_slice::<Project>(&s).map_err(|_| bad())?));
            }
        }
        if projects.is_empty() {
            return Err("There are no projects in that file.".into());
        }
        let count = projects.len();
        for (name, mut p) in projects {
            for path in p.files_mut() {
                if let Some(to) = placed.get(path.as_str()) {
                    *path = to.clone();
                }
            }
            safety::tidy(&mut p);
            let to = unused(&self.projects, &name, "lyrica");
            safety::write_whole(&to, serde_json::to_string_pretty(&p).unwrap_or_default().as_bytes()).map_err(full)?;
            made.push(to);
        }
        Ok(count)
    }
}

impl Project {
    /// Every file this project uses.
    fn files_mut(&mut self) -> impl Iterator<Item = &mut String> {
        let own_font = (self.style.font.contains(['/', '\\'])).then_some(&mut self.style.font);
        self.song.iter_mut().filter(|s| *s != SAMPLE).chain(self.media.iter_mut().map(|m| &mut m.path)).chain(own_font)
    }
}

fn list(dir: &Path, ext: &str) -> Vec<Entry> {
    let Ok(files) = std::fs::read_dir(dir) else { return vec![] };
    let mut out: Vec<Entry> = files
        .flatten()
        .filter_map(|f| {
            let path = f.path();
            let info = f.metadata().ok().filter(|i| i.is_file())?;
            if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext)) {
                return None;
            }
            let name = path.file_stem()?.to_string_lossy().to_string();
            Some(Entry { name, size: info.len(), changed: info.modified().ok()?, path })
        })
        .collect();
    out.sort_by(|a, b| b.changed.cmp(&a.changed));
    out
}

/// "Name.ext", or "Name 2.ext" when that's taken, and so on.
pub fn unused(dir: &Path, name: &str, ext: &str) -> PathBuf {
    (1..)
        .map(|i| dir.join(if i == 1 { format!("{name}.{ext}") } else { format!("{name} {i}.{ext}") }))
        .find(|p| !p.exists())
        .unwrap()
}

/// A title as a file name.
pub fn safe_name(title: &str) -> String {
    let s: String = title.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { ' ' } else { c }).collect();
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let s: String = safety::clean(s.trim_matches('.').trim(), 120);
    let s = s.trim_end_matches(['.', ' ']);
    // Names Windows keeps for devices, such as CON or COM1.
    let first = s.split('.').next().unwrap_or("").trim().to_uppercase();
    let numbered = first.len() == 4 && (first.starts_with("COM") || first.starts_with("LPT")) && first.ends_with(|c: char| c.is_ascii_digit());
    match s {
        "" => "Untitled".into(),
        _ if numbered || matches!(first.as_str(), "CON" | "PRN" | "AUX" | "NUL") => format!("_{s}"),
        _ => s.into(),
    }
}

pub fn size_text(bytes: u64) -> String {
    let mb = bytes as f64 / 1e6;
    match mb {
        _ if mb >= 1000.0 => format!("{:.1} GB", mb / 1000.0),
        _ if mb >= 10.0 => format!("{mb:.0} MB"),
        _ if mb >= 0.1 => format!("{mb:.1} MB"),
        _ => format!("{:.0} KB", (bytes as f64 / 1e3).max(1.0)),
    }
}

pub fn length_text(secs: f32) -> String {
    let s = secs.round() as u32;
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

pub fn date_text(t: SystemTime) -> String {
    let Ok(at) = jiff::Timestamp::try_from(t) else { return String::new() };
    let d = at.to_zoned_datetime(jiff::tz::TimeZone::system());
    format!("{}/{}/{:02}", d.month(), d.day(), d.year() % 100)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Media;

    #[test]
    fn texts_match_the_lists_in_the_pictures() {
        assert_eq!(size_text(7_600_000), "7.6 MB");
        assert_eq!(size_text(180_000_000), "180 MB");
        assert_eq!(size_text(2_400), "2 KB");
        assert_eq!(length_text(179.0), "00:02:59");
        assert_eq!(length_text(247.2), "00:04:07");
        assert_eq!(safe_name("AC/DC: live?"), "AC DC live");
        assert_eq!(safe_name("..."), "Untitled");
        assert_eq!((safe_name("con").as_str(), safe_name("COM1.x").as_str(), safe_name("Come on").as_str()), ("_con", "_COM1.x", "Come on"));
        assert_eq!(safe_name(&"a".repeat(500)).len(), 120);
    }

    #[test]
    fn a_backup_brings_projects_and_their_files_back() {
        let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("test-files").join(format!("library-{stamp}"));
        let old = Library::inside(&root.join("old"));
        std::fs::create_dir_all(&old.projects).unwrap();
        let picture = root.join("art.png");
        std::fs::write(&picture, b"pixels").unwrap();
        let mut p = Project::sample();
        p.media = vec![Media { start: 0.0, end: 5.0, path: picture.to_string_lossy().into() }];
        for name in ["One", "Two"] {
            std::fs::write(old.projects.join(format!("{name}.lyrica")), serde_json::to_string(&p).unwrap()).unwrap();
        }
        let zip = root.join("backup.zip");
        assert_eq!(old.back_up(&zip), Ok(2));

        let new = Library::inside(&root.join("new"));
        assert_eq!(new.restore(&zip), Ok(2));
        assert_eq!(new.restore(&zip), Ok(2));
        let names: Vec<String> = new.list_projects().into_iter().map(|e| e.name).collect();
        assert_eq!(names.len(), 4);
        assert!(names.contains(&"One".to_string()) && names.contains(&"One 2".to_string()));
        let back: Project = serde_json::from_str(&std::fs::read_to_string(new.projects.join("One.lyrica")).unwrap()).unwrap();
        assert_eq!(back.song.as_deref(), Some(SAMPLE));
        assert!(back.media[0].path.starts_with(&*new.media.to_string_lossy()));
        assert_eq!(std::fs::read(&back.media[0].path).unwrap(), b"pixels");
        assert!(new.restore(&picture).is_err());
    }

    #[test]
    fn a_backup_made_to_do_harm_does_none() {
        let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("test-files").join(format!("harm-{stamp}"));
        let lib = Library::inside(&root.join("mine"));
        std::fs::create_dir_all(&root).unwrap();
        let make = |name: &str, entries: &[(&str, &[u8])]| {
            let at = root.join(name);
            let mut z = zip::ZipWriter::new(std::fs::File::create(&at).unwrap());
            for (n, data) in entries {
                z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
                z.write_all(data).unwrap();
            }
            z.finish().unwrap();
            at
        };
        let project = br#"{"title":"x","media":[{"start":0,"end":5,"path":"media/a.png"},{"start":5,"end":9,"path":"media/run.exe"}]}"#;
        // Names that climb out of the folder, programs and device names.
        let sly = make("sly.zip", &[
            ("../../evil.png", b"x"), ("media/../../evil.png", b"x"), ("media/..\\evil.png", b"x"), ("media/C:evil.png", b"x"),
            ("media/run.exe", b"MZ"), ("media/start.lnk", b"x"), ("media/a.png", b"pixels"), ("projects/NUL.lyrica", project),
        ]);
        assert_eq!(lib.restore(&sly), Ok(1));
        let media: Vec<_> = std::fs::read_dir(&lib.media).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect();
        assert_eq!(media, ["a.png"]);
        assert!(!root.join("evil.png").exists() && !root.parent().unwrap().join("evil.png").exists());
        let p = safety::read_project(&lib.projects.join("_NUL.lyrica")).unwrap();
        assert_eq!(p.media.len(), 1);

        // A tiny file that would swell to fill the disk is refused, and nothing is left of it.
        let zeros = vec![0u8; MOST_SWELL as usize + 10];
        let bomb = make("bomb.zip", &[("media/big.png", &zeros), ("projects/a.lyrica", project)]);
        assert!(std::fs::metadata(&bomb).unwrap().len() < 200_000);
        assert!(lib.restore(&bomb).is_err());
        assert_eq!(std::fs::read_dir(&lib.media).unwrap().count(), 1);
    }

    #[test]
    fn a_backup_never_picks_up_private_files() {
        let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("test-files").join(format!("private-{stamp}"));
        let lib = Library::inside(&root);
        std::fs::create_dir_all(&lib.projects).unwrap();
        let secret = root.join("passwords.txt");
        std::fs::write(&secret, b"secret").unwrap();
        let s = secret.to_string_lossy().replace('\\', "\\\\");
        std::fs::write(lib.projects.join("a.lyrica"), format!(r#"{{"song":"{s}","media":[{{"start":0,"end":5,"path":"{s}"}}],"style":{{"font":"{s}"}}}}"#)).unwrap();
        let to = root.join("b.zip");
        assert_eq!(lib.back_up(&to), Ok(1));
        let zip = zip::ZipArchive::new(std::fs::File::open(&to).unwrap()).unwrap();
        assert_eq!(zip.file_names().map(|n| n.unwrap().to_string()).collect::<Vec<_>>(), ["projects/a.lyrica"]);
    }
}
