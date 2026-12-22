//! The main window: menu, type rail, browse panel, filters, list and player.
//! Everything is placed by hand on one canvas, following design/final-*.png.

use super::*;
use egui::{pos2, vec2, Align2, Color32, Pos2, Rect, Rounding, UiBuilder};
use sonem_core::query::FolderNode;
use soft::{bar_ink, button, icon, icon_button, ink, line, logo, pill, surface, text, wave, Kind};
use std::collections::{HashMap, HashSet};

/// Things only the view needs to remember between frames.
#[derive(Default)]
pub struct ViewState {
    /// Folders the user opened, or library roots they closed.
    toggled: HashSet<String>,
    offset: f32,
    height: f32,
    pub to_top: bool,
    peaks: HashMap<i64, Arc<Vec<u8>>>,
    /// Sound whose tags are being edited.
    pub tags: Option<i64>,
}

const TYPES: [(&str, &str, &str); 6] =
    [("", "list", "All"), ("music", "note", "Music"), ("sfx", "cast", "SFX"), ("tonal_sfx", "piano", "Tonal"), ("ambience", "head", "Ambience"), ("voice", "mic", "Voice")];

pub const SORTS: [(Sort, &str); 6] =
    [(Sort::Relevance, "Best match"), (Sort::Name, "Name"), (Sort::Duration, "Length"), (Sort::Bpm, "BPM"), (Sort::Key, "Key"), (Sort::Recent, "Newest")];

fn type_icon(s: &Sound) -> &'static str {
    if s.kind == "loop" {
        return "loop";
    }
    TYPES.iter().find(|t| !t.0.is_empty() && t.0 == s.domain).map_or("cast", |t| t.1)
}

pub fn nice(s: &str) -> String {
    let s = match s {
        "oneshot" => "one-shots",
        "loop" => "loops",
        "full" => "full tracks",
        "stem" => "stems",
        s => s,
    };
    let low = s.to_lowercase();
    let mut c = low.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

pub fn short_key(s: &Sound) -> String {
    if s.musical_key.is_empty() { s.note.clone() } else { s.musical_key.replace(" minor", "m").replace(" major", "") }
}

pub fn dur(d: Option<f64>) -> String {
    match d {
        Some(d) if d >= 59.95 => format!("{}:{:02}", (d.round() / 60.0) as u32, d.round() as u32 % 60),
        Some(d) => format!("{d:.1}s"),
        None => String::new(),
    }
}

/// A child area limited to `r`.
fn area<R>(ui: &mut egui::Ui, id: &str, r: Rect, f: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let mut c = ui.new_child(UiBuilder::new().id_salt(id).max_rect(r).layout(egui::Layout::top_down(egui::Align::Min)));
    f(&mut c)
}

impl App {
    /// An explanation with the action's current shortcut behind it.
    fn tip(&self, what: &str, act: Act) -> String {
        let k = keys::text(&self.set.keys, act);
        if k.is_empty() { what.into() } else { format!("{what} ({k})") }
    }

    pub fn draw(&mut self, ctx: &egui::Context) {
        let p = pal(ctx);
        egui::CentralPanel::default().frame(egui::Frame::none().fill(p.bg)).show(ctx, |ui| {
            let full = ui.max_rect();
            let (w, h) = (full.width(), full.height());
            let o = full.min.to_vec2();
            let at = |x: f32, y: f32, w: f32, h: f32| Rect::from_min_size(pos2(x, y) + o, vec2(w, h));
            let browse = self.set.sidebar && w >= 1060.0;
            let x0 = if browse { 366.0 } else { 104.0 };
            let mw = w - x0 - 22.0;
            let bottom = h - 120.0;

            self.top_bar(ui, ctx, at(20.0, 5.0, w - 40.0, 28.0), &p);
            self.rail(ui, at(18.0, 46.0, 62.0, bottom - 46.0 - 14.0), browse, &p);
            if browse {
                self.browse(ui, at(100.0, 46.0, 248.0, bottom - 46.0 - 12.0), &p);
            }
            self.search_row(ui, ctx, at(x0, 46.0, mw, 46.0), &p);
            let top = at(x0, 110.0, mw, 128.0);
            if self.sims.is_empty() { self.filters(ui, top, &p) } else { self.similar_panel(ui, top, &p) }
            self.crumbs(ui, ctx, at(x0 + 6.0, 250.0, mw - 12.0, 26.0));
            self.list(ui, ctx, at(x0, 284.0, mw, (bottom - 284.0 - 8.0).max(40.0)), &p);
            self.dock(ui, ctx, at(18.0, bottom, w - 40.0, 102.0), &p);
        });
        self.tag_window(ctx);
    }

    fn top_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, r: Rect, p: &Pal) {
        logo(ui, pos2(r.left() + 13.0, r.center().y), 24.0);
        text(ui.painter(), pos2(r.left() + 33.0, r.center().y), Align2::LEFT_CENTER, "Sonem", bold(16.0), p.blue);
        area(ui, "menu", Rect::from_min_max(pos2(r.left() + 97.0, r.top()), pos2(r.left() + 451.0, r.bottom())), |ui| self.menu_bar(ui, ctx));
        // Right end: an update to install, else what indexing is doing, else the last message.
        let mut right = r.right() - 2.0;
        let upd = self.upd.lock().unwrap().clone();
        match upd {
            Upd::Ready(v) => {
                let b = Rect::from_min_max(pos2(right - 190.0, r.top()), pos2(right, r.bottom()));
                if pill(ui, "update", b, "loop", &format!("Update to {v}"), 13.0).on_hover_text("Restart Sonem with the new version").clicked() {
                    self.restart_into_update(ctx);
                }
                right -= 206.0;
            }
            Upd::Available(v) => {
                let b = Rect::from_min_max(pos2(right - 150.0, r.top()), pos2(right, r.bottom()));
                if pill(ui, "update", b, "loop", &format!("Get {v}"), 13.0).on_hover_text("Open the download page").clicked() {
                    os::open(sonem_core::update::PAGE);
                }
                right -= 166.0;
            }
            Upd::Downloading(v) => {
                right = text(ui.painter(), pos2(right, r.center().y), Align2::RIGHT_CENTER, format!("Downloading {v}…"), font(12.5), p.muted).left() - 16.0;
            }
            _ => {}
        }
        let room = right - r.left() - 436.0;
        if room < 80.0 {
            return;
        }
        if self.prog.running.load(Relaxed) {
            let (d, t) = (self.prog.done.load(Relaxed), self.prog.total.load(Relaxed));
            let b = Rect::from_center_size(pos2(right - 32.0, r.center().y), vec2(60.0, 24.0));
            let resp = button(ui, "pause-index", b, 12.0, false);
            text(ui.painter(), b.center(), Align2::CENTER_CENTER, "Pause", font(12.5), ink(p, &resp, false));
            if resp.clicked() {
                self.prog.stop.store(true, Relaxed);
            }
            let bar = Rect::from_min_size(pos2(b.left() - 126.0, r.center().y - 4.0), vec2(112.0, 8.0));
            ui.painter().rect_filled(bar, Rounding::same(4.0), p.well_lo);
            let f = if t > 0 { (d as f32 / t as f32).min(1.0) } else { 0.0 };
            ui.painter().rect_filled(Rect::from_min_size(bar.min, vec2(bar.width() * f, 8.0)), Rounding::same(4.0), p.blue);
            text(ui.painter(), pos2(bar.left() - 12.0, r.center().y), Align2::RIGHT_CENTER, format!("{} {d}/{t}", self.prog.stage()), font(12.5), p.muted);
        } else if let Some(m) = self.log.lock().unwrap().last() {
            let g = ui.painter().layout_no_wrap(m.clone(), font(12.5), p.muted);
            let x = (right - g.size().x).max(right - room);
            line(ui.painter(), pos2(x, r.center().y), right - x, m, font(12.5), p.muted);
        }
    }

    fn rail(&mut self, ui: &mut egui::Ui, r: Rect, browse: bool, p: &Pal) {
        let tile = |ui: &egui::Ui, y: f32, h: f32, ic: &'static str, name: &str, on: bool| {
            let b = Rect::from_min_size(pos2(r.left(), y), vec2(62.0, h));
            let resp = button(ui, ("rail", name), b, 19.0, on);
            let c = ink(p, &resp, on);
            icon(ui, pos2(b.center().x, b.center().y - 8.0), 23.0, ic, c);
            text(ui.painter(), pos2(b.center().x, b.bottom() - 13.0), Align2::CENTER_CENTER, name, font(11.5), c);
            resp
        };
        // Eight tiles have to fit; short windows get tighter ones.
        let step = (r.height() / 8.0).clamp(50.0, 72.0);
        let h = (step - 12.0).min(60.0);
        for (i, (key, ic, name)) in TYPES.into_iter().enumerate() {
            let on = if key.is_empty() { self.facets.domain.is_empty() } else { self.facets.domain.contains(key) };
            let tip = ["Every kind of sound", "Songs, loops and stems", "Effects: hits, whooshes, noises", "Effects with a pitch: drones, stings, bells", "Backgrounds: rooms, streets, weather", "Speech and voices"][i];
            if tile(ui, r.top() + i as f32 * step, h, ic, name, on).on_hover_text(tip).clicked() {
                self.facets.domain.clear();
                if !key.is_empty() && !on {
                    self.facets.domain.insert(key.into());
                }
            }
        }
        let fav = self.facets.fav;
        if tile(ui, r.bottom() - 2.0 * step + 12.0, h, if fav { "starred" } else { "star" }, "Starred", fav).on_hover_text(self.tip("Only the sounds you starred", Act::Favorites)).clicked() {
            self.facets.fav = !fav;
        }
        let resp = tile(ui, r.bottom() - step + 12.0, h, "tape", "Browse", browse);
        if resp.on_hover_text("Folders and categories").clicked() {
            self.set.sidebar = !self.set.sidebar;
        }
    }

    fn browse(&mut self, ui: &mut egui::Ui, r: Rect, p: &Pal) {
        let seg = Rect::from_min_size(r.min, vec2(r.width(), 36.0));
        surface(ui.painter(), seg, 18.0, Kind::Well, p.well);
        for (i, (ic, name)) in [("tape", "Folders"), ("eq", "Categories")].into_iter().enumerate() {
            let cats = i == 1;
            let b = Rect::from_min_size(seg.min + vec2(4.0 + i as f32 * (seg.width() / 2.0 - 2.0), 4.0), vec2(seg.width() / 2.0 - 6.0, 28.0));
            let on = self.set.browse_categories == cats;
            let resp = ui.interact(b, ui.id().with(name), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            if on {
                ui.painter().rect_filled(b.translate(vec2(1.0, 2.0)), Rounding::same(14.0), p.well_lo);
                ui.painter().rect_filled(b, Rounding::same(14.0), if p.dark { p.hi } else { p.bg.lerp_to_gamma(p.hi, 0.5) });
            }
            let c = ink(p, &resp, on);
            let g = ui.painter().layout_no_wrap(name.into(), bold(13.0), c);
            let x = b.center().x - (g.size().x + 23.0) / 2.0;
            icon(ui, pos2(x + 8.0, b.center().y), 16.0, ic, c);
            ui.painter().galley(pos2(x + 23.0, b.center().y - g.size().y / 2.0), g, c);
            if resp.clicked() {
                self.set.browse_categories = cats;
            }
        }
        let body = Rect::from_min_max(pos2(r.left(), seg.bottom() + 10.0), r.max);
        if self.data.libs.is_empty() {
            line(ui.painter(), pos2(body.left() + 8.0, body.top() + 16.0), body.width(), "No library yet", bold(14.0), p.text);
            line(ui.painter(), pos2(body.left() + 8.0, body.top() + 38.0), body.width(), "Drop folders here, or add them:", font(13.0), p.muted);
            if pill(ui, "add", Rect::from_min_size(body.min + vec2(4.0, 58.0), vec2(150.0, 38.0)), "tape", "Add folders", 14.0).clicked() {
                self.add_clicked = true;
            }
            return;
        }
        let cats = self.set.browse_categories;
        area(ui, "browse", body, |ui| {
            ui.visuals_mut().clip_rect_margin = 12.0;
            egui::ScrollArea::vertical().id_salt(cats).auto_shrink(false).show(ui, |ui| if cats { self.browse_categories(ui, p) } else { self.browse_folders(ui, p) });
        });
    }

    fn browse_folders(&mut self, ui: &mut egui::Ui, p: &Pal) {
        ui.spacing_mut().item_spacing.y = 0.0;
        let tree = std::mem::take(&mut self.data.tree);
        let total: i64 = tree.iter().map(|n| n.sounds).sum();
        let all = self.facets.lib.is_none() && self.facets.folder.is_none();
        let (_, name) = folder_row(ui, "All sounds", total, 0, None, all, p);
        if name.clicked() {
            (self.facets.lib, self.facets.folder) = (None, None);
        }
        for lib in &tree {
            self.folder_node(ui, lib, 0, true, p);
        }
        if tree.is_empty() {
            ui.add_space(8.0);
            ui.label(RichText::new("Nothing matches the current search.").color(p.muted));
        }
        ui.add_space(10.0);
        self.data.tree = tree;
    }

    /// Only open folders are built, so huge trees cost nothing while closed.
    fn folder_node(&mut self, ui: &mut egui::Ui, n: &FolderNode, depth: usize, is_lib: bool, p: &Pal) {
        let id = format!("{}\n{}", n.lib, n.path);
        // Libraries start open, folders closed.
        let open = self.view.toggled.contains(&id) != is_lib;
        let here = self.facets.lib.as_deref() == Some(n.lib.as_str()) && self.facets.folder.as_deref() == (!is_lib).then_some(n.path.as_str());
        let (arrow, name) = folder_row(ui, &n.name, n.sounds, depth, (!n.children.is_empty()).then_some(open), here, p);
        let mut flip = arrow;
        if name.on_hover_text(&n.name).clicked() {
            self.facets.lib = Some(n.lib.clone());
            self.facets.folder = (!is_lib).then(|| n.path.clone());
            flip |= !open;
        }
        if flip && !n.children.is_empty() && !self.view.toggled.remove(&id) {
            self.view.toggled.insert(id);
        }
        if open {
            for c in &n.children {
                self.folder_node(ui, c, depth + 1, false, p);
            }
        }
    }

    fn browse_categories(&mut self, ui: &mut egui::Ui, p: &Pal) {
        let facets = std::mem::take(&mut self.data.facets);
        let w = (ui.available_width() - 10.0) / 2.0;
        for (key, title) in [("kind", "Kind"), ("category", "Category"), ("instrument", "Instrument")] {
            let mut values = facets.iter().find(|f| f.0 == key).map(|f| f.1.clone()).unwrap_or_default();
            let set = match key {
                "kind" => &mut self.facets.kind,
                "category" => &mut self.facets.category,
                _ => &mut self.facets.instrument,
            };
            // A chosen value stays visible even when the search hides it.
            for s in set.iter() {
                if !values.iter().any(|v| v.0 == *s) {
                    values.insert(0, (s.clone(), 0));
                }
            }
            if values.is_empty() {
                continue;
            }
            let (t, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
            text(ui.painter(), pos2(t.left() + 4.0, t.center().y), Align2::LEFT_CENTER, title, bold(13.0), p.muted);
            for pair in values.chunks(2) {
                let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 49.0), Sense::hover());
                if !ui.is_rect_visible(row.expand(20.0)) {
                    continue;
                }
                for (i, (v, n)) in pair.iter().enumerate() {
                    let b = Rect::from_min_size(row.min + vec2(i as f32 * (w + 10.0), 0.0), vec2(w, 44.0));
                    let on = set.contains(v);
                    let resp = button(ui, (key, v), b, 13.0, on);
                    line(ui.painter(), pos2(b.left() + 11.0, b.top() + 14.5), w - 18.0, &nice(v), bold(13.0), if on || resp.hovered() { p.blue } else { p.text });
                    text(ui.painter(), pos2(b.left() + 11.0, b.top() + 31.0), Align2::LEFT_CENTER, n, font(12.0), p.muted);
                    if resp.clicked() && !set.remove(v) {
                        set.insert(v.clone());
                    }
                }
            }
            ui.add_space(8.0);
        }
        if self.data.total == 0 {
            ui.label(RichText::new("Nothing matches the current search.").color(p.muted));
        }
        self.data.facets = facets;
    }

    fn search_row(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, r: Rect, p: &Pal) {
        let s = Rect::from_min_max(r.min, pos2(r.right() - 116.0, r.bottom()));
        surface(ui.painter(), s, 23.0, Kind::Well, p.well);
        icon(ui, pos2(s.left() + 27.0, s.center().y), 20.0, "find", p.icon);
        let n = text(ui.painter(), pos2(s.right() - 18.0, s.center().y), Align2::RIGHT_CENTER, format!("{} sound{}", self.data.total, if self.data.total == 1 { "" } else { "s" }), font(13.5), p.muted);
        let mut right = n.left() - 10.0;
        if !self.text.is_empty() {
            let c = pos2(right - 10.0, s.center().y);
            let resp = ui.interact(Rect::from_center_size(c, vec2(26.0, 26.0)), ui.id().with("clear-text"), Sense::click());
            icon(ui, c, 13.0, "close", ink(p, &resp, false));
            if resp.on_hover_text("Clear the search").clicked() {
                self.text.clear();
                self.focus_search = true;
            }
            right -= 30.0;
        }
        let field = Rect::from_min_max(pos2(s.left() + 46.0, s.top() + 11.0), pos2(right, s.bottom() - 8.0));
        let edit = egui::TextEdit::singleline(&mut self.text)
            .id(egui::Id::new("search"))
            .frame(false)
            .font(font(16.0))
            .hint_text("Search every library, for example: rustle cloth")
            .desired_width(field.width());
        let resp = ui.put(field, edit);
        if self.focus_search {
            resp.request_focus();
            self.focus_search = false;
        }
        let sort = icon_button(ui, "list", pos2(r.right() - 77.0, r.center().y), 44.0, self.sort != Sort::Relevance, "Sort the list");
        let id = ui.id().with("sort-popup");
        if sort.clicked() {
            ui.memory_mut(|m| m.toggle_popup(id));
        }
        egui::popup::popup_below_widget(ui, id, &sort, egui::popup::PopupCloseBehavior::CloseOnClick, |ui| {
            ui.set_min_width(130.0);
            for (s, name) in SORTS {
                ui.selectable_value(&mut self.sort, s, name);
            }
        });
        if icon_button(ui, "gear", pos2(r.right() - 23.0, r.center().y), 44.0, self.settings_page.is_some(), "Settings").clicked() {
            self.act(ctx, Act::Settings(settings::Page::Libraries));
        }
    }

    fn filters(&mut self, ui: &mut egui::Ui, r: Rect, p: &Pal) {
        surface(ui.painter(), r, 22.0, Kind::Raised, p.bg);
        let fc = &mut self.facets;
        // Piano as wide as the knobs leave room for.
        let kw = ((r.width() - 18.0 - 22.0 - 74.0 - 20.0 - 4.0 * 84.0) / 7.0).clamp(28.0, 58.0);
        soft::piano(ui, r.min + vec2(18.0, 18.0), kw, &self.data.roots, &mut fc.roots);
        let mx = r.left() + 18.0 + 7.0 * kw + 18.0;
        for (i, (minor, name)) in [(true, "Minor"), (false, "Major")].into_iter().enumerate() {
            let b = Rect::from_min_size(pos2(mx, r.top() + 24.0 + i as f32 * 46.0), vec2(74.0, 34.0));
            let on = fc.minor == Some(minor);
            let resp = button(ui, name, b, 17.0, on);
            text(ui.painter(), b.center(), Align2::CENTER_CENTER, name, bold(13.5), if on || resp.hovered() { p.blue } else { p.text });
            let resp = resp.on_hover_text(if minor { "Only minor keys, which often sound sad or tense" } else { "Only major keys, which often sound happy or open" });
            if resp.clicked() {
                fc.minor = if on { None } else { Some(minor) };
            }
        }
        let (k0, k1) = (mx + 74.0 + 16.0, r.right() - 8.0);
        let kx = |i: usize| pos2(k0 + (k1 - k0) * (i as f32 + 0.5) / 4.0, r.top() + 45.0);
        let l = fc.labels();
        soft::knob(ui, "Tempo", kx(0), &mut fc.tempo, 0.0, &l[0], p.blue, "How fast it is, in beats per minute. The closest come first, up to 4 BPM away.");
        soft::knob(ui, "Length", kx(1), &mut fc.length, -1.0, &l[1], ORANGE, "How long it is. Left for shorter, right for longer.");
        soft::knob(ui, "Tone", kx(2), &mut fc.tone, -1.0, &l[2], TEAL, "How it sounds. Left for dark and dull, right for bright and sharp.");
        soft::knob(ui, "Loudness", kx(3), &mut fc.loud, -1.0, &l[3], VIOLET, "How loud it is on average. Left for quiet, right for loud.");
    }

    /// Takes the place of the filters while similar sounds are listed: the way
    /// back, the sound everything is compared with, and what counts.
    fn similar_panel(&mut self, ui: &mut egui::Ui, r: Rect, p: &Pal) {
        surface(ui.painter(), r, 22.0, Kind::Raised, p.bg);
        let (on, values, sound) = { let s = self.sims.last().unwrap(); (s.on, s.values(), s.sound.clone()) };
        let c = pos2(r.left() + 48.0, r.center().y - 9.0);
        let back = icon_button(ui, "back", c, 52.0, false, &self.tip("Back to where you were", Act::Back)).clicked();
        text(ui.painter(), c + vec2(0.0, 42.0), Align2::CENTER_CENTER, "Back", bold(13.0), p.text);

        // Six tiles on the right, the sound in the room that is left.
        let step = ((r.width() - 300.0) / 6.0).clamp(74.0, 104.0);
        let x0 = r.right() - 14.0 - 6.0 * step;
        let left = r.left() + 96.0;
        let w = x0 - left - 22.0;
        let y = r.center().y;
        text(ui.painter(), pos2(left, y - 27.0), Align2::LEFT_CENTER, "Sounds like", font(12.5), p.muted);
        line(ui.painter(), pos2(left, y - 3.0), w, &sound.name, bold(17.0), p.text);
        let kind = nice(if sound.category.is_empty() { domain_label(&sound.domain) } else { &sound.category });
        line(ui.painter(), pos2(left, y + 21.0), w, &format!("{kind}, {}", sound.folder.rsplit('/').next().unwrap_or("")).trim_end_matches(", ").to_string(), font(13.0), p.muted);

        let grab = Rect::from_min_max(pos2(left, y - 38.0), pos2(left + w, y + 34.0));
        let resp = ui.interact(grab, ui.id().with("grab-source"), Sense::drag()).on_hover_cursor(egui::CursorIcon::Grab);
        if resp.drag_started() {
            self.pending_drag = Some(PathBuf::from(&sound.path));
        }
        resp.on_hover_text("Drag the whole file into another program");

        let all = on == [false; 5];
        let mut hit = None;
        const ICONS: [&str; 6] = ["sim", "eq", "piano", "metro", "span", "vol"];
        const TIPS: [&str; 6] = ["Compare everything at once", "The character of the sound: bright, dark, noisy, smooth", "The key and the notes in it", "The speed; half and double speed also fit", "How long it is", "How loud it is"];
        for i in 0..6 {
            let b = Rect::from_min_size(pos2(x0 + i as f32 * step + 5.0, r.top() + 16.0), vec2(step - 10.0, 96.0));
            let (name, value, sel) = if i == 0 { ("All", Some("Everything".to_string()), all) } else { (similar::PARTS[i - 1].0, values[i - 1].clone(), on[i - 1]) };
            let known = value.is_some();
            let resp = if known { button(ui, ("part", i), b, 18.0, sel) } else { ui.interact(b, ui.id().with(("part", i)), Sense::hover()) };
            let fade = |c: Color32| if known { c } else { c.gamma_multiply(0.45) };
            icon(ui, pos2(b.center().x, b.top() + 27.0), 25.0, ICONS[i], if known { ink(p, &resp, sel) } else { fade(p.icon) });
            text(ui.painter(), pos2(b.center().x, b.top() + 57.0), Align2::CENTER_CENTER, name, bold(13.5), if sel { p.blue } else { fade(p.text) });
            text(ui.painter(), pos2(b.center().x, b.top() + 76.0), Align2::CENTER_CENTER, value.unwrap_or("Unknown".into()), font(12.0), fade(p.muted));
            if resp.on_hover_text(if known { TIPS[i] } else { "Not known for this sound" }).clicked() {
                hit = Some(i);
            }
        }
        if let Some(i) = hit {
            self.toggle_part(i.checked_sub(1));
        }
        if back {
            self.back();
        }
    }

    /// Where the list comes from, each part clickable, then the chosen values.
    fn crumbs(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, r: Rect) {
        let p = pal(ctx);
        area(ui, "crumbs", r, |ui| {
            ui.set_clip_rect(r.expand(2.0));
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 7.0;
                if let Some(t) = self.sims.last().map(|s| format!("Closest matches first, by {}", s.describe())) {
                    let (b, _) = ui.allocate_exact_size(vec2(18.0, 20.0), Sense::hover());
                    icon(ui, b.center(), 17.0, "sim", p.blue);
                    ui.label(RichText::new(t).font(bold(13.5)).color(p.text));
                    return;
                }
                let mut path: Vec<(String, Option<String>, Option<String>)> = vec![("All sounds".into(), None, None)];
                if let Some(l) = &self.facets.lib {
                    path.push((l.clone(), Some(l.clone()), None));
                    let mut at = String::new();
                    for seg in self.facets.folder.iter().flat_map(|f| f.split('/')) {
                        at = if at.is_empty() { seg.into() } else { format!("{at}/{seg}") };
                        path.push((seg.into(), Some(l.clone()), Some(at.clone())));
                    }
                }
                let last = path.len() - 1;
                for (i, (name, lib, folder)) in path.into_iter().enumerate() {
                    if i > 0 {
                        let (b, _) = ui.allocate_exact_size(vec2(9.0, 20.0), Sense::hover());
                        icon(ui, b.center(), 9.0, "right", p.icon);
                    }
                    let t = RichText::new(name).font(if i == last { bold(13.5) } else { font(13.5) }).color(if i == last { p.text } else { p.muted });
                    if ui.add(egui::Label::new(t).sense(Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        (self.facets.lib, self.facets.folder) = (lib, folder);
                    }
                }
                ui.add_space(6.0);
                for which in 0..4 {
                    let f = &mut self.facets;
                    let set = [&mut f.kind, &mut f.category, &mut f.instrument, &mut f.tag].into_iter().nth(which).unwrap();
                    let mut gone = None;
                    for v in set.iter() {
                        if ui.button(RichText::new(format!("{}  ×", nice(v))).color(p.blue)).clicked() {
                            gone = Some(v.clone());
                        }
                    }
                    if let Some(v) = gone {
                        set.remove(&v);
                    }
                }
                if (self.facets != Facets::default() || !self.text.is_empty()) && ui.button("Clear all").on_hover_text(keys::text(&self.set.keys, Act::ClearAll)).clicked() {
                    self.act(ctx, Act::ClearAll);
                }
            });
        });
    }

    fn list(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, r: Rect, p: &Pal) {
        let n = self.data.rows.len();
        if n == 0 {
            if self.data.gen == self.gen && !self.data.libs.is_empty() {
                text(ui.painter(), r.center() - vec2(0.0, 12.0), Align2::CENTER_CENTER, "No sound matches", bold(17.0), p.text);
                text(ui.painter(), r.center() + vec2(0.0, 14.0), Align2::CENTER_CENTER, "Turn a knob back to Any, or press Clear all.", font(14.0), p.muted);
            }
            return;
        }
        let (rh, step) = if self.set.compact { (34.0, 42.0) } else { (46.0, 57.0) };
        let mut area_ = egui::ScrollArea::vertical().id_salt("list").auto_shrink(false).drag_to_scroll(false);
        if std::mem::take(&mut self.view.to_top) {
            area_ = area_.vertical_scroll_offset(0.0);
        }
        if let Some(i) = self.scroll_to.take() {
            let y = i as f32 * step;
            if y < self.view.offset {
                area_ = area_.vertical_scroll_offset(y);
            } else if y + step > self.view.offset + self.view.height {
                area_ = area_.vertical_scroll_offset(y + step - self.view.height);
            }
        }
        let mut todo: Option<(usize, Option<Act>)> = None;
        // In a similar list the compared values stand out.
        let mut parts = self.sims.last().filter(|_| self.data.similar.is_some()).map_or([false; 5], |s| s.on);
        // So does what a knob or the piano asks for.
        parts[2] |= self.facets.tempo >= soft::REST;
        parts[1] |= !self.facets.roots.is_empty();
        parts[3] |= self.facets.length.abs() >= soft::REST;
        let hot = |i: usize, c: Color32| if parts[i] { p.blue } else { c };
        let mut drag = None;
        let out = area(ui, "list", r, |ui| {
            // Room for the shadows at the sides, but nothing over the line above.
            ui.visuals_mut().clip_rect_margin = 18.0;
            ui.set_clip_rect(Rect::from_min_max(r.min - vec2(16.0, 5.0), r.max + vec2(20.0, 8.0)));
            area_.show_viewport(ui, |ui, vp| {
                ui.set_height(n as f32 * step);
                let top = ui.max_rect().min;
                let (first, last) = ((vp.top() / step).max(0.0) as usize, ((vp.bottom() / step) as usize + 1).min(n));
                for i in first.min(n)..last {
                    let b = Rect::from_min_size(top + vec2(0.0, i as f32 * step + 1.0), vec2(r.width(), rh));
                    let s = self.data.rows[i].clone();
                    let sel = self.sel == Some(i);
                    let resp = ui.interact(b, ui.id().with(("row", i)), Sense::click_and_drag());
                    let hover = resp.hovered() || resp.contains_pointer();
                    surface(ui.painter(), b, 15.0, if sel { Kind::Well } else { Kind::Raised }, if sel { p.well } else { p.bg });
                    let y = b.center().y;
                    icon(ui, pos2(b.left() + 25.0, y), 21.0, type_icon(&s), if sel { p.blue } else { p.icon });
                    let nw = (b.width() * 0.25).clamp(150.0, 340.0);
                    let name = line(ui.painter(), pos2(b.left() + 47.0, y), nw, &s.name, bold(14.5), p.text);
                    if s.favorite {
                        icon(ui, pos2(name.right() + 13.0, y), 13.0, "starred", ORANGE);
                    }
                    let x = b.right() - 14.0;
                    text(ui.painter(), pos2(x, y), Align2::RIGHT_CENTER, dur(s.duration), font(13.5), hot(3, p.text));
                    if let Some(bpm) = s.bpm {
                        text(ui.painter(), pos2(x - 54.0, y), Align2::RIGHT_CENTER, format!("{bpm:.0}"), font(13.5), hot(2, p.muted));
                    }
                    let k = short_key(&s);
                    let kb = Rect::from_center_size(pos2(x - 116.0, y), vec2(48.0, 25.0));
                    if k.is_empty() {
                        text(ui.painter(), kb.center(), Align2::CENTER_CENTER, "–", font(13.0), p.muted.gamma_multiply(0.6));
                    } else {
                        // Filled when asked for, tinted otherwise, so keys are easy to run down the list.
                        let on = parts[1] && !s.key_guess;
                        let k = if s.key_guess { format!("{k}?") } else { k };
                        ui.painter().rect_filled(kb, Rounding::same(9.0), if on { p.blue } else { if s.key_guess { p.well } else { p.blue.gamma_multiply(if p.dark { 0.22 } else { 0.14 }) } });
                        text(ui.painter(), kb.center(), Align2::CENTER_CENTER, k, bold(13.5), if on { Color32::WHITE } else if s.key_guess { p.muted } else { p.blue });
                    }
                    let mut wx = x - 156.0;
                    if let Some(l) = self.data.similar.as_ref().and_then(|l| l.get(i)) {
                        // How alike, as a number and a short bar.
                        let origin = self.sims.last().is_some_and(|o| o.sound.id == s.id);
                        let t = if origin { "This one".into() } else { format!("{:.0}%", l * 100.0) };
                        text(ui.painter(), pos2(wx - 26.0, y - 5.0), Align2::CENTER_CENTER, t, bold(12.5), if origin { p.muted } else { p.blue });
                        let bar = Rect::from_center_size(pos2(wx - 26.0, y + 8.0), vec2(44.0, 4.0));
                        ui.painter().rect_filled(bar, Rounding::same(2.0), p.well_lo);
                        ui.painter().rect_filled(Rect::from_min_size(bar.min, vec2(44.0 * l, 4.0)), Rounding::same(2.0), if origin { p.muted } else { p.blue });
                        wx -= 66.0;
                    }
                    if sel || hover || self.sims.last().is_some_and(|o| o.sound.id == s.id) {
                        let sb = Rect::from_center_size(pos2(wx - 45.0, y), vec2(90.0, 28.0));
                        let kind = match self.data.similar.as_ref().and_then(|l| l.get(i)) {
                            None => soft::SimKind::Offer,
                            Some(_) if self.sims.last().is_some_and(|o| o.sound.id == s.id) => soft::SimKind::Source,
                            Some(l) => soft::SimKind::Match(*l),
                        };
                        let (act, tip) = match kind {
                            soft::SimKind::Source => (Act::Back, "Everything here is compared with this one. Click to go back."),
                            soft::SimKind::Match(_) => (Act::Similar, "The more the circles overlap, the closer it is. Click to find sounds like this one instead."),
                            soft::SimKind::Offer => (Act::Similar, "Find sounds that sound like this one"),
                        };
                        if soft::sim_button(ui, ("sim", i, s.id), sb, kind).on_hover_text(tip).clicked() {
                            todo = Some((i, Some(act)));
                        }
                        wx -= 104.0;
                    }
                    let wr = Rect::from_min_max(pos2(b.left() + 47.0 + nw + 30.0, y - rh * 0.29), pos2(wx, y + rh * 0.29));
                    let played = if sel { self.player.position().zip(s.duration).map(|(a, d)| (a / d.max(0.01)) as f32) } else { None };
                    let pk = self.row_peaks(s.id);
                    wave(ui.painter(), wr, &pk, played, if sel { p.wave_sel } else { p.wave }, p.blue, 7.5);
                    if resp.clicked() {
                        todo = Some((i, None));
                    }
                    if resp.drag_started_by(egui::PointerButton::Primary) {
                        drag = Some(i);
                    }
                    resp.context_menu(|ui| {
                        for (t, a) in [("Find similar", Act::Similar), ("Copy file", Act::Copy), ("Star / unstar", Act::Star), ("Details and tags…", Act::Tags), (if cfg!(target_os = "macos") { "Show in Finder" } else { "Show in folder" }, Act::Reveal)] {
                            if ui.button(t).clicked() {
                                todo = Some((i, Some(a)));
                                ui.close_menu();
                            }
                        }
                    });
                }
            })
        });
        self.view.offset = out.state.offset.y;
        self.view.height = out.inner_rect.height();
        match todo {
            Some((i, None)) => self.select(i, self.set.autoplay),
            Some((i, Some(a))) => {
                if self.sel != Some(i) {
                    self.select(i, false);
                }
                self.act(ctx, a);
            }
            None => {}
        }
        if let Some(i) = drag {
            if self.sel != Some(i) {
                self.select(i, false);
            }
            self.pending_drag = Some(PathBuf::from(&self.data.rows[i].path));
        }
    }

    /// Stored overview of one sound, read once.
    fn row_peaks(&mut self, id: i64) -> Arc<Vec<u8>> {
        if let Some(p) = self.view.peaks.get(&id) {
            return p.clone();
        }
        let p = Arc::new(self.db.as_ref().and_then(|d| d.peaks(id).ok().flatten()).unwrap_or_default());
        if self.view.peaks.len() > 5000 {
            self.view.peaks.clear();
        }
        // Not analysed yet: ask again when the list is refreshed.
        self.view.peaks.insert(id, p.clone());
        p
    }

    pub fn forget_empty_peaks(&mut self) {
        self.view.peaks.retain(|_, p| !p.is_empty());
    }

    fn dock(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, r: Rect, p: &Pal) {
        surface(ui.painter(), r, 26.0, Kind::Raised, p.bg);
        let y = r.center().y;
        let x = r.left();
        if icon_button(ui, "prev", pos2(x + 40.0, y), 40.0, false, &self.tip("Previous", Act::Prev)).clicked() {
            self.step(-1);
        }
        let play = Rect::from_center_size(pos2(x + 108.0, y), vec2(66.0, 66.0));
        let resp = button(ui, "play", play, 33.0, false);
        icon(ui, play.center(), 28.0, if self.player.playing() { "pause" } else { "play" }, p.blue);
        if resp.on_hover_text(self.tip("Play / pause", Act::PlayPause)).clicked() {
            self.play_pause();
        }
        if icon_button(ui, "next", pos2(x + 176.0, y), 40.0, false, &self.tip("Next", Act::Next)).clicked() {
            self.step(1);
        }
        // Right side, from the edge inwards.
        let mut bx = r.right() - 40.0;
        let vol = icon_button(ui, "vol", pos2(bx, y), 40.0, false, "Volume");
        let id = ui.id().with("volume");
        if vol.clicked() {
            ui.memory_mut(|m| m.toggle_popup(id));
        }
        egui::popup::popup_above_or_below_widget(ui, id, &vol, egui::AboveOrBelow::Above, egui::popup::PopupCloseBehavior::CloseOnClickOutside, |ui| {
            ui.add(egui::Slider::new(&mut self.set.volume, 0.0..=1.0).vertical().show_value(false));
        });
        let s = self.selected().cloned();
        let fav = s.as_ref().is_some_and(|s| s.favorite);
        for (name, on, tip, act) in [("copy", false, self.tip(if self.part().is_some() { "Copy the selected part as a file" } else { "Copy the file" }, Act::Copy), Act::Copy), ("loop", self.set.looping, self.tip("Loop", Act::Loop), Act::Loop), (if fav { "starred" } else { "star" }, fav, self.tip("Star", Act::Star), Act::Star)] {
            bx -= 55.0;
            if icon_button(ui, name, pos2(bx, y), 40.0, on, &tip).clicked() {
                self.act(ctx, act);
            }
        }
        let sim = Rect::from_center_size(pos2(bx - 108.0, y), vec2(142.0, 44.0));
        if pill(ui, "find-similar", sim, "sim", "Find similar", 15.0).on_hover_text("Sounds that sound like this one").clicked() {
            self.act(ctx, Act::Similar);
        }
        let nx = x + 218.0;
        let Some(s) = s else {
            line(ui.painter(), pos2(nx, y - 10.0), sim.left() - nx - 20.0, "Pick a sound to hear it", bold(16.0), p.text);
            line(ui.painter(), pos2(nx, y + 13.0), sim.left() - nx - 20.0, "Drag it from the list into Premiere, a DAW or a folder.", font(13.5), p.muted);
            return;
        };
        let nw = ((sim.left() - nx) * 0.36).clamp(150.0, 300.0);
        line(ui.painter(), pos2(nx, y - 11.0), nw, &s.name, bold(16.5), p.text);
        let mut info = vec![nice(if s.category.is_empty() { domain_label(&s.domain) } else { &s.category })];
        info.extend(Some(short_key(&s)).filter(|k| !k.is_empty()));
        info.extend(s.bpm.map(|b| format!("{b:.0} BPM")));
        info.push(dur(s.duration));
        if let Some((a, b)) = self.part() {
            info = vec![format!("{} to {}", crate::clip::clock(a), crate::clip::clock(b))];
        }
        line(ui.painter(), pos2(nx, y + 13.0), nw, &info.join(", "), font(13.5), p.muted);
        let grab = Rect::from_min_max(pos2(nx, y - 26.0), pos2(nx + nw, y + 28.0));
        let resp = ui.interact(grab, ui.id().with("grab"), Sense::drag()).on_hover_cursor(egui::CursorIcon::Grab);
        if resp.drag_started() {
            self.pending_drag = Some(PathBuf::from(&s.path));
        }
        resp.on_hover_text(format!("{}\nDrag the whole file into another program", s.path));

        let wr = Rect::from_min_max(pos2(nx + nw + 18.0, y - 32.0), pos2(sim.left() - 22.0, y + 32.0));
        if wr.width() < 40.0 {
            return;
        }
        self.wave_strip(ui, wr, &s, p);
    }

    fn tag_window(&mut self, ctx: &egui::Context) {
        let Some(id) = self.view.tags else { return };
        let Some(s) = self.data.rows.iter().find(|s| s.id == id).cloned() else {
            self.view.tags = None;
            return;
        };
        let mut open = true;
        egui::Window::new("Details and tags").open(&mut open).collapsible(false).resizable(false).default_width(420.0).pivot(Align2::CENTER_CENTER).default_pos(ctx.screen_rect().center()).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.label(RichText::new(&s.name).font(bold(15.0)));
            if !s.desc.is_empty() {
                ui.label(&s.desc);
            }
            ui.label(RichText::new(&s.path).small().weak());
            if let (Some(sr), Some(ch)) = (s.sr, s.channels) {
                ui.label(RichText::new(format!("{} kHz, {ch} channels, {}", sr as f64 / 1000.0, s.ext)).weak());
            }
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                for t in s.tags.split(',').map(str::trim).filter(|t| !t.is_empty()) {
                    if ui.button(format!("{t}  ×")).on_hover_text("Remove this tag").clicked() {
                        let _ = self.tx.send(Req::Tags(id, vec![], vec![t.to_string()]));
                        self.request(true);
                    }
                }
            });
            ui.horizontal(|ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut self.tag_edit).hint_text("New tags, separated by commas").desired_width(290.0));
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if (ui.button("Add tags").clicked() || enter) && !self.tag_edit.trim().is_empty() {
                    let add = self.tag_edit.split(',').map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect();
                    let _ = self.tx.send(Req::Tags(id, add, vec![]));
                    self.tag_edit.clear();
                    self.request(true);
                }
            });
        });
        if !open {
            self.view.tags = None;
        }
    }
}

/// One line of the folder tree. Returns (arrow clicked, response of the line).
fn folder_row(ui: &mut egui::Ui, name: &str, count: i64, depth: usize, open: Option<bool>, on: bool, p: &Pal) -> (bool, egui::Response) {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 27.0), Sense::click());
    if !ui.is_rect_visible(r) {
        return (false, resp);
    }
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if on {
        surface(ui.painter(), r, 9.0, Kind::Well, p.well);
    }
    let x = r.left() + 8.0 + depth as f32 * 15.0;
    let y = r.center().y;
    let mut arrow = false;
    if let Some(open) = open {
        let a = Rect::from_center_size(pos2(x + 4.0, y), vec2(22.0, 26.0));
        let ar = ui.interact(a, resp.id.with("arrow"), Sense::click());
        icon(ui, a.center(), 10.0, if open { "down" } else { "right" }, bar_ink(p, ar.hovered()));
        arrow = ar.clicked();
    }
    let c = text(ui.painter(), pos2(r.right() - 8.0, y), Align2::RIGHT_CENTER, count, font(12.5), p.muted);
    let ink = if on || resp.hovered() { p.blue } else if count == 0 { p.muted } else { p.text };
    let at: Pos2 = pos2(x + 16.0, y);
    line(ui.painter(), at, c.left() - at.x - 8.0, name, if on { bold(13.5) } else { font(13.5) }, ink);
    (arrow, resp)
}
