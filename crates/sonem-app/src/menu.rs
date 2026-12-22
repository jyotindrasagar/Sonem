//! Menu bar and keyboard shortcuts. Both run the same `Act`s, so a menu entry
//! and its shortcut can never behave differently.

use super::*;
use egui::{Key, KeyboardShortcut, Modifiers};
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

const CS: Modifiers = Modifiers { alt: false, ctrl: false, shift: true, mac_cmd: false, command: true };

/// Shortcuts that work anywhere, also while typing a search.
const GLOBAL: &[(Modifiers, Key, Act)] = &[
    // The ones with more modifiers first: egui lets Ctrl+F match Ctrl+Shift+F.
    (CS, Key::Space, Act::Random),
    (CS, Key::F, Act::Favorites),
    (Modifiers::COMMAND, Key::F, Act::Search),
    (Modifiers::COMMAND, Key::K, Act::Search),
    (Modifiers::COMMAND, Key::O, Act::AddFolders),
    (Modifiers::COMMAND, Key::Comma, Act::Settings(Page::Libraries)),
    (Modifiers::COMMAND, Key::L, Act::Loop),
    (Modifiers::COMMAND, Key::D, Act::Star),
    (Modifiers::COMMAND, Key::B, Act::Sidebar),
    (Modifiers::ALT, Key::Backspace, Act::ClearAll),
    (Modifiers::ALT, Key::ArrowLeft, Act::Back),
    (Modifiers::NONE, Key::F11, Act::FullScreen),
];

impl App {
    pub fn shortcuts(&mut self, ctx: &egui::Context) {
        for (m, k, act) in GLOBAL {
            if ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(*m, *k))) {
                self.act(ctx, *act);
            }
        }
        if ctx.input(|i| i.pointer.button_clicked(egui::PointerButton::Extra1)) {
            self.back(); // the mouse's own Back button
        }
        if ctx.wants_keyboard_input() {
            return;
        }
        // Windows turns Ctrl+C into a copy event rather than a key press.
        if ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy))) {
            self.act(ctx, Act::Copy);
        }
        let (space, esc) = ctx.input(|i| (i.key_pressed(Key::Space), i.key_pressed(Key::Escape)));
        if space {
            self.act(ctx, Act::PlayPause);
        }
        if esc && self.clip.is_some() {
            self.clip = None;
        } else if esc {
            self.act(ctx, Act::Stop);
        }
    }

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
        let has_sel = self.selected().is_some();
        let crash = sonem_core::data_dir().join("crash.log");
        let mut item = |ui: &mut egui::Ui, on: bool, text: &str, keys: &str, act: Act| {
            if ui.add_enabled(on, egui::Button::new(text).shortcut_text(os::keys(keys))).clicked() {
                hit = Some(act);
                ui.close_menu();
            }
        };
        let tick = |on: bool, t: &str| if on { format!("✔ {t}") } else { t.to_string() };
        egui::menu::bar(ui, |ui| {
            ui.menu_button("File", |ui| {
                ui.set_min_width(230.0);
                item(ui, true, "Add library folders…", "Ctrl+O", Act::AddFolders);
                item(ui, true, "Libraries…", "", Act::Settings(Page::Libraries));
                item(ui, true, "Index now", "", Act::Index);
                item(ui, true, "Describe sounds with AI…", "", Act::Settings(Page::Ai));
                ui.separator();
                item(ui, true, "Settings", "Ctrl+,", Act::Settings(Page::Libraries));
                ui.separator();
                item(ui, true, "Exit", "", Act::Exit);
            });
            ui.menu_button("Edit", |ui| {
                ui.set_min_width(230.0);
                item(ui, has_sel, "Copy file", "Ctrl+C", Act::Copy);
                item(ui, has_sel, &format!("Show in {}", os::FILES), "", Act::Reveal);
                item(ui, has_sel, "Star / unstar", "Ctrl+D", Act::Star);
                item(ui, has_sel, "Details and tags…", "", Act::Tags);
                ui.separator();
                item(ui, true, "Search", "Ctrl+F", Act::Search);
                item(ui, true, "Clear search and filters", "Alt+Backspace", Act::ClearAll);
            });
            ui.menu_button("Playback", |ui| {
                ui.set_min_width(260.0);
                item(ui, has_sel, "Play / pause", "Space", Act::PlayPause);
                item(ui, true, "Play a random sound", "Ctrl+Shift+Space", Act::Random);
                item(ui, true, "Stop", "Escape", Act::Stop);
                item(ui, has_sel, "Find similar sounds", "", Act::Similar);
                item(ui, !self.sims.is_empty(), "Back from similar", "Alt+Left", Act::Back);
                ui.separator();
                item(ui, true, &tick(self.set.looping, "Loop"), "Ctrl+L", Act::Loop);
                ui.checkbox(&mut self.set.autoplay, "Play when selected");
                ui.checkbox(&mut self.set.stop_on_drag, "Stop when dragging a file");
                ui.checkbox(&mut self.set.pause_in_background, "Pause in the background");
            });
            ui.menu_button("View", |ui| {
                ui.set_min_width(230.0);
                item(ui, true, &tick(self.facets.fav, "Starred only"), "Ctrl+Shift+F", Act::Favorites);
                item(ui, true, &tick(self.set.sidebar, "Browse panel"), "Ctrl+B", Act::Sidebar);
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
                item(ui, true, &tick(self.set.on_top, "Always on top"), "", Act::OnTop);
                item(ui, true, "Full screen", "F11", Act::FullScreen);
            });
            ui.menu_button("Help", |ui| {
                ui.set_min_width(200.0);
                item(ui, true, "Keyboard shortcuts", "", Act::Settings(Page::Shortcuts));
                item(ui, true, "Guide for AI assistants", "", Act::Guide);
                item(ui, crash.exists(), "Show crash log", "", Act::CrashLog);
                ui.separator();
                item(ui, true, "Check for updates", "", Act::CheckUpdate);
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
