#![windows_subsystem = "windows"]
//! Lyrica: a free lyric video maker. Nothing in it is locked, and it only goes online
//! to look up lyrics on LRCLIB.

mod app;
mod audio;
#[cfg(test)]
mod clicks;
mod export;
mod finder;
mod library;
mod lrclib;
mod lyrics;
mod media;
mod model;
mod pages;
mod panels;
mod render;
mod safety;
mod theme;
mod timeline;

use eframe::egui;

/// What the command line asked for; empty in everyday use.
#[derive(Default)]
pub struct Launch {
    /// Save a picture of the window here and exit.
    pub screenshot: Option<String>,
    /// Leave the speaker alone, for checks.
    pub quiet: bool,
    /// Start with the sample song.
    pub sample: bool,
    /// A panel, page or pop-up to show first.
    pub show: Option<String>,
    pub at: Option<f32>,
    pub look: Option<usize>,
    /// Songs, lyrics, pictures or a project to open.
    pub open: Vec<String>,
    /// Another lyrics server, and a name to give it, for tests.
    pub lyrics_server: Option<(String, Option<String>)>,
    /// Keep projects and videos here instead of the person's own folders.
    pub library: Option<library::Library>,
}

/// Keeps Windows from loading helper files out of whatever folder Lyrica was started in,
/// where a song download could bring a harmful one along.
#[cfg(windows)]
fn trust_only_own_folders() {
    let _ = unsafe { windows::Win32::System::LibraryLoader::SetDllDirectoryW(windows::core::w!("")) };
}

#[cfg(not(windows))]
fn trust_only_own_folders() {}

/// The whole path of something named on the command line.
fn full(path: String) -> Option<std::path::PathBuf> {
    std::path::absolute(path).ok()
}

fn main() -> eframe::Result {
    trust_only_own_folders();
    let mut launch = Launch::default();
    let mut size = [1180.0, 900.0];
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--screenshot" => launch.screenshot = args.next(),
            "--sample" => launch.sample = true,
            "--library" => launch.library = args.next().and_then(full).map(|d| library::Library::inside(&d)),
            "--show" => launch.show = args.next(),
            "--at" => launch.at = args.next().and_then(|v| v.parse().ok()),
            "--look" => launch.look = args.next().and_then(|v| v.parse().ok()),
            "--size" => {
                if let Some((w, h)) = args.next().as_deref().and_then(|v| v.split_once('x')) {
                    size = [w.parse().unwrap_or(size[0]), h.parse().unwrap_or(size[1])];
                }
            }
            _ => launch.open.extend(full(a).map(|p| p.to_string_lossy().to_string())),
        }
    }

    let icon = {
        let pm = render::Renderer::new().cursive("L", 150.0, [5, 219, 253]);
        egui::IconData { width: pm.width(), height: pm.height(), rgba: theme::straight(&pm) }
    };
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Lyrica")
        .with_icon(icon)
        .with_inner_size(size)
        .with_min_inner_size([980.0, 660.0]);
    if launch.screenshot.is_some() {
        launch.quiet = true;
        // A check must never get in the way of what the person is doing.
        viewport = viewport.with_active(false);
        if cfg!(windows) {
            viewport = viewport.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
    }
    let options = eframe::NativeOptions { viewport, centered: true, ..Default::default() };
    eframe::run_native("Lyrica", options, Box::new(|cc| Ok(Box::new(app::App::new(&cc.egui_ctx, launch)))))
}
