//! Menu bar and keyboard shortcuts. Both run the same `Act`s, so a menu entry
//! and its shortcut can never behave differently. The keys are in `keys.rs`.

use super::*;
use settings::Page;

#[derive(Clone, Copy, PartialEq)]
pub enum Act {
    AddFolders,
    Index,
    Settings(Page),
    Exit,
    Copy,
    Reveal,
    Search,
    ClearAll,
    PlayPause,
    Next,
    Prev,
    Random,
    Stop,
    Loop,
    Similar,
    Back,
    Star,
    Tags,
    Favorites,
    Sidebar,
    OnTop,
    FullScreen,
    CrashLog,
    Guide,
    CheckUpdate,
}

impl App {
    pub fn act(&mut self, ctx: &egui::Context, act: Act) {
        match act {
            Act::AddFolders => self.pick_folders(ctx),
            Act::Index => self.start_index(ctx),
            Act::Settings(p) => self.settings_page = Some(p),
            Act::Exit => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Act::Copy => {
                if let Err(e) = self.copy_file() {
                    self.log.lock().unwrap().push(format!("could not copy: {e:#}"));
                }
            }
            Act::Reveal => self.reveal(),
            Act::Search => self.focus_search = true,
            Act::ClearAll => {
                self.text.clear();
                self.facets = Facets::default();
                self.request(true);
            }
            Act::PlayPause => self.play_pause(),
            Act::Next => self.step(1),
            Act::Prev => self.step(-1),
            Act::Random => self.random(),
            Act::Stop => self.player.stop(),
            Act::Loop => self.set_loop(!self.set.looping),
            Act::Similar => {
                if let Some(id) = self.selected().map(|s| s.id) {
                    self.similar(id);
                }
            }
            Act::Back => self.back(),
            Act::Star => {
                if let Some(on) = self.selected().map(|s| !s.favorite) {
                    self.star(on);
                }
            }
            Act::Tags => self.view.tags = self.selected().map(|s| s.id),
            Act::Favorites => self.facets.fav = !self.facets.fav,
            Act::Sidebar => self.set.sidebar = !self.set.sidebar,
            Act::OnTop => {
                self.set.on_top = !self.set.on_top;
                self.apply_on_top(ctx);
            }
            Act::FullScreen => {
                let on = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!on));
            }
            Act::CrashLog => open_text(&sonem_core::data_dir().join("crash.log")),
            Act::Guide => {
                if let Ok(p) = sonem_core::update::guide() {
                    open_text(&p);
                }
            }
            Act::CheckUpdate => {
                self.check_update(ctx);
                self.settings_page = Some(Page::Updates);
            }
        }
    }

    pub fn menu_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let mut hit = None;
        let shortcuts = self.set.keys.clone();
        let has_sel = self.selected().is_some();
        let crash = sonem_core::data_dir().join("crash.log");
        let mut item = |ui: &mut egui::Ui, on: bool, text: &str, act: Act| {
            if ui.add_enabled(on, egui::Button::new(text).shortcut_text(keys::text(&shortcuts, act))).clicked() {
                hit = Some(act);
                ui.close_menu();
            }
        };
        let tick = |on: bool, t: &str| if on { format!("✔ {t}") } else { t.to_string() };
        egui::menu::bar(ui, |ui| {
            ui.menu_button("File", |ui| {
                ui.set_min_width(230.0);
                item(ui, true, "Add library folders…", Act::AddFolders);
                item(ui, true, "Libraries…", Act::Settings(Page::Libraries));
                item(ui, true, "Index now", Act::Index);
                item(ui, true, "Describe sounds with AI…", Act::Settings(Page::Ai));
                ui.separator();
                item(ui, true, "Settings", Act::Settings(Page::Libraries));
                ui.separator();
                item(ui, true, "Exit", Act::Exit);
            });
            ui.menu_button("Edit", |ui| {
                ui.set_min_width(230.0);
                item(ui, has_sel, "Copy file", Act::Copy);
                item(ui, has_sel, &format!("Show in {}", os::FILES), Act::Reveal);
                item(ui, has_sel, "Star / unstar", Act::Star);
                item(ui, has_sel, "Details and tags…", Act::Tags);
                ui.separator();
                item(ui, true, "Search", Act::Search);
                item(ui, true, "Clear search and filters", Act::ClearAll);
            });
            ui.menu_button("Playback", |ui| {
                ui.set_min_width(260.0);
                item(ui, has_sel, "Play / pause", Act::PlayPause);
                item(ui, true, "Play a random sound", Act::Random);
                item(ui, true, "Stop", Act::Stop);
                item(ui, has_sel, "Find similar sounds", Act::Similar);
                item(ui, !self.sims.is_empty(), "Back from similar", Act::Back);
                ui.separator();
                item(ui, true, &tick(self.set.looping, "Loop"), Act::Loop);
                ui.checkbox(&mut self.set.autoplay, "Play when selected");
                ui.checkbox(&mut self.set.stop_on_drag, "Stop when dragging a file");
                ui.checkbox(&mut self.set.pause_in_background, "Pause in the background");
            });
            ui.menu_button("View", |ui| {
                ui.set_min_width(230.0);
                item(ui, true, &tick(self.facets.fav, "Starred only"), Act::Favorites);
                item(ui, true, &tick(self.set.sidebar, "Browse panel"), Act::Sidebar);
                ui.separator();
                for (l, name) in settings::LOOKS {
                    if ui.radio(self.set.look == l, if l == settings::Look::Windows { "Look: same as the system".into() } else { format!("{name} look") }).clicked() {
                        self.set.look = l;
                        self.apply_theme(ctx);
                        ui.close_menu();
                    }
                }
                ui.checkbox(&mut self.set.compact, "Smaller rows");
                ui.separator();
                egui::gui_zoom::zoom_menu_buttons(ui);
                ui.separator();
                item(ui, true, &tick(self.set.on_top, "Always on top"), Act::OnTop);
                item(ui, true, "Full screen", Act::FullScreen);
            });
            ui.menu_button("Help", |ui| {
                ui.set_min_width(200.0);
                item(ui, true, "Keyboard shortcuts", Act::Settings(Page::Shortcuts));
                item(ui, true, "Guide for AI assistants", Act::Guide);
                item(ui, crash.exists(), "Show crash log", Act::CrashLog);
                ui.separator();
                item(ui, true, "Check for updates", Act::CheckUpdate);
                ui.checkbox(&mut self.set.auto_update, "Update automatically");
                ui.separator();
                ui.label(RichText::new(format!("Sonem {}", sonem_core::update::CURRENT)).weak());
            });
        });
        if let Some(a) = hit {
            self.act(ctx, a);
        }
    }
}

fn open_text(p: &std::path::Path) {
    os::open_text(p);
}
