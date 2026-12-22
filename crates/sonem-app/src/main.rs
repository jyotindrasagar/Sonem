#![windows_subsystem = "windows"]
//! Sonem desktop app: stacked facet filters across every library,
//! instant search, waveform preview and native drag-out to any app.

mod aipage;
mod clip;
mod similar;
mod control;
mod dragimg;
mod icons;
mod keys;
mod menu;
mod os;
mod player;
mod settings;
mod soft;
mod theme;
mod view;
mod worker;

use eframe::egui::{self, RichText, Sense, Vec2};
use menu::Act;
use player::Player;
use sonem_core::{
    db::Sound,
    decode, enrich, index,
    query::{Filter, Sort},
};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{atomic::Ordering::Relaxed, mpsc, Arc};
use std::time::{Duration, Instant};
use theme::*;
use worker::{Req, Resp};

fn main() -> eframe::Result<()> {
    if index::pool::worker_main() {
        return Ok(());
    }
    sonem_core::log_panics();
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Sonem")
            .with_icon(eframe::icon_data::from_png_bytes(include_bytes!("../../../assets/sonem-256.png")).unwrap_or_default())
            .with_inner_size([1400.0, 880.0])
            .with_min_inner_size([960.0, 600.0])
            .with_drag_and_drop(true),
        vsync: true,
        ..Default::default()
    };
    eframe::run_native("Sonem", opts, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}

/// What the piano, knobs, rail and browse panel are set to.
#[derive(Default, Clone, PartialEq)]
struct Facets {
    domain: BTreeSet<String>,
    category: BTreeSet<String>,
    instrument: BTreeSet<String>,
    kind: BTreeSet<String>,
    tag: BTreeSet<String>,
    /// Piano keys, 0 = C.
    roots: BTreeSet<usize>,
    minor: Option<bool>,
    lib: Option<String>,
    folder: Option<String>,
    /// Knob positions; 0 means any.
    tempo: f32,
    length: f32,
    tone: f32,
    loud: f32,
    fav: bool,
}

type Range = Option<(f64, f64)>;

impl Facets {
    fn key(&self) -> Option<String> {
        let mode = match self.minor {
            Some(true) => " minor",
            Some(false) => " major",
            None => "",
        };
        if self.roots.is_empty() {
            return self.minor.map(|_| mode.trim().to_string());
        }
        Some(self.roots.iter().map(|r| format!("{}{mode}", sonem_core::music::NOTES[r % 12])).collect::<Vec<_>>().join(","))
    }

    /// Low side of the knob: at most the first value. High side: at least the second.
    fn side(v: f32, low: impl Fn(f64) -> f64, high: impl Fn(f64) -> f64) -> Range {
        if v <= -soft::REST {
            Some((-1000.0, low(-v as f64)))
        } else if v >= soft::REST {
            Some((high(v as f64), 1e9))
        } else {
            None
        }
    }

    fn bpm(&self) -> Range {
        (self.tempo >= soft::REST).then(|| {
            let c = (60.0 + 120.0 * self.tempo as f64).round();
            (c - 4.0, c + 4.0)
        })
    }
    fn dur(&self) -> Range {
        Self::side(self.length, |t| 30.0 * (0.3f64 / 30.0).powf(t), |t| 5.0 * (180.0f64 / 5.0).powf(t))
    }
    fn bright(&self) -> Range {
        Self::side(self.tone, |t| 700.0 * (120.0f64 / 700.0).powf(t), |t| 350.0 * (4000.0f64 / 350.0).powf(t))
    }
    fn level(&self) -> Range {
        Self::side(self.loud, |t| -19.0 - 17.0 * t, |t| -25.0 + 14.0 * t)
    }

    /// Captions under the knobs.
    fn labels(&self) -> [String; 4] {
        let secs = |v: f64| if v < 10.0 { format!("{v:.1} s") } else if v < 60.0 { format!("{v:.0} s") } else { format!("{:.1} min", v / 60.0) };
        let word = |v: f32, lo: &str, hi: &str| {
            let w = if v < 0.0 { lo } else { hi };
            if v.abs() < soft::REST { "Any".into() } else if v.abs() > 0.6 { format!("Very {}", w.to_lowercase()) } else { w.to_string() }
        };
        [
            self.bpm().map_or("Any".into(), |b| format!("{:.0} BPM", b.0 + 4.0)),
            self.dur().map_or("Any".into(), |d| if self.length < 0.0 { format!("Under {}", secs(d.1)) } else { format!("Over {}", secs(d.0)) }),
            word(self.tone, "Dark", "Bright"),
            word(self.loud, "Quiet", "Loud"),
        ]
    }
}

struct Wave {
    id: i64,
    peaks: Vec<u8>,
}

struct App {
    tx: mpsc::Sender<Req>,
    rx: mpsc::Receiver<Resp>,
    gen: u64,
    text: String,
    facets: Facets,
    sort: Sort,
    sent: Option<(String, Facets, SortKey)>,
    data: Resp,
    sel: Option<usize>,
    scroll_to: Option<usize>,
    player: Player,
    /// Preferences, and what is on disk.
    set: settings::Settings,
    saved: settings::Settings,
    settings_page: Option<settings::Page>,
    /// Library whose removal waits for a confirmation.
    remove_ask: Option<i64>,
    unreadable: settings::Unreadable,
    shot: Option<PathBuf>,
    wave: Option<Wave>,
    wave_rx: mpsc::Receiver<Wave>,
    wave_tx: mpsc::Sender<(i64, PathBuf)>,
    /// Small direct reads (stored waveform); opened once.
    db: Option<sonem_core::Db>,
    prog: Arc<index::Progress>,
    log: Arc<std::sync::Mutex<Vec<String>>>,
    ai: Arc<std::sync::Mutex<aipage::AiState>>,
    ai_edit: aipage::AiEdit,
    /// "Find similar" steps, the current one last.
    sims: Vec<similar::Sim>,
    /// The selected part of the sound in the player.
    clip: Option<clip::Sel>,
    clip_grip: Option<clip::Grip>,
    /// The selection is being dragged out of the window.
    clip_out: bool,
    /// The shortcut the settings page is listening for, and its last message.
    key_wait: Option<keys::Waiting>,
    key_note: String,
    /// Mouse events from the control channel, one per frame.
    mouse: std::collections::VecDeque<egui::Event>,
    last_refresh: Instant,
    pending_drag: Option<PathBuf>,
    tag_edit: String,
    view: view::ViewState,
    kept: Option<Sound>,
    /// "Add folders" was pressed inside a borrowed part of the view.
    add_clicked: bool,
    focus_search: bool,
    ctl: mpsc::Receiver<control::Cmd>,
    waiting: Vec<(u64, mpsc::Sender<String>)>,
    pending_select: Option<(i64, bool)>,
    upd: Arc<std::sync::Mutex<Upd>>,
    /// When GitHub was last asked; a window left open for days still updates.
    upd_checked: Instant,
    /// Restart into the update at this time, once the command was answered.
    restart_at: Option<Instant>,
}

#[derive(Clone, PartialEq)]
enum Upd {
    Idle,
    Checking,
    Downloading(String),
    Ready(String),
    /// To be downloaded by hand: Sonem cannot replace its files where it is.
    Available(String),
    Failed(String),
    Latest,
}

#[derive(Clone, Copy, PartialEq)]
struct SortKey(u8);

fn sort_key(s: Sort) -> SortKey {
    SortKey(s as u8)
}

impl App {
    /// Check GitHub for a newer release and download it in the background.
    /// It is installed when the user clicks Restart, or when Sonem closes.
    fn check_update(&self, ctx: &egui::Context) {
        use sonem_core::update;
        if matches!(*self.upd.lock().unwrap(), Upd::Checking | Upd::Downloading(_) | Upd::Ready(_)) {
            return;
        }
        if let Some(v) = update::staged_version() {
            *self.upd.lock().unwrap() = Upd::Ready(v);
            return;
        }
        let st = self.upd.clone();
        let ctx = ctx.clone();
        *st.lock().unwrap() = Upd::Checking;
        std::thread::spawn(move || {
            let r = (|| -> anyhow::Result<Upd> {
                let Some(rel) = update::check()? else { return Ok(Upd::Latest) };
                if !update::can_install() {
                    return Ok(Upd::Available(rel.version));
                }
                *st.lock().unwrap() = Upd::Downloading(rel.version.clone());
                ctx.request_repaint();
                update::stage(&rel, |_| {})?;
                Ok(Upd::Ready(rel.version))
            })();
            *st.lock().unwrap() = r.unwrap_or_else(|e| Upd::Failed(format!("{e:#}")));
            ctx.request_repaint();
        });
    }

    fn restart_into_update(&self, ctx: &egui::Context) {
        use sonem_core::update;
        match update::apply() {
            Ok(_) => {
                let _ = update::relaunch();
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Err(e) => *self.upd.lock().unwrap() = Upd::Failed(format!("{e:#}")),
        }
    }

    fn new(cc: &eframe::CreationContext) -> Self {
        sonem_core::update::cleanup();
        theme::install(&cc.egui_ctx);
        let log: Arc<std::sync::Mutex<Vec<String>>> = Default::default();
        let (tx, rx) = worker::spawn(cc.egui_ctx.clone(), log.clone());
        let (wave_tx, wave_rx) = wave_thread(cc.egui_ctx.clone());
        let set = settings::Settings::load();
        let mut player = Player::new();
        player.set_volume(set.volume);
        player.looping = set.looping;
        let mut app = Self {
            tx,
            rx,
            gen: 0,
            text: String::new(),
            facets: Facets::default(),
            sort: Sort::Relevance,
            sent: None,
            data: Resp::default(),
            sel: None,
            scroll_to: None,
            player,
            saved: set.clone(),
            set,
            settings_page: None,
            remove_ask: None,
            unreadable: Default::default(),
            shot: None,
            wave: None,
            wave_rx,
            wave_tx,
            db: sonem_core::Db::open_default().ok(),
            prog: Arc::new(index::Progress::default()),
            log,
            ai: Default::default(),
            ai_edit: Default::default(),
            sims: vec![],
            clip: None,
            clip_grip: None,
            clip_out: false,
            key_wait: None,
            key_note: String::new(),
            mouse: Default::default(),
            last_refresh: Instant::now(),
            pending_drag: None,
            tag_edit: String::new(),
            view: Default::default(),
            kept: None,
            add_clicked: false,
            focus_search: true,
            ctl: control::spawn(cc.egui_ctx.clone()),
            waiting: vec![],
            pending_select: None,
            upd: Arc::new(std::sync::Mutex::new(Upd::Idle)),
            upd_checked: Instant::now(),
            restart_at: None,
        };
        app.look_for_ai(&cc.egui_ctx, None);
        app.apply_on_top(&cc.egui_ctx);
        app.apply_theme(&cc.egui_ctx);
        if app.updates_on() {
            app.check_update(&cc.egui_ctx);
        }
        // Closed, crashed or lost power while indexing: carry on by itself.
        if app.db.as_ref().is_some_and(|db| index::pending(db) > 0) {
            app.start_index(&cc.egui_ctx);
        }
        app
    }

    fn updates_on(&self) -> bool {
        self.set.auto_update && std::env::var("SONEM_NO_UPDATE").is_err()
    }

    fn apply_theme(&self, ctx: &egui::Context) {
        use settings::Look;
        let (pref, frame) = match self.set.look {
            Look::Light => (egui::ThemePreference::Light, egui::SystemTheme::Light),
            Look::Dark => (egui::ThemePreference::Dark, egui::SystemTheme::Dark),
            Look::Windows => (egui::ThemePreference::System, egui::SystemTheme::SystemDefault),
        };
        ctx.set_theme(pref);
        ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(frame));
    }

    fn step(&mut self, by: isize) {
        let n = self.sel.map_or(0, |s| s.saturating_add_signed(by));
        self.select(n, self.set.autoplay);
    }

    fn apply_on_top(&self, ctx: &egui::Context) {
        let level = if self.set.on_top { egui::WindowLevel::AlwaysOnTop } else { egui::WindowLevel::Normal };
        ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(level));
    }

    fn pick_folders(&mut self, ctx: &egui::Context) {
        if let Some(f) = rfd::FileDialog::new().set_title("Add sound library folders").pick_folders() {
            self.add_folders(f, ctx);
        }
    }

    fn retry_unreadable(&mut self, ctx: &egui::Context) {
        if let Some(Err(e)) = self.db.as_ref().map(index::retry_failed) {
            self.log.lock().unwrap().push(format!("{e:#}"));
        }
        self.start_index(ctx);
    }

    fn play_pause(&mut self) {
        if self.player.playing() || self.player.position().is_some() {
            self.player.toggle();
            return;
        }
        if self.selected().is_none() {
            self.select(0, false);
        }
        self.play_selected();
    }

    fn random(&mut self) {
        let n = self.data.rows.len();
        if n > 0 {
            let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64 / 100);
            self.select((t.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 20) as usize % n, true);
        }
    }

    fn set_loop(&mut self, on: bool) {
        self.set.looping = on;
        self.player.looping = on;
        // Looping is decided when a sound starts, so restart at the same place.
        if let (true, Some(p), Some(s)) = (self.player.playing(), self.player.position(), self.selected().cloned()) {
            self.player.play(std::path::Path::new(&s.path), p, s.duration.unwrap_or(0.0));
        }
    }

    fn star(&mut self, on: bool) {
        if let Some(s) = self.sel.and_then(|i| self.data.rows.get_mut(i)).or(self.kept.as_mut()) {
            s.favorite = on;
            let _ = self.tx.send(Req::Fav(s.id, on));
        }
    }

    fn reveal(&self) {
        if let Some(s) = self.selected() {
            os::reveal(&s.path);
        }
    }

    /// Put the selected file itself on the clipboard, as the file browser does.
    fn copy_file(&mut self) -> anyhow::Result<String> {
        let s = self.selected().cloned().ok_or_else(|| anyhow::anyhow!("select a sound first"))?;
        anyhow::ensure!(std::path::Path::new(&s.path).is_file(), "the file is not there: {}", s.path);
        if let Some((a, b)) = self.part() {
            let (p, used) = self.part_file().map_err(|e| anyhow::anyhow!(e))?;
            os::copy_file(&p.to_string_lossy())?;
            used.store(true, Relaxed);
            self.log.lock().unwrap().push(format!("copied {} to {} of {}", clip::clock(a), clip::clock(b), s.name));
            return Ok(format!("copied file: {}", p.display()));
        }
        os::copy_file(&s.path)?;
        self.log.lock().unwrap().push(format!("copied {}", s.name));
        Ok(format!("copied file: {}", s.path))
    }

    fn filter(&self) -> Filter {
        let mut f = Filter::parse(&self.text);
        let fc = &self.facets;
        f.domains.extend(fc.domain.iter().cloned());
        f.categories.extend(fc.category.iter().cloned());
        f.instruments.extend(fc.instrument.iter().cloned());
        f.kinds.extend(fc.kind.iter().cloned());
        f.tags.extend(fc.tag.iter().cloned());
        f.libs.extend(fc.lib.iter().cloned());
        f.key = fc.key().or(f.key);
        f.folder = fc.folder.clone().or(f.folder);
        f.bpm = f.bpm.or(fc.bpm());
        f.dur = f.dur.or(fc.dur());
        f.bright = f.bright.or(fc.bright());
        f.loud = f.loud.or(fc.level());
        f.fav |= fc.fav;
        f
    }

    fn request(&mut self, force: bool) {
        let key = (self.text.clone(), self.facets.clone(), sort_key(self.sort));
        if !force && self.sent.as_ref() == Some(&key) {
            return;
        }
        self.sims.clear();
        self.view.to_top |= self.sent.as_ref() != Some(&key);
        self.sent = Some(key);
        self.gen += 1;
        let _ = self.tx.send(Req::Search { gen: self.gen, filter: self.filter(), sort: self.sort, limit: 100_000 });
    }

    fn selected(&self) -> Option<&Sound> {
        // A filter may hide the chosen sound; it stays in the player.
        self.sel.and_then(|i| self.data.rows.get(i)).or(self.kept.as_ref())
    }

    fn select(&mut self, i: usize, play: bool) {
        if i >= self.data.rows.len() {
            return;
        }
        self.sel = Some(i);
        self.scroll_to = Some(i);
        let s = self.data.rows[i].clone();
        self.load_wave(&s);
        if play {
            self.player.play(std::path::Path::new(&s.path), 0.0, s.duration.unwrap_or(0.0));
        }
    }

    fn load_wave(&mut self, s: &Sound) {
        if self.clip.as_ref().is_some_and(|c| c.id != s.id) {
            (self.clip, self.clip_grip) = (None, None);
        }
        if self.wave.as_ref().is_some_and(|w| w.id == s.id) {
            return;
        }
        // Stored overview first (instant), full-resolution in the background.
        let peaks = self.db.as_ref().and_then(|db| db.peaks(s.id).ok().flatten()).unwrap_or_default();
        self.wave = Some(Wave { id: s.id, peaks });
        let _ = self.wave_tx.send((s.id, PathBuf::from(&s.path)));
    }

    fn start_index(&mut self, ctx: &egui::Context) {
        if self.prog.running.load(Relaxed) {
            return;
        }
        self.prog.stop.store(false, Relaxed);
        let prog = self.prog.clone();
        let log = self.log.clone();
        let use_ai = self.set.use_ai && self.settle_ai();
        let ai = self.ai_job(usize::MAX);
        let ctx = ctx.clone();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let path = sonem_core::default_db_path();
            let l = log.clone();
            let r = index::run(&path, 0, true, prog.clone(), move |m| l.lock().unwrap().push(m));
            if let Err(e) = r {
                log.lock().unwrap().push(format!("index error: {e:#}"));
            }
            if use_ai && !prog.stopped() {
                prog.running.store(true, Relaxed);
                ai();
                prog.running.store(false, Relaxed);
                *prog.stage.lock().unwrap() = if prog.stopped() { "Paused".into() } else { "Up to date".into() };
            }
            let _ = tx.send(Req::ReloadIndex);
            ctx.request_repaint();
        });
    }

    fn state_text(&self) -> String {
        let mut o = format!("query: {}\n", self.text);
        let f = &self.facets;
        let mut fl = vec![];
        fl.extend(f.domain.iter().map(|v| format!("type:{v}")));
        fl.extend(f.category.iter().map(|v| format!("cat:{v}")));
        fl.extend(f.instrument.iter().map(|v| format!("inst:{v}")));
        fl.extend(f.kind.iter().map(|v| format!("is:{v}")));
        fl.extend(f.lib.iter().map(|v| format!("lib:{v}")));
        fl.extend(f.tag.iter().map(|v| format!("tag:{v}")));
        if let Some(k) = f.key() { fl.push(format!("key:{k}")); }
        if let Some(k) = &f.folder { fl.push(format!("folder:{k}")); }
        for (name, v) in [("bpm", f.bpm()), ("dur", f.dur()), ("bright", f.bright()), ("loud", f.level())] {
            if let Some((a, b)) = v {
                fl.push(if b > 1e8 { format!("{name}:>{a:.1}") } else if a <= -1000.0 { format!("{name}:<{b:.1}") } else { format!("{name}:{a:.1}..{b:.1}") });
            }
        }
        if f.fav { fl.push("is:fav".into()); }
        o.push_str(&format!("sidebar filters: {}\n", if fl.is_empty() { "none".into() } else { fl.join(" ") }));
        if let Some(t) = self.sims.last() { o.push_str(&format!("view: similar to #{} {} by {}; `back` returns\n", t.sound.id, t.sound.name, t.describe())); }
        o.push_str(&format!("results: {}\n", self.data.total));
        match self.selected() {
            Some(s) => o.push_str(&format!("selected: {}\n  path: {}\n", sonem_core::graph::row(s), s.path)),
            None => o.push_str("selected: none\n"),
        }
        if let Some((a, b)) = self.part() { o.push_str(&format!("part: {a:.2} to {b:.2} s\n")); }
        o.push_str(&format!("playing: {}{}\n", self.player.playing(), self.player.position().map(|p| format!(" at {p:.1}s")).unwrap_or_default()));
        if let Some(m) = self.log.lock().unwrap().last() {
            o.push_str(&format!("last message: {m}\n"));
        }
        if self.prog.running.load(Relaxed) {
            o.push_str(&format!("indexing: {} {}/{}\n", self.prog.stage(), self.prog.done.load(Relaxed), self.prog.total.load(Relaxed)));
        }
        for s in self.data.rows.iter().take(25) {
            o.push_str(&sonem_core::graph::row(s));
            o.push('\n');
        }
        if self.data.rows.len() > 25 { o.push_str(&format!("... {} more\n", self.data.total - 25)); }
        o
    }

    fn handle_cmd(&mut self, ctx: &egui::Context, cmd: control::Cmd) {
        let line = cmd.line.trim().to_string();
        let (verb, arg) = line.split_once(' ').map(|(a, b)| (a.to_lowercase(), b.trim().to_string())).unwrap_or((line.to_lowercase(), String::new()));
        let id_arg = arg.trim_start_matches('#').parse::<i64>().ok();
        let mut wait = false;
        let mut reply: Option<String> = None;
        match verb.as_str() {
            "" | "state" | "status" => {}
            "help" => reply = Some(control::HELP.into()),
            "search" | "find" => { self.text = arg; self.request(true); wait = true; }
            "filter" => { self.text = format!("{} {}", self.text, arg).trim().to_string(); self.request(true); wait = true; }
            "clear" => { self.text.clear(); self.facets = Facets::default(); self.request(true); wait = true; }
            "select" | "play" if id_arg.is_some() => {
                let id = id_arg.unwrap();
                let play = verb == "play" || self.set.autoplay;
                match self.data.rows.iter().position(|s| s.id == id) {
                    Some(i) => self.select(i, play),
                    None => {
                        self.text = format!("id:{id}");
                        self.facets = Facets::default();
                        self.request(true);
                        self.pending_select = Some((id, play));
                        wait = true;
                    }
                }
            }
            "play" => { if !self.player.playing() { self.play_pause(); } }
            "random" => self.random(),
            "theme" => {
                match settings::Look::parse(&arg) {
                    Some(l) => { self.set.look = l; self.apply_theme(ctx); reply = Some(format!("theme: {arg}")); }
                    None => reply = Some("error: theme light | dark | windows".into()),
                }
            }
            "window" => match arg.split_once('x').and_then(|(w, h)| Some((w.trim().parse::<f32>().ok()?, h.trim().parse::<f32>().ok()?))) {
                Some((w, h)) => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(Vec2::new(w.clamp(960.0, 8000.0), h.clamp(600.0, 8000.0))));
                    reply = Some(format!("window: {w}x{h}"));
                }
                None => reply = Some("error: window 1400x880".into()),
            },
            "browse" => {
                self.set.sidebar = arg != "off";
                if let Some(c) = [("folders", false), ("categories", true)].iter().find(|c| c.0 == arg) { self.set.browse_categories = c.1; }
                reply = Some(format!("browse: {arg}"));
            }
            "key" => {
                self.facets.minor = if arg.contains("minor") { Some(true) } else if arg.contains("major") { Some(false) } else { None };
                self.facets.roots = arg.split(|c: char| c == ' ' || c == ',').filter_map(|k| sonem_core::music::NOTES.iter().position(|n| n.eq_ignore_ascii_case(k))).collect();
                self.request(true);
                wait = true;
            }
            "knob" => {
                let (name, v) = arg.split_once(' ').unwrap_or((&arg, "0"));
                let v = v.trim().parse::<f32>().ok().filter(|v| v.is_finite()).unwrap_or(0.0).clamp(-1.0, 1.0);
                let f = &mut self.facets;
                match name {
                    "tempo" => f.tempo = v.max(0.0),
                    "length" => f.length = v,
                    "tone" => f.tone = v,
                    "loudness" => f.loud = v,
                    _ => reply = Some("error: knob tempo|length|tone|loudness <-1..1, 0 = any>".into()),
                }
                if reply.is_none() { self.request(true); wait = true; }
            }
            "clip" => {
                let t: Vec<f64> = arg.split_whitespace().filter_map(|x| x.parse().ok()).filter(|x: &f64| x.is_finite()).collect();
                if arg == "off" {
                    self.clip = None;
                } else if let (&[a, b], true) = (&t[..], self.selected().is_some()) {
                    self.select_part(a, b);
                    reply = Some(match self.part_file() {
                        Ok((p, used)) => { used.store(true, Relaxed); p.display().to_string() }
                        Err(e) => { self.clip = None; format!("error: {e}") }
                    });
                } else {
                    reply = Some("error: select a sound, then clip <from> <to> in seconds, or clip off".into());
                }
            }
            // A mouse for scripts and tests that never moves the real one: positions in window points.
            "mouse" => {
                let n: Vec<f32> = arg.split_whitespace().skip(1).filter_map(|x| x.parse().ok()).collect();
                let at = |i: usize| egui::pos2(n[i], n[i + 1]);
                let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
                match (arg.split(' ').next(), n.len()) {
                    (Some("move"), 2) => self.mouse.push_back(egui::Event::PointerMoved(at(0))),
                    (Some("click"), 2) => self.mouse.extend([egui::Event::PointerMoved(at(0)), button(at(0), true), button(at(0), false)]),
                    (Some("drag"), 4) => {
                        self.mouse.extend([egui::Event::PointerMoved(at(0)), button(at(0), true)]);
                        self.mouse.extend((1..=8).map(|i| egui::Event::PointerMoved(at(0) + (at(2) - at(0)) * (i as f32 / 8.0))));
                        self.mouse.push_back(button(at(2), false));
                    }
                    _ => reply = Some("error: mouse move|click <x> <y>, or drag <x> <y> <x2> <y2>".into()),
                }
                if reply.is_none() { reply = Some("ok".into()); }
            }
            "copy" => reply = Some(self.copy_file().unwrap_or_else(|e| format!("error: {e:#}"))),
            "settings" => {
                let a = arg.to_lowercase();
                self.settings_page = if a == "close" { None } else {
                    Some(settings::PAGES.iter().find(|(_, n)| !a.is_empty() && n.to_lowercase().contains(&a)).map_or(settings::Page::Libraries, |p| p.0))
                };
            }
            // A minimized window is 0 pixels wide, which the picture reader cannot take.
            "screenshot" if ctx.input(|i| i.viewport().minimized == Some(true) || i.viewport().inner_rect.is_some_and(|r| r.width() < 1.0 || r.height() < 1.0)) => {
                reply = Some("error: the window is minimized".into());
            }
            "screenshot" => {
                self.shot = Some(if arg.is_empty() { sonem_core::data_dir().join("screenshot.png") } else { PathBuf::from(&arg) });
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot);
                reply = Some(format!("saving {}", self.shot.as_ref().unwrap().display()));
            }
            "next" => self.step(1),
            "prev" => self.step(-1),
            "stop" => self.player.stop(),
            "pause" => { if self.player.playing() { self.player.toggle(); } }
            "loop" => self.set_loop(arg != "off"),
            "similar" => {
                // similar [id] [tone,tempo,…]
                let mut id = None;
                let mut on = [false; 5];
                let mut bad = None;
                for w in arg.split([' ', ',']).filter(|w| !w.is_empty()) {
                    if let Ok(n) = w.trim_start_matches('#').parse::<i64>() { id = Some(n); }
                    else if let Some(i) = similar::PARTS.iter().position(|p| p.1 == w.to_lowercase()) { on[i] = true; }
                    else if w != "all" { bad = Some(w.to_string()); }
                }
                let id = id.or(self.sims.last().map(|s| s.sound.id)).or(self.selected().map(|s| s.id));
                match (bad, id) {
                    (Some(w), _) => reply = Some(format!("error: unknown '{w}'; use tone, tune, tempo, length, loudness or all")),
                    (_, None) => reply = Some("error: select a sound or give an id".into()),
                    (_, Some(id)) => {
                        self.similar(id);
                        if let Some(s) = self.sims.last_mut().filter(|s| s.sound.id == id) {
                            let has = s.values();
                            for i in 0..5 { s.on[i] = on[i] && has[i].is_some(); }
                            self.send_similar();
                            wait = true;
                        } else {
                            reply = Some(format!("error: no sound {id}"));
                        }
                    }
                }
            }
            "back" => { if self.sims.is_empty() { reply = Some("error: nothing to go back to".into()); } else { self.back(); wait = true; } }
            "keys" => reply = Some(self.keys_cmd(&arg)),
            // Like `mouse`: a key press inside the window only.
            "press" => match keys::Combo::parse(&arg) {
                Some(c) => {
                    let modifiers = egui::Modifiers { alt: c.alt, ctrl: c.command, shift: c.shift, mac_cmd: false, command: c.command };
                    for pressed in [true, false] {
                        self.mouse.push_back(egui::Event::Key { key: c.key, physical_key: None, pressed, repeat: false, modifiers });
                    }
                    reply = Some("ok".into());
                }
                None => reply = Some("error: press Ctrl+Shift+F".into()),
            },
            "ai" => reply = Some(self.ai_cmd(ctx, &arg)),
            "fav" => self.star(arg != "off"),
            "reveal" => self.reveal(),
            "index" => {
                if arg == "retry" { self.retry_unreadable(ctx); } else { self.start_index(ctx); }
                reply = Some("indexing started".into());
            }
            "pause-index" => { self.prog.stop.store(true, Relaxed); reply = Some("indexing paused; `index` continues".into()); }
            "version" => reply = Some(format!("Sonem {}", sonem_core::update::CURRENT)),
            "update" => {
                let st = self.upd.lock().unwrap().clone();
                match st {
                    Upd::Ready(v) if arg == "now" => { reply = Some(format!("installing {v} and restarting")); self.restart_at = Some(Instant::now() + Duration::from_millis(500)); }
                    Upd::Ready(v) => reply = Some(format!("update {v} downloaded; `sonem app update now` installs and restarts")),
                    Upd::Available(v) => reply = Some(format!("{v} is out: {}", sonem_core::update::PAGE)),
                    _ => { self.check_update(ctx); reply = Some("checking GitHub for updates".into()); }
                }
            }
            "add" => { self.add_folders(vec![PathBuf::from(&arg)], ctx); reply = Some(format!("added {arg}; indexing")); }
            other => reply = Some(format!("error: unknown command '{other}'\n{}", control::HELP)),
        }
        if let Some(r) = reply {
            let _ = cmd.reply.send(r);
        } else if wait {
            self.waiting.push((self.gen, cmd.reply));
        } else {
            let _ = cmd.reply.send(self.state_text());
        }
        ctx.request_repaint();
    }

    /// Apply and store changed preferences; finish a requested screenshot.
    fn after_frame(&mut self, ctx: &egui::Context) {
        if self.player.volume != self.set.volume {
            self.player.set_volume(self.set.volume);
        }
        if self.set.pause_in_background && self.player.playing() && ctx.input(|i| i.viewport().focused == Some(false)) {
            self.player.toggle();
        }
        // Not on every step of a slider drag.
        if self.set != self.saved && !ctx.input(|i| i.pointer.any_down()) {
            self.set.save();
            self.saved = self.set.clone();
        }
        if self.shot.is_some() {
            let img = ctx.input(|i| i.events.iter().find_map(|e| match e {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            }));
            if let Some((img, path)) = img.and_then(|i| Some((i, self.shot.take()?))) {
                let rgba: Vec<u8> = img.pixels.iter().flat_map(|p| p.to_array()).collect();
                let png = dragimg::png(&rgba, img.size[0] as u32, img.size[1] as u32);
                if let Err(e) = std::fs::write(&path, png) {
                    self.log.lock().unwrap().push(format!("screenshot: {e}"));
                }
            }
        }
    }

    fn add_folders(&mut self, folders: Vec<PathBuf>, ctx: &egui::Context) {
        if folders.is_empty() {
            return;
        }
        if let Ok(db) = sonem_core::Db::open_default() {
            for f in folders {
                let dir = if f.is_dir() { f } else { f.parent().map(PathBuf::from).unwrap_or(f) };
                if let Err(e) = db.add_library(&dir) {
                    self.log.lock().unwrap().push(format!("{e:#}"));
                }
            }
        }
        self.start_index(ctx);
        self.request(true);
    }
}

/// One thread draws waveforms, newest selection first: holding an arrow key
/// over a thousand files must not start a thousand decodes.
fn wave_thread(ctx: egui::Context) -> (mpsc::Sender<(i64, PathBuf)>, mpsc::Receiver<Wave>) {
    let (tx, rx) = mpsc::channel::<(i64, PathBuf)>();
    let (otx, orx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut next: Option<(i64, PathBuf)> = None;
        loop {
            let mut job = match next.take() {
                Some(j) => j,
                None => match rx.recv() {
                    Ok(j) => j,
                    Err(_) => return,
                },
            };
            while let Ok(j) = rx.try_recv() {
                job = j;
            }
            let newer = std::cell::RefCell::new(None);
            let cancelled = || {
                if let Ok(j) = rx.try_recv() {
                    *newer.borrow_mut() = Some(j);
                }
                newer.borrow().is_some()
            };
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| decode::waveform(&job.1, 1400, &cancelled)));
            if let Ok(Ok(peaks)) = r {
                let _ = otx.send(Wave { id: job.0, peaks });
                ctx.request_repaint();
            }
            next = newer.into_inner();
        }
    });
    (tx, orx)
}

fn domain_label(d: &str) -> &str {
    match d {
        "music" => "Music",
        "sfx" => "SFX",
        "tonal_sfx" => "Tonal SFX",
        "ambience" => "Ambience",
        "voice" => "Voice",
        other => other,
    }
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        if let Some(e) = self.mouse.pop_front() {
            raw.events.retain(|e| !matches!(e, egui::Event::PointerMoved(_) | egui::Event::PointerGone | egui::Event::MouseMoved(_)));
            raw.events.push(e);
            ctx.request_repaint();
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // A downloaded update is installed when Sonem closes; next launch runs it.
        if matches!(*self.upd.lock().unwrap(), Upd::Ready(_)) {
            let _ = sonem_core::update::apply();
        }
    }

    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        // ---- incoming results ----------------------------------------------------
        while let Ok(r) = self.rx.try_recv() {
            if r.gen == self.gen {
                self.kept = self.selected().cloned();
                let keep = self.kept.as_ref().map(|s| s.id);
                let mut r = r;
                if r.similar.is_some() {
                    // A list of similar sounds keeps the browse panel as it was.
                    r.facets = std::mem::take(&mut self.data.facets);
                    r.tree = std::mem::take(&mut self.data.tree);
                    r.roots = self.data.roots;
                    self.view.to_top = true;
                }
                self.data = r;
                self.forget_empty_peaks();
                self.sel = keep.and_then(|id| self.data.rows.iter().position(|s| s.id == id));
            }
        }
        if self.restart_at.is_some_and(|t| t <= Instant::now()) {
            self.restart_at = None;
            self.restart_into_update(ctx);
        } else if self.restart_at.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if self.upd_checked.elapsed() > Duration::from_secs(4 * 3600) {
            self.upd_checked = Instant::now();
            if self.updates_on() {
                self.check_update(ctx);
            }
        }
        ctx.request_repaint_after(Duration::from_secs(600)); // an idle window still gets here
        // Commands from the local control channel (AI agents, scripts).
        while let Ok(cmd) = self.ctl.try_recv() {
            self.handle_cmd(ctx, cmd);
        }
        if self.data.gen == self.gen {
            if let Some((id, play)) = self.pending_select.take() {
                match self.data.rows.iter().position(|s| s.id == id) {
                    Some(i) => self.select(i, play),
                    None => {}
                }
            }
            let state = if self.waiting.is_empty() { String::new() } else { self.state_text() };
            for (_, tx) in self.waiting.drain(..) {
                let _ = tx.send(state.clone());
            }
        }
        while let Ok(w) = self.wave_rx.try_recv() {
            if self.wave.as_ref().is_some_and(|x| x.id == w.id) {
                self.wave = Some(w);
            }
        }
        // Folders dropped from Explorer become libraries.
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
        if !dropped.is_empty() {
            self.add_folders(dropped, ctx);
        }
        let indexing = self.prog.running.load(Relaxed);
        if indexing {
            ctx.request_repaint_after(Duration::from_millis(500));
            // New files appear while scanning/analysing.
            // Not while a list of similar sounds is shown, nor before the last answer came.
            if self.last_refresh.elapsed() > Duration::from_secs(4) && self.sims.is_empty() && self.data.gen == self.gen {
                self.last_refresh = Instant::now();
                self.request(true);
            }
        }
        if self.player.playing() {
            ctx.request_repaint_after(Duration::from_millis(33));
        }

        // ---- keyboard ------------------------------------------------------------
        self.shortcuts(ctx);
        if ctx.memory(|m| m.has_focus(egui::Id::new("search"))) && ctx.input(|i| i.key_pressed(egui::Key::ArrowDown)) {
            // Leave the search box with Down and start browsing.
            ctx.memory_mut(|m| m.surrender_focus(egui::Id::new("search")));
            self.select(self.sel.map_or(0, |s| s), self.set.autoplay);
        }

        self.draw(ctx);
        if std::mem::take(&mut self.add_clicked) {
            self.act(ctx, Act::AddFolders);
        }

        // ---- native drag-out (after layout; blocks until drop) ----------------------------------
        self.settings_window(ctx);
        self.after_frame(ctx);
        self.hold_in_part();
        let mut going: Option<(PathBuf, Option<Arc<std::sync::atomic::AtomicBool>>)> = self.pending_drag.take().map(|p| (p, None));
        if std::mem::take(&mut self.clip_out) {
            match self.part_file() {
                Ok((p, used)) => going = Some((p, Some(used))),
                Err(e) => self.log.lock().unwrap().push(e),
            }
        }
        if let Some((path, used)) = going {
            if self.set.stop_on_drag {
                self.player.stop();
            }
            let mut peaks = self.wave.as_ref().map(|w| w.peaks.clone()).unwrap_or_default();
            if let (Some(_), Some((a, b)), Some(d)) = (&used, self.part(), self.selected().and_then(|s| s.duration)) {
                let at = |t: f64| ((t / d * peaks.len() as f64) as usize).min(peaks.len());
                peaks = peaks[at(a)..at(b).max(at(a))].to_vec();
            }
            let sent = if std::env::var_os("SONEM_FAKE_DRAG").is_some() {
                // Tests: without a pressed button Windows would drop the file wherever the real mouse is.
                self.log.lock().unwrap().push(format!("dragged {}", path.display()));
                Ok(true)
            } else {
                os::drag_out(frame, path, dragimg::chip(&peaks))
            };
            match sent {
                Ok(dropped) => {
                    if let Some(u) = used.filter(|_| dropped) { u.store(true, Relaxed) }
                }
                Err(e) => self.log.lock().unwrap().push(e),
            }
            // The OS drag loop swallowed the button release; reset pointer state.
            ctx.input_mut(|i| i.pointer = Default::default());
        }

        self.request(false);
    }
}
