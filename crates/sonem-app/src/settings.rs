//! Preferences (kept in Data/settings.json) and the settings window.

use super::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Look {
    Light,
    Dark,
    Windows,
}

pub const LOOKS: [(Look, &str); 3] = [(Look::Light, "Light"), (Look::Dark, "Dark"), (Look::Windows, "Same as the system")];

impl Look {
    pub fn parse(s: &str) -> Option<Look> {
        match s {
            "light" => Some(Look::Light),
            "dark" => Some(Look::Dark),
            "windows" | "auto" => Some(Look::Windows),
            _ => None,
        }
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub autoplay: bool,
    pub looping: bool,
    pub volume: f32,
    /// Silence the preview when a file is dragged out.
    pub stop_on_drag: bool,
    /// Pause the preview when another program comes to the front.
    pub pause_in_background: bool,
    pub auto_update: bool,
    pub use_ai: bool,
    /// Which AI app describes sounds, see `sonem_core::ai::APPS`.
    pub ai_app: String,
    pub ai_model: String,
    /// Address of an app that is not in the list.
    pub ai_url: String,
    /// Access keys per app, encrypted for this user on Windows.
    pub ai_keys: std::collections::BTreeMap<String, String>,
    pub ai_gentle: bool,
    /// Where cut parts are stored; empty means the usual place.
    pub clip_dir: String,
    pub sidebar: bool,
    pub on_top: bool,
    pub look: Look,
    /// Show more, smaller rows.
    pub compact: bool,
    pub browse_categories: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            autoplay: true,
            looping: false,
            volume: 0.8,
            stop_on_drag: true,
            pause_in_background: false,
            auto_update: true,
            use_ai: false,
            ai_app: String::new(),
            ai_model: String::new(),
            ai_url: String::new(),
            ai_keys: Default::default(),
            ai_gentle: false,
            clip_dir: String::new(),
            sidebar: true,
            on_top: false,
            look: Look::Light,
            compact: false,
            browse_categories: false,
        }
    }
}

impl Settings {
    fn file() -> PathBuf {
        sonem_core::data_dir().join("settings.json")
    }

    /// A missing or damaged file means defaults, never a failed start.
    pub fn load() -> Self {
        let mut s: Self = std::fs::read_to_string(Self::file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        s.volume = if s.volume.is_finite() { s.volume.clamp(0.0, 1.0) } else { 0.8 };
        s
    }

    /// Written beside the old file and swapped in, so a power cut leaves one of the two.
    pub fn save(&self) {
        let f = Self::file();
        let tmp = f.with_extension("json.tmp");
        if let Ok(t) = serde_json::to_string_pretty(self) {
            let ok = std::fs::write(&tmp, t).is_ok();
            #[cfg(unix)]
            {
                // It may hold access keys: only for this user.
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
            }
            if ok {
                let _ = std::fs::rename(&tmp, &f);
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Page {
    Libraries,
    Look,
    Index,
    Ai,
    Playback,
    Updates,
    Shortcuts,
}

pub const PAGES: [(Page, &str); 7] = [
    (Page::Libraries, "Libraries"),
    (Page::Look, "Look"),
    (Page::Index, "Indexing"),
    (Page::Ai, "Local AI"),
    (Page::Playback, "Playback"),
    (Page::Updates, "Updates"),
    (Page::Shortcuts, "Shortcuts"),
];

const KEYS: &[(&str, &str)] = &[
    ("Up / Down", "Previous / next sound"),
    ("Space", "Play / pause"),
    ("Ctrl+Shift+Space", "Play a random sound from the results"),
    ("Escape", "Let go of the selected part, else stop"),
    ("Ctrl+L", "Loop on / off"),
    ("Ctrl+C", "Copy the sound file (paste it in a folder, Premiere…)"),
    ("Ctrl+F or Ctrl+K", "Search"),
    ("Alt+Backspace", "Clear search and filters"),
    ("Alt+Left", "Back from similar sounds"),
    ("Ctrl+D", "Star / unstar"),
    ("Ctrl+Shift+F", "Show favorites only"),
    ("Ctrl+B", "Show / hide the sidebar"),
    ("Ctrl+O", "Add library folders"),
    ("Ctrl+,", "Settings"),
    ("Ctrl+Plus / Minus / 0", "Zoom in / out / reset"),
    ("F11", "Full screen"),
];

/// Files that could not be read, re-read from the catalog now and then.
#[derive(Default)]
pub struct Unreadable {
    list: Vec<(i64, String, String)>,
    at: Option<Instant>,
}

impl App {
    pub fn settings_window(&mut self, ctx: &egui::Context) {
        let Some(mut page) = self.settings_page else { return };
        let mut open = true;
        egui::Window::new("Settings")
            .open(&mut open)
            .collapsible(false)
            .default_size([660.0, 520.0])
            .default_pos(ctx.screen_rect().center() - Vec2::new(330.0, 280.0))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    for (p, name) in PAGES {
                        ui.selectable_value(&mut page, p, name);
                    }
                });
                ui.separator();
                egui::ScrollArea::vertical().auto_shrink([false, false]).max_height(470.0).show(ui, |ui| match page {
                    Page::Libraries => self.page_libraries(ui, ctx),
                    Page::Look => self.page_look(ui, ctx),
                    Page::Index => self.page_index(ui, ctx),
                    Page::Ai => self.page_ai(ui, ctx),
                    Page::Playback => self.page_playback(ui),
                    Page::Updates => self.page_updates(ui, ctx),
                    Page::Shortcuts => {
                        egui::Grid::new("keys").num_columns(2).spacing([24.0, 6.0]).show(ui, |ui| {
                            for (k, what) in KEYS {
                                ui.label(RichText::new(os::keys(k)).strong());
                                ui.label(*what);
                                ui.end_row();
                            }
                        });
                    }
                });
            });
        self.settings_page = open.then_some(page);
        if !open {
            self.remove_ask = None;
        }
    }

    fn page_libraries(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.horizontal(|ui| {
            if ui.button("+ Add folders").clicked() {
                self.pick_folders(ctx);
            }
            ui.label(RichText::new("All subfolders are included. You can also drop folders on the window.").small().weak());
        });
        ui.add_space(6.0);
        let busy = self.prog.running.load(Relaxed);
        for l in self.data.libs.clone() {
            ui.group(|ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&l.name).strong());
                    ui.label(RichText::new(format!("{} sounds, {} indexed", l.sounds, l.analyzed)).weak());
                    if !std::path::Path::new(&l.path).is_dir() {
                        ui.label(RichText::new("offline").color(WARN)).on_hover_text("The drive or folder is not reachable. Its records are kept.");
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if self.remove_ask == Some(l.id) {
                            if ui.button("Cancel").clicked() {
                                self.remove_ask = None;
                            }
                            if ui.button(RichText::new("Remove from Sonem").color(WARN)).clicked() {
                                self.remove_ask = None;
                                self.facets.lib = None;
                                self.facets.folder = None;
                                let _ = self.tx.send(Req::RemoveLibrary(l.id));
                                self.request(true);
                            }
                            ui.label(RichText::new("Files stay on disk. Stars and tags are lost.").small().weak());
                        } else {
                            let r = ui.add_enabled(!busy, egui::Button::new("Remove"));
                            if r.on_disabled_hover_text("Pause indexing first").clicked() {
                                self.remove_ask = Some(l.id);
                            }
                            if ui.button("Open folder").clicked() {
                                os::open(&l.path);
                            }
                        }
                    });
                });
                ui.label(RichText::new(&l.path).small().weak());
            });
        }
        if self.data.libs.is_empty() {
            ui.label(RichText::new("No libraries yet.").weak());
        }
    }

    fn page_look(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let before = self.set.look;
        ui.horizontal(|ui| {
            for (l, name) in LOOKS {
                ui.selectable_value(&mut self.set.look, l, name);
            }
        });
        if self.set.look != before {
            self.apply_theme(ctx);
        }
        ui.add_space(6.0);
        ui.checkbox(&mut self.set.compact, "Smaller rows, so more sounds fit");
        ui.checkbox(&mut self.set.sidebar, "Show the browse panel");
    }

    fn page_index(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let busy = self.prog.running.load(Relaxed);
        ui.label("Finds new and changed files and analyses their sound. It resumes where it stopped.");
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if busy {
                if ui.button("Pause").clicked() {
                    self.prog.stop.store(true, Relaxed);
                }
                let (d, t) = (self.prog.done.load(Relaxed), self.prog.total.load(Relaxed));
                ui.label(RichText::new(format!("{}  {d}/{t}", self.prog.stage())).weak());
            } else if ui.button("Index now").clicked() {
                self.start_index(ctx);
            }
        });
        if self.unreadable.at.map_or(true, |t| t.elapsed() > Duration::from_secs(3)) {
            self.unreadable.at = Some(Instant::now());
            self.unreadable.list = self.db.as_ref().and_then(|d| d.unreadable().ok()).unwrap_or_default();
        }
        ui.add_space(10.0);
        let n = self.unreadable.list.len();
        if n == 0 {
            ui.label(RichText::new("Every indexed file could be read.").weak());
            return;
        }
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("{n} files could not be read")).strong());
            if ui.add_enabled(!busy, egui::Button::new("Try them again")).clicked() {
                self.retry_unreadable(ctx);
            }
        });
        for (_, why, path) in self.unreadable.list.iter().take(200) {
            let name = std::path::Path::new(path).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
            ui.label(RichText::new(name)).on_hover_text(path);
            ui.label(RichText::new(why).small().weak());
        }
    }

    fn page_playback(&mut self, ui: &mut egui::Ui) {
        ui.checkbox(&mut self.set.autoplay, "Play a sound when it is selected");
        ui.checkbox(&mut self.set.stop_on_drag, "Stop playing when a file is dragged out");
        ui.checkbox(&mut self.set.pause_in_background, "Pause when another program comes to the front");
        ui.horizontal(|ui| {
            ui.label("Volume");
            ui.add(egui::Slider::new(&mut self.set.volume, 0.0..=1.0).show_value(false));
        });
        ui.add_space(10.0);
        ui.label(RichText::new("Cut parts").strong());
        ui.label("A part you drag out of the waveform is saved here. Your projects use these files, so keep them.");
        let dir = self.clip_dir();
        ui.label(RichText::new(dir.display().to_string()).small().weak());
        ui.horizontal(|ui| {
            if ui.button("Change…").clicked() {
                if let Some(d) = rfd::FileDialog::new().set_directory(&dir).pick_folder() {
                    self.set.clip_dir = d.display().to_string();
                }
            }
            if ui.add_enabled(dir.is_dir(), egui::Button::new("Open folder")).clicked() {
                os::open(&dir.to_string_lossy());
            }
        });
    }

    fn page_updates(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.label(RichText::new(format!("Sonem {}", sonem_core::update::CURRENT)).strong());
        ui.checkbox(&mut self.set.auto_update, "Download and install updates automatically");
        ui.label(RichText::new("A downloaded update is installed when Sonem closes, or right away with Restart.").small().weak());
        ui.add_space(6.0);
        let st = self.upd.lock().unwrap().clone();
        let text = match &st {
            Upd::Idle => String::new(),
            Upd::Checking => "Checking GitHub…".into(),
            Upd::Downloading(v) => format!("Downloading {v}…"),
            Upd::Ready(v) => format!("{v} is ready to install."),
            Upd::Available(v) => format!("{v} is out. Sonem cannot replace itself in this folder{}", if cfg!(target_os = "macos") { "; move it to Applications." } else { "." }),
            Upd::Failed(e) => format!("Could not update: {e}"),
            Upd::Latest => "This is the newest version.".into(),
        };
        ui.label(text);
        if let Upd::Ready(_) = st {
            if ui.button("Restart and update").clicked() {
                self.restart_into_update(ctx);
            }
        } else if let Upd::Available(_) = st {
            if ui.button("Open the download page").clicked() {
                os::open(sonem_core::update::PAGE);
            }
        } else if ui.button("Check now").clicked() {
            self.check_update(ctx);
        }
    }
}
