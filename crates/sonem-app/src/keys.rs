//! Keyboard shortcuts: what each action listens to, changing that, and
//! writing it to or reading it from a file.

use super::*;
use egui::{Event, Key, Modifiers};
use settings::Page;
use std::collections::BTreeMap;

/// Shortcuts that differ from the defaults, by action id. An empty list means none.
pub type Keys = BTreeMap<String, Vec<String>>;

/// Action, id used in files, what it does, default shortcuts.
pub const ACTIONS: &[(Act, &str, &str, &[&str])] = &[
    (Act::PlayPause, "play-pause", "Play / pause", &["Space"]),
    (Act::Stop, "stop", "Let go of the selected part, else stop", &["Escape"]),
    (Act::Next, "next", "Next sound", &["Down"]),
    (Act::Prev, "previous", "Previous sound", &["Up"]),
    (Act::Random, "random", "Play a random sound from the results", &["Ctrl+Shift+Space"]),
    (Act::Loop, "loop", "Loop on / off", &["Ctrl+L"]),
    (Act::Copy, "copy", "Copy the sound, or its selected part, as a file", &["Ctrl+C"]),
    (Act::Reveal, "show-in-folder", "Show the file in its folder", &["Ctrl+E"]),
    (Act::Star, "star", "Star / unstar", &["Ctrl+D"]),
    (Act::Tags, "details", "Details and tags", &["Ctrl+I"]),
    (Act::Similar, "find-similar", "Find similar sounds", &["Ctrl+S"]),
    (Act::Back, "back", "Back from similar sounds", &["Alt+Left"]),
    (Act::Search, "search", "Go to the search box", &["Ctrl+F", "Ctrl+K"]),
    (Act::ClearAll, "clear", "Clear the search and all filters", &["Alt+Backspace"]),
    (Act::Favorites, "starred-only", "Show starred sounds only", &["Ctrl+Shift+F"]),
    (Act::Sidebar, "browse-panel", "Show / hide the browse panel", &["Ctrl+B"]),
    (Act::AddFolders, "add-folders", "Add library folders", &["Ctrl+O"]),
    (Act::Index, "index", "Index now", &[]),
    (Act::Settings(Page::Libraries), "settings", "Settings", &["Ctrl+,"]),
    (Act::OnTop, "always-on-top", "Keep the window on top", &[]),
    (Act::FullScreen, "full-screen", "Full screen", &["F11"]),
];

/// Always the same, listed so nobody has to guess.
const FIXED: &[(&str, &str)] = &[("Ctrl+Plus / Minus / 0", "Zoom in / out / reset"), ("Down in the search box", "Go to the results"), ("Back button of the mouse", "Back from similar sounds")];

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Combo {
    pub command: bool,
    pub alt: bool,
    pub shift: bool,
    pub key: Key,
}

impl Combo {
    fn new(m: Modifiers, key: Key) -> Combo {
        Combo { command: m.command || m.ctrl, alt: m.alt, shift: m.shift, key }
    }

    pub fn parse(s: &str) -> Option<Combo> {
        let mut c = Combo { command: false, alt: false, shift: false, key: Key::Space };
        let s = s.trim();
        // The key itself may be a plus sign.
        let (mods, key) = match s.strip_suffix("++") {
            Some(m) => (m, "Plus"),
            None => s.rsplit_once('+').filter(|(_, k)| !k.is_empty()).unwrap_or(("", s)),
        };
        for m in mods.split('+').map(|m| m.trim().to_lowercase()).filter(|m| !m.is_empty()) {
            match m.as_str() {
                "ctrl" | "control" | "cmd" | "command" => c.command = true,
                "alt" | "option" => c.alt = true,
                "shift" => c.shift = true,
                _ => return None,
            }
        }
        let k = key.trim();
        let k = match k.to_lowercase().as_str() {
            "esc" => "Escape".to_string(),
            "del" => "Delete".into(),
            "return" => "Enter".into(),
            l if l.len() == 1 => l.to_uppercase(),
            _ => {
                let mut c = k.chars();
                c.next().map(|f| f.to_uppercase().collect::<String>()).unwrap_or_default() + c.as_str()
            }
        };
        c.key = Key::from_name(&k)?;
        Some(c)
    }

    /// As stored in files. `os::keys` turns it into what this system calls it.
    pub fn text(&self) -> String {
        let k = match self.key {
            Key::Comma => ",",
            Key::Period => ".",
            Key::Slash => "/",
            Key::Semicolon => ";",
            k => k.name(),
        };
        format!("{}{}{}{k}", if self.command { "Ctrl+" } else { "" }, if self.alt { "Alt+" } else { "" }, if self.shift { "Shift+" } else { "" })
    }

    /// Why this combination cannot be a shortcut.
    pub fn refuse(&self) -> Option<&'static str> {
        match self.key {
            Key::V if self.command && !self.alt && !self.shift => Some("is needed for pasting text"),
            Key::Plus | Key::Minus | Key::Equals | Key::Num0 if self.command => Some("is needed for zooming"),
            Key::Tab => Some("is needed to move between buttons"),
            Key::F4 if self.alt => Some("closes the window"),
            _ => None,
        }
    }

    /// Works while a text field has the keyboard: not the ones that edit or type text.
    fn while_typing(&self) -> bool {
        use Key::*;
        if matches!(self.key, F1 | F2 | F3 | F4 | F5 | F6 | F7 | F8 | F9 | F10 | F11 | F12) {
            return true;
        }
        (self.alt && !self.command) || self.command && !self.alt && !matches!(self.key, A | C | X | Y | Z | ArrowLeft | ArrowRight | ArrowUp | ArrowDown | Home | End | Backspace | Delete | Enter)
    }
}

pub fn of(keys: &Keys, act: Act) -> Vec<Combo> {
    let Some((_, id, _, default)) = ACTIONS.iter().find(|a| a.0 == act) else { return vec![] };
    match keys.get(*id) {
        Some(l) => l.iter().filter_map(|s| Combo::parse(s)).collect(),
        None => default.iter().filter_map(|s| Combo::parse(s)).collect(),
    }
}

/// The first shortcut of an action, for menus; empty when it has none.
pub fn text(keys: &Keys, act: Act) -> String {
    of(keys, act).first().map(|c| os::keys(&c.text())).unwrap_or_default()
}

/// Store a list for an action; the default is stored as nothing.
fn put(keys: &mut Keys, act: Act, list: &[Combo]) {
    let Some((_, id, _, default)) = ACTIONS.iter().find(|a| a.0 == act) else { return };
    let list: Vec<String> = list.iter().map(Combo::text).collect();
    if list.iter().eq(default.iter()) { keys.remove(*id); } else { keys.insert(id.to_string(), list); }
}

/// Give a combination to an action. Returns the action that lost it.
fn assign(keys: &mut Keys, act: Act, slot: usize, c: Combo) -> Option<&'static str> {
    let mut lost = None;
    for (other, _, label, _) in ACTIONS {
        let had = of(keys, *other);
        if *other != act && had.contains(&c) {
            put(keys, *other, &had.into_iter().filter(|x| *x != c).collect::<Vec<_>>());
            lost = Some(*label);
        }
    }
    let mut mine = of(keys, act);
    if slot < mine.len() { mine[slot] = c } else { mine.push(c) }
    let mut seen: Vec<Combo> = vec![];
    for c in mine {
        if !seen.contains(&c) { seen.push(c) }
    }
    put(keys, act, &seen);
    lost
}

pub fn to_json(keys: &Keys) -> String {
    let all: BTreeMap<&str, Vec<String>> = ACTIONS.iter().map(|a| (a.1, of(keys, a.0).iter().map(Combo::text).collect())).collect();
    serde_json::to_string_pretty(&serde_json::json!({ "app": "Sonem", "file": "shortcuts", "version": 1, "shortcuts": all })).unwrap_or_default()
}

/// A plain list to read or print.
pub fn to_text(keys: &Keys) -> String {
    let mut o = String::from("Sonem keyboard shortcuts\r\n\r\n");
    for (act, _, label, _) in ACTIONS {
        let k: Vec<String> = of(keys, *act).iter().map(|c| os::keys(&c.text())).collect();
        o.push_str(&format!("{:<28}{label}\r\n", if k.is_empty() { "(none)".into() } else { k.join(" or ") }));
    }
    for (k, label) in FIXED {
        o.push_str(&format!("{:<28}{label}\r\n", os::keys(k)));
    }
    o
}

/// Read an exported file. Actions it does not name keep what they have now.
/// Returns the new shortcuts and what had to be skipped.
pub fn from_json(text: &str, now: &Keys) -> Result<(Keys, Vec<String>), String> {
    let v: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| format!("this is not a shortcut file ({e})"))?;
    let map = v["shortcuts"].as_object().ok_or("this is not a Sonem shortcut file")?;
    let (mut keys, mut skipped) = (now.clone(), vec![]);
    let mut taken: Vec<Combo> = vec![];
    // Free everything the file sets first, so that swapped keys do not fight.
    for (act, id, ..) in ACTIONS {
        if map.contains_key(*id) { put(&mut keys, *act, &[]) }
    }
    for (id, list) in map {
        let Some((act, ..)) = ACTIONS.iter().find(|a| a.1 == id) else {
            skipped.push(format!("unknown action \"{id}\""));
            continue;
        };
        let one = list.as_str().map(|s| vec![s]);
        for s in one.or_else(|| list.as_array().map(|l| l.iter().filter_map(|s| s.as_str()).collect())).unwrap_or_default() {
            match Combo::parse(s) {
                Some(c) if c.refuse().is_none() && !taken.contains(&c) => {
                    taken.push(c);
                    assign(&mut keys, *act, usize::MAX, c);
                }
                Some(c) if taken.contains(&c) => skipped.push(format!("\"{s}\" is there twice")),
                _ => skipped.push(format!("\"{s}\" cannot be used")),
            }
        }
    }
    Ok((keys, skipped))
}

/// A shortcut waiting for the user to press it: the action, and which of its shortcuts.
#[derive(Clone, Copy, PartialEq)]
pub struct Waiting(pub Act, pub usize);

impl App {
    /// Run whatever was pressed.
    pub fn shortcuts(&mut self, ctx: &egui::Context) {
        if self.key_wait.is_some() {
            self.catch_shortcut(ctx);
            return;
        }
        let typing = ctx.wants_keyboard_input();
        let keys = &self.set.keys;
        let mut hits: Vec<Act> = vec![];
        ctx.input_mut(|i| {
            let m = i.modifiers;
            i.events.retain(|e| {
                let (c, repeat) = match e {
                    Event::Key { key, pressed: true, repeat, modifiers, .. } => (Combo::new(*modifiers, *key), *repeat),
                    // The window library turns these two into events of their own.
                    Event::Copy => (Combo { command: true, alt: m.alt, shift: m.shift, key: Key::C }, false),
                    Event::Cut => (Combo { command: true, alt: m.alt, shift: m.shift, key: Key::X }, false),
                    _ => return true,
                };
                if typing && !c.while_typing() {
                    return true;
                }
                let Some((act, ..)) = ACTIONS.iter().find(|a| of(keys, a.0).contains(&c)) else { return true };
                // Holding a key runs through the list, but must not flicker play and pause.
                if !repeat || matches!(act, Act::Next | Act::Prev) {
                    hits.push(*act);
                }
                false
            });
        });
        for act in hits {
            if act == Act::Stop && self.clip.is_some() { self.clip = None } else { self.act(ctx, act) }
        }
        if ctx.input(|i| i.pointer.button_clicked(egui::PointerButton::Extra1)) {
            self.back(); // the mouse's own Back button
        }
    }

    fn catch_shortcut(&mut self, ctx: &egui::Context) {
        let Some(Waiting(act, slot)) = self.key_wait else { return };
        let m = ctx.input(|i| i.modifiers);
        let mut got = None;
        ctx.input_mut(|i| {
            i.events.retain(|e| {
                match e {
                    Event::Key { key, pressed: true, modifiers, .. } => got = got.or(Some(Combo::new(*modifiers, *key))),
                    Event::Copy => got = got.or(Some(Combo { command: true, alt: m.alt, shift: m.shift, key: Key::C })),
                    Event::Cut => got = got.or(Some(Combo { command: true, alt: m.alt, shift: m.shift, key: Key::X })),
                    Event::Paste(_) => got = got.or(Some(Combo { command: true, alt: false, shift: false, key: Key::V })),
                    Event::Text(_) | Event::Key { .. } => {}
                    _ => return true,
                }
                false
            });
        });
        let Some(c) = got else { return };
        self.key_wait = None;
        // Escape leaves everything as it was, except where Escape itself is wanted.
        if c.key == Key::Escape && act != Act::Stop {
            return;
        }
        self.key_note = self.give_key(act, slot, c);
    }

    /// Assign and say what happened.
    fn give_key(&mut self, act: Act, slot: usize, c: Combo) -> String {
        let t = os::keys(&c.text());
        if let Some(why) = c.refuse() {
            return format!("{t} {why}. Choose another one.");
        }
        match assign(&mut self.set.keys, act, slot, c) {
            Some(lost) => format!("{t} was used for \"{lost}\", which no longer has it."),
            None => String::new(),
        }
    }

    pub fn page_shortcuts(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Click a shortcut, then press the new keys. Escape cancels.").weak());
        ui.horizontal(|ui| {
            if ui.button("Export…").on_hover_text("Save them to a file, for another PC or as a list to print").clicked() {
                self.export_dialog();
            }
            if ui.button("Import…").on_hover_text("Use the shortcuts from an exported file").clicked() {
                if let Some(f) = rfd::FileDialog::new().add_filter("Shortcut file", &["json"]).pick_file() {
                    self.key_note = self.import_keys(&f);
                }
            }
            if ui.add_enabled(!self.set.keys.is_empty(), egui::Button::new("Reset all")).clicked() {
                self.set.keys.clear();
                self.key_note.clear();
            }
        });
        if !self.key_note.is_empty() {
            ui.label(RichText::new(&self.key_note).color(WARN));
        }
        ui.add_space(6.0);
        let mut change: Option<(Act, Vec<Combo>)> = None;
        egui::Grid::new("keys").num_columns(2).spacing([24.0, 7.0]).show(ui, |ui| {
            for (act, id, label, _) in ACTIONS {
                ui.label(*label);
                ui.horizontal(|ui| {
                    let list = of(&self.set.keys, *act);
                    for slot in 0..=list.len() {
                        let waiting = self.key_wait == Some(Waiting(*act, slot));
                        let t = match list.get(slot) {
                            _ if waiting => RichText::new("Press keys…").color(WARN),
                            Some(c) => RichText::new(os::keys(&c.text())).strong(),
                            None if slot == 0 => RichText::new("None").weak(),
                            None => RichText::new("+").weak(),
                        };
                        let r = ui.push_id((*id, slot), |ui| ui.button(t)).inner;
                        let r = if slot == list.len() && slot > 0 { r.on_hover_text("Add a second shortcut") } else { r };
                        if r.clicked() {
                            self.key_wait = if waiting { None } else { Some(Waiting(*act, slot)) };
                            self.key_note.clear();
                            r.surrender_focus(); // or Space would press the button again
                        }
                        if slot < list.len() && !waiting && ui.push_id((*id, slot, "x"), |ui| ui.small_button("×")).inner.on_hover_text("Remove this shortcut").clicked() {
                            let mut l = list.clone();
                            l.remove(slot);
                            change = Some((*act, l));
                        }
                    }
                    if self.set.keys.contains_key(*id) && ui.push_id((*id, "reset"), |ui| ui.small_button("Reset")).inner.clicked() {
                        // The default may meanwhile belong to something else: take it back.
                        let d: Vec<Combo> = ACTIONS.iter().find(|a| a.0 == *act).unwrap().3.iter().filter_map(|s| Combo::parse(s)).collect();
                        change = Some((*act, d));
                    }
                });
                ui.end_row();
            }
            for (k, label) in FIXED {
                ui.label(RichText::new(*label).weak());
                ui.label(RichText::new(os::keys(k)).weak());
                ui.end_row();
            }
        });
        if let Some((act, list)) = change {
            self.key_wait = None;
            put(&mut self.set.keys, act, &[]);
            self.key_note.clear();
            for c in &list {
                let n = self.give_key(act, usize::MAX, *c);
                if !n.is_empty() { self.key_note = n }
            }
        }
    }

    fn export_dialog(&mut self) {
        let f = rfd::FileDialog::new().set_file_name("Sonem shortcuts.json").add_filter("Shortcut file (can be imported)", &["json"]).add_filter("List to read or print", &["txt"]).save_file();
        if let Some(f) = f {
            self.key_note = self.export_keys(&f);
        }
    }

    pub fn export_keys(&self, f: &std::path::Path) -> String {
        let list = f.extension().is_some_and(|e| e.eq_ignore_ascii_case("txt"));
        match std::fs::write(f, if list { to_text(&self.set.keys) } else { to_json(&self.set.keys) }) {
            Ok(()) => format!("Saved to {}", f.display()),
            Err(e) => format!("Could not save: {e}"),
        }
    }

    pub fn import_keys(&mut self, f: &std::path::Path) -> String {
        match std::fs::read_to_string(f).map_err(|e| e.to_string()).and_then(|t| from_json(&t, &self.set.keys)) {
            Ok((k, skipped)) => {
                self.set.keys = k;
                if skipped.is_empty() { "Shortcuts imported.".into() } else { format!("Shortcuts imported, except: {}.", skipped.join(", ")) }
            }
            Err(e) => format!("Nothing changed: {e}."),
        }
    }

    /// `keys …` on the control channel.
    pub fn keys_cmd(&mut self, arg: &str) -> String {
        let (verb, rest) = arg.split_once(' ').unwrap_or((arg, ""));
        let rest = rest.trim();
        match verb {
            "" => to_json(&self.set.keys),
            "export" if !rest.is_empty() => self.export_keys(std::path::Path::new(rest)),
            "import" if !rest.is_empty() => self.import_keys(std::path::Path::new(rest)),
            "reset" if rest.is_empty() => { self.set.keys.clear(); "all shortcuts are the default ones".into() }
            "reset" => { self.set.keys.remove(rest); to_json(&self.set.keys) }
            "set" => {
                let (id, list) = rest.split_once(' ').unwrap_or((rest, ""));
                let Some((act, ..)) = ACTIONS.iter().find(|a| a.1 == id) else { return format!("error: unknown action '{id}'; `keys` lists them") };
                let list: Vec<&str> = list.split_whitespace().collect();
                let combos: Vec<Combo> = list.iter().filter_map(|s| Combo::parse(s)).collect();
                if combos.len() != list.len() { return "error: write shortcuts like Ctrl+Shift+F, with a space between several".into() }
                if let Some(c) = combos.iter().find(|c| c.refuse().is_some()) { return format!("error: {} {}", c.text(), c.refuse().unwrap()) }
                put(&mut self.set.keys, *act, &[]);
                let notes: Vec<String> = combos.into_iter().map(|c| self.give_key(*act, usize::MAX, c)).filter(|n| !n.is_empty()).collect();
                format!("{id}: {}{}", of(&self.set.keys, *act).iter().map(Combo::text).collect::<Vec<_>>().join(" "), notes.iter().map(|n| format!("\n{n}")).collect::<String>())
            }
            _ => "error: keys [set <action> <keys...> | reset [action] | export <file> | import <file>]".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_sound() {
        let k = Keys::new();
        let mut all: Vec<Combo> = vec![];
        for (act, id, _, d) in ACTIONS {
            let l = of(&k, *act);
            assert_eq!(l.len(), d.len(), "{id}");
            for (c, s) in l.iter().zip(*d) {
                assert_eq!(c.text(), *s);
                assert!(c.refuse().is_none() && !all.contains(c), "{s}");
                all.push(*c);
            }
        }
    }

    #[test]
    fn written_and_read_back() {
        for s in ["ctrl+shift+f", "Cmd+Option+,", "F5", "esc", "Ctrl++", "é+", "+", "", "Ctrl+", "Ctrl+Foo", "Hyper+A", "a"] {
            if let Some(c) = Combo::parse(s) {
                assert_eq!(Combo::parse(&c.text()), Some(c), "{s}");
            }
        }
        assert_eq!(Combo::parse("ctrl+shift+f").unwrap().text(), "Ctrl+Shift+F");
        assert!(Combo::parse("Ctrl+Foo").is_none() && Combo::parse("Hyper+A").is_none() && Combo::parse("").is_none());
    }

    #[test]
    fn taking_swapping_and_files() {
        let c = |s| Combo::parse(s).unwrap();
        let mut k = Keys::new();
        // Loop's key goes to Star: Loop loses it.
        assert_eq!(assign(&mut k, Act::Star, 0, c("Ctrl+L")), Some("Loop on / off"));
        assert_eq!((of(&k, Act::Star), of(&k, Act::Loop)), (vec![c("Ctrl+L")], vec![]));
        assign(&mut k, Act::Loop, 0, c("Ctrl+D"));
        let (back, skipped) = from_json(&to_json(&k), &Keys::new()).unwrap();
        assert!(back == k && skipped.is_empty());
        // Back to the defaults: nothing left to store.
        assign(&mut k, Act::Star, 0, c("Ctrl+D"));
        assign(&mut k, Act::Loop, 0, c("Ctrl+L"));
        assert!(k.is_empty(), "{k:?}");
        // A file with mistakes: the good part is used, the rest is named.
        let (k, bad) = from_json(r#"{"shortcuts":{"loop":"L","star":["L","Ctrl+V","Nope"],"fly":["F"],"stop":[]}}"#, &Keys::new()).unwrap();
        assert_eq!((of(&k, Act::Loop), of(&k, Act::Star), of(&k, Act::Stop), bad.len()), (vec![c("L")], vec![], vec![], 4));
        assert_eq!(of(&k, Act::Copy), vec![c("Ctrl+C")]);
        assert!(from_json("[]", &k).is_err() && from_json("x", &k).is_err());
    }
}
