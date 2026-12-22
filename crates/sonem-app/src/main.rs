#![windows_subsystem = "windows"]
//! Sonem desktop app: stacked facet filters across every library,
//! instant search, waveform preview and native drag-out to any app.

mod control;
mod dragimg;
mod menu;
mod player;
mod settings;
mod worker;

use eframe::egui::{self, Color32, RichText, Sense, Stroke, Vec2};
use egui_extras::{Column, TableBuilder};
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
use worker::{Req, Resp};

const MINT: Color32 = Color32::from_rgb(110, 231, 200);
const BG: Color32 = Color32::from_rgb(11, 17, 26);
const PANEL: Color32 = Color32::from_rgb(15, 23, 34);
const DIM: Color32 = Color32::from_rgb(130, 146, 166);
const WARN: Color32 = Color32::from_rgb(240, 170, 110);

fn main() -> eframe::Result<()> {
    if index::pool::worker_main() {
        return Ok(());
    }
    sonem_core::log_panics();
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Sonem")
            .with_inner_size([1280.0, 780.0])
            .with_min_inner_size([760.0, 420.0])
            .with_drag_and_drop(true),
        vsync: true,
        ..Default::default()
    };
    eframe::run_native("Sonem", opts, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}

#[derive(Default, Clone, PartialEq)]
struct Facets {
    domain: BTreeSet<String>,
    category: BTreeSet<String>,
    instrument: BTreeSet<String>,
    kind: BTreeSet<String>,
    key: Option<String>,
    lib: BTreeSet<String>,
    folder: Option<String>,
    tag: BTreeSet<String>,
    bpm: Option<(f64, f64)>,
    dur: Option<(f64, f64)>,
    tonal: Option<bool>,
    fav: bool,
}

struct Wave {
    id: i64,
    peaks: Vec<u8>,
    hires: bool,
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
    ai_models: Arc<std::sync::Mutex<Vec<String>>>,
    last_refresh: Instant,
    pending_drag: Option<PathBuf>,
    tag_edit: String,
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
                let _ = update::relaunch("SonemApp.exe");
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Err(e) => *self.upd.lock().unwrap() = Upd::Failed(format!("{e:#}")),
        }
    }

    fn new(cc: &eframe::CreationContext) -> Self {
        sonem_core::update::cleanup();
        style(&cc.egui_ctx);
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
            data: Resp { gen: 0, rows: vec![], total: 0, facets: vec![], libs: vec![], title: None, tree: vec![] },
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
            ai_models: Default::default(),
            last_refresh: Instant::now(),
            pending_drag: None,
            tag_edit: String::new(),
            focus_search: true,
            ctl: control::spawn(cc.egui_ctx.clone()),
            waiting: vec![],
            pending_select: None,
            upd: Arc::new(std::sync::Mutex::new(Upd::Idle)),
            upd_checked: Instant::now(),
            restart_at: None,
        };
        app.find_models(&cc.egui_ctx);
        app.apply_on_top(&cc.egui_ctx);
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

    /// Asking Ollama can take seconds when it is not running: never on the UI thread.
    fn find_models(&self, ctx: &egui::Context) {
        let (m, ctx) = (self.ai_models.clone(), ctx.clone());
        std::thread::spawn(move || {
            let found = enrich::models(enrich::DEFAULT_URL).unwrap_or_default();
            *m.lock().unwrap() = found;
            ctx.request_repaint();
        });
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
        if self.sel.is_none() {
            self.select(0, false);
        }
        if let Some(s) = self.selected().cloned() {
            self.player.play(std::path::Path::new(&s.path), 0.0, s.duration.unwrap_or(0.0));
        }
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

    fn similar(&mut self, id: i64) {
        self.gen += 1;
        let _ = self.tx.send(Req::Similar { gen: self.gen, id });
        // Keep the similar list until the search or filters change.
        self.sent = Some((self.text.clone(), self.facets.clone(), sort_key(self.sort)));
    }

    fn star(&mut self, on: bool) {
        if let Some(s) = self.sel.and_then(|i| self.data.rows.get_mut(i)) {
            s.favorite = on;
            let _ = self.tx.send(Req::Fav(s.id, on));
        }
    }

    fn reveal(&self) {
        if let Some(s) = self.selected() {
            let _ = std::process::Command::new("explorer").arg(format!("/select,{}", s.path)).spawn();
        }
    }

    /// Put the selected file itself on the clipboard, as Explorer does.
    fn copy_file(&self) -> anyhow::Result<String> {
        let s = self.selected().ok_or_else(|| anyhow::anyhow!("select a sound first"))?;
        anyhow::ensure!(std::path::Path::new(&s.path).is_file(), "the file is not there: {}", s.path);
        let _open = clipboard_win::Clipboard::new_attempts(10).map_err(|e| anyhow::anyhow!("clipboard is busy: {e}"))?;
        clipboard_win::raw::empty().and_then(|_| clipboard_win::raw::set_file_list(&[s.path.as_str()])).map_err(|e| anyhow::anyhow!("{e}"))?;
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
        if fc.key.is_some() {
            f.key = fc.key.clone();
        }
        if fc.folder.is_some() {
            f.folder = fc.folder.clone();
        }
        f.bpm = f.bpm.or(fc.bpm);
        f.dur = f.dur.or(fc.dur);
        f.tonal = f.tonal.or(fc.tonal);
        f.fav |= fc.fav;
        f
    }

    fn request(&mut self, force: bool) {
        let key = (self.text.clone(), self.facets.clone(), sort_key(self.sort));
        if !force && self.sent.as_ref() == Some(&key) {
            return;
        }
        self.sent = Some(key);
        self.gen += 1;
        let _ = self.tx.send(Req::Search { gen: self.gen, filter: self.filter(), sort: self.sort, limit: 5000 });
    }

    fn selected(&self) -> Option<&Sound> {
        self.sel.and_then(|i| self.data.rows.get(i))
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
        if self.wave.as_ref().is_some_and(|w| w.id == s.id) {
            return;
        }
        // Stored overview first (instant), full-resolution in the background.
        let peaks = self.db.as_ref().and_then(|db| db.peaks(s.id).ok().flatten()).unwrap_or_default();
        self.wave = Some(Wave { id: s.id, peaks, hires: false });
        let _ = self.wave_tx.send((s.id, PathBuf::from(&s.path)));
    }

    fn start_index(&mut self, ctx: &egui::Context) {
        if self.prog.running.load(Relaxed) {
            return;
        }
        self.prog.stop.store(false, Relaxed);
        let prog = self.prog.clone();
        let log = self.log.clone();
        let (use_ai, model) = (self.set.use_ai, self.set.ai_model.clone());
        let ctx = ctx.clone();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let path = sonem_core::default_db_path();
            let l = log.clone();
            let r = index::run(&path, 0, true, prog.clone(), move |m| l.lock().unwrap().push(m));
            if let Err(e) = r {
                log.lock().unwrap().push(format!("index error: {e:#}"));
            }
            if use_ai && !model.is_empty() && !prog.stopped() {
                prog.running.store(true, Relaxed);
                if let Ok(db) = sonem_core::Db::open(&path) {
                    let l = log.clone();
                    let r = enrich::run(&db, enrich::DEFAULT_URL, &model, usize::MAX, &prog, move |m| l.lock().unwrap().push(m));
                    if let Err(e) = r {
                        log.lock().unwrap().push(format!("AI error: {e:#}"));
                    }
                }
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
        if let Some(k) = &f.key { fl.push(format!("key:{k}")); }
        if let Some(k) = &f.folder { fl.push(format!("folder:{k}")); }
        if let Some((a, b)) = f.bpm { fl.push(format!("bpm:{a}..{b}")); }
        if let Some((a, b)) = f.dur { fl.push(format!("dur:{a}..{b}")); }
        if f.fav { fl.push("is:fav".into()); }
        o.push_str(&format!("sidebar filters: {}\n", if fl.is_empty() { "none".into() } else { fl.join(" ") }));
        if let Some(t) = &self.data.title { o.push_str(&format!("view: {t}\n")); }
        o.push_str(&format!("results: {}\n", self.data.total));
        match self.selected() {
            Some(s) => o.push_str(&format!("selected: {}\n  path: {}\n", sonem_core::graph::row(s), s.path)),
            None => o.push_str("selected: none\n"),
        }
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
            "copy" => reply = Some(self.copy_file().unwrap_or_else(|e| format!("error: {e:#}"))),
            "settings" => {
                let a = arg.to_lowercase();
                self.settings_page = if a == "close" { None } else {
                    Some(settings::PAGES.iter().find(|(_, n)| !a.is_empty() && n.to_lowercase().contains(&a)).map_or(settings::Page::Libraries, |p| p.0))
                };
            }
            "screenshot" => {
                self.shot = Some(if arg.is_empty() { sonem_core::data_dir().join("screenshot.png") } else { PathBuf::from(&arg) });
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot);
                reply = Some(format!("saving {}", self.shot.as_ref().unwrap().display()));
            }
            "next" => { let n = self.sel.map_or(0, |s| s + 1); self.select(n, self.set.autoplay); }
            "prev" => { let n = self.sel.map_or(0, |s| s.saturating_sub(1)); self.select(n, self.set.autoplay); }
            "stop" => self.player.stop(),
            "pause" => { if self.player.playing() { self.player.toggle(); } }
            "loop" => self.set_loop(arg != "off"),
            "similar" => {
                let id = id_arg.or(self.selected().map(|s| s.id));
                match id {
                    Some(id) => {
                        self.similar(id);
                        wait = true;
                    }
                    None => reply = Some("error: select a sound or give an id".into()),
                }
            }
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
                let _ = otx.send(Wave { id: job.0, peaks, hires: true });
                ctx.request_repaint();
            }
            next = newer.into_inner();
        }
    });
    (tx, orx)
}

fn style(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.panel_fill = PANEL;
    v.window_fill = PANEL;
    v.extreme_bg_color = BG;
    v.faint_bg_color = Color32::from_rgb(18, 28, 40);
    v.selection.bg_fill = Color32::from_rgb(18, 74, 72);
    v.selection.stroke = Stroke::new(1.0_f32, MINT);
    v.hyperlink_color = MINT;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(30, 42, 56));
    ctx.set_visuals(v);
    let mut s = (*ctx.style()).clone();
    // Names are for looking at, not for copying: no text cursor over them.
    s.interaction.selectable_labels = false;
    s.spacing.item_spacing = Vec2::new(6.0, 3.0);
    s.spacing.button_padding = Vec2::new(6.0, 2.0);
    s.spacing.interact_size.y = 20.0;
    for (ts, size) in [
        (egui::TextStyle::Body, 13.0),
        (egui::TextStyle::Button, 13.0),
        (egui::TextStyle::Small, 11.0),
        (egui::TextStyle::Heading, 15.0),
        (egui::TextStyle::Monospace, 12.0),
    ] {
        s.text_styles.insert(ts, egui::FontId::proportional(size));
    }
    ctx.set_style(s);
}

fn fmt_dur(d: Option<f64>) -> String {
    match d {
        Some(d) if d >= 60.0 => format!("{}:{:02}", (d / 60.0) as u32, (d % 60.0) as u32),
        Some(d) => format!("{d:.1}s"),
        None => "".into(),
    }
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

/// One facet section: clickable values with live counts.
fn facet_list(ui: &mut egui::Ui, title: &str, values: &[(String, i64)], selected: &mut BTreeSet<String>, label: impl Fn(&str) -> String, max: usize) -> bool {
    let mut changed = false;
    if values.is_empty() && selected.is_empty() {
        return false;
    }
    egui::CollapsingHeader::new(RichText::new(title).color(DIM).small().strong())
        .id_salt(title)
        .default_open(true)
        .show(ui, |ui| {
            // Selected values stay visible even when the current query hides them.
            for s in selected.clone() {
                if !values.iter().any(|(v, _)| *v == s) && ui.selectable_label(true, label(&s)).clicked() {
                    selected.remove(&s);
                    changed = true;
                }
            }
            for (v, c) in values.iter().take(max) {
                let on = selected.contains(v);
                let text = RichText::new(format!("{}  {}", label(v), c));
                if ui.selectable_label(on, text).clicked() {
                    if on {
                        selected.remove(v);
                    } else {
                        selected.insert(v.clone());
                    }
                    changed = true;
                }
            }
        });
    changed
}

/// One collapsible folder row: "Name  sounds · N folders".
fn folder_node(ui: &mut egui::Ui, n: &sonem_core::query::FolderNode, fc: &mut Facets, is_lib: bool) {
    let sel = !is_lib && fc.folder.as_deref() == Some(n.path.as_str()) && fc.lib.contains(&n.lib);
    let label = if n.children.is_empty() {
        format!("{}  {}", n.name, n.sounds)
    } else {
        format!("{}  {} · {} folders", n.name, n.sounds, n.children.len())
    };
    let pick = |fc: &mut Facets| {
        fc.lib = std::iter::once(n.lib.clone()).collect();
        fc.folder = if is_lib { None } else { Some(n.path.clone()) };
    };
    if n.children.is_empty() {
        ui.horizontal(|ui| {
            ui.add_space(18.0);
            if ui.selectable_label(sel, label).clicked() {
                pick(fc);
            }
        });
        return;
    }
    let id = ui.make_persistent_id(("folder", &n.lib, &n.path));
    egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false)
        .show_header(ui, |ui| {
            if ui.selectable_label(sel, label).clicked() {
                pick(fc);
            }
        })
        .body(|ui| {
            // Only built while open, so huge trees cost nothing when collapsed.
            for c in &n.children {
                folder_node(ui, c, fc, false);
            }
        });
}

impl eframe::App for App {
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
                let keep = self.selected().map(|s| s.id);
                self.data = r;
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
            if self.last_refresh.elapsed() > Duration::from_secs(4) && self.data.title.is_none() && self.data.gen == self.gen {
                self.last_refresh = Instant::now();
                self.request(true);
            }
        }
        if self.player.playing() {
            ctx.request_repaint_after(Duration::from_millis(33));
        }

        // ---- keyboard ------------------------------------------------------------
        let typing = ctx.memory(|m| m.focused().is_some()) && ctx.wants_keyboard_input();
        self.shortcuts(ctx);
        if !typing {
            let (down, up) = ctx.input(|i| (i.key_pressed(egui::Key::ArrowDown), i.key_pressed(egui::Key::ArrowUp)));
            if down {
                let n = self.sel.map_or(0, |s| s + 1);
                self.select(n, self.set.autoplay);
            }
            if up {
                let n = self.sel.map_or(0, |s| s.saturating_sub(1));
                self.select(n, self.set.autoplay);
            }
        } else if ctx.input(|i| i.key_pressed(egui::Key::ArrowDown)) {
            // Leave the search box with Down and start browsing.
            ctx.memory_mut(|m| m.surrender_focus(egui::Id::new("search")));
            self.select(self.sel.map_or(0, |s| s), self.set.autoplay);
        }

        // ---- top bar ---------------------------------------------------------------
        egui::TopBottomPanel::top("top").frame(egui::Frame::none().fill(BG).inner_margin(egui::Margin::symmetric(10.0, 7.0))).show(ctx, |ui| {
            self.menu_bar(ui, ctx);
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Sonem").color(MINT).strong().size(16.0))
                    .on_hover_text(format!("Sonem {}", sonem_core::update::CURRENT));
                let upd = self.upd.lock().unwrap().clone();
                match upd {
                    Upd::Ready(v) => {
                        if ui.add(egui::Button::new(RichText::new(format!("Update to {v} · Restart")).color(BG)).fill(MINT)).clicked() {
                            self.restart_into_update(ctx);
                        }
                    }
                    Upd::Downloading(v) => {
                        ui.label(RichText::new(format!("Downloading {v}…")).small().color(DIM));
                    }
                    Upd::Failed(e) => {
                        if ui.small_button("Update failed · retry").on_hover_text(e).clicked() {
                            *self.upd.lock().unwrap() = Upd::Idle;
                            self.check_update(ctx);
                        }
                    }
                    _ => {}
                }
                let w = (ui.available_width() - 225.0).max(200.0);
                let r = ui.add(
                    egui::TextEdit::singleline(&mut self.text)
                        .id(egui::Id::new("search"))
                        .hint_text("Search all libraries…  e.g. rustle cloth   hihat is:oneshot   type:tonal key:F#   bpm:118..126 is:loop")
                        .desired_width(w),
                );
                if self.focus_search {
                    r.request_focus();
                    self.focus_search = false;
                }
                ui.label(RichText::new(format!("{} sounds", self.data.total)).color(DIM));
                egui::ComboBox::from_id_salt("sort")
                    .selected_text(match self.sort {
                        Sort::Relevance => "Best match",
                        Sort::Name => "Name",
                        Sort::Duration => "Length",
                        Sort::Bpm => "BPM",
                        Sort::Key => "Key",
                        Sort::Recent => "Newest",
                    })
                    .width(90.0)
                    .show_ui(ui, |ui| {
                        for (s, l) in [(Sort::Relevance, "Best match"), (Sort::Name, "Name"), (Sort::Duration, "Length"), (Sort::Bpm, "BPM"), (Sort::Key, "Key"), (Sort::Recent, "Newest")] {
                            ui.selectable_value(&mut self.sort, s, l);
                        }
                    });
                if ui.button(RichText::new("⚙").size(16.0)).on_hover_text("Settings: libraries, indexing, local AI, playback, updates").clicked() {
                    self.settings_page = if self.settings_page.is_some() { None } else { Some(settings::Page::Libraries) };
                }
            });
            if indexing || !self.log.lock().unwrap().is_empty() {
                ui.horizontal(|ui| {
                    let stage = self.prog.stage();
                    let (d, t) = (self.prog.done.load(Relaxed), self.prog.total.load(Relaxed));
                    if indexing {
                        if ui.small_button("Pause").clicked() {
                            self.prog.stop.store(true, Relaxed);
                        }
                        let frac = if t > 0 { d as f32 / t as f32 } else { 0.0 };
                        let bad = self.prog.failed.load(Relaxed);
                        let bad = if bad > 0 { format!("  ({bad} unreadable)") } else { String::new() };
                        ui.add(egui::ProgressBar::new(frac).desired_width(220.0).desired_height(10.0));
                        ui.label(RichText::new(format!("{stage}  {d}/{t}{bad}  {}", self.prog.current())).small().color(DIM));
                    } else if let Some(last) = self.log.lock().unwrap().last() {
                        ui.label(RichText::new(format!("{stage} · {last}")).small().color(DIM));
                    }
                });
            }
            // Active filter chips.
            let mut chips: Vec<(String, Box<dyn Fn(&mut Facets)>)> = vec![];
            let fc = self.facets.clone();
            for v in &fc.domain {
                let v2 = v.clone();
                chips.push((domain_label(v).to_string(), Box::new(move |f: &mut Facets| { f.domain.remove(&v2); })));
            }
            for (set, name) in [(&fc.category, "cat"), (&fc.instrument, "inst"), (&fc.kind, "is"), (&fc.lib, "lib"), (&fc.tag, "tag")] {
                for v in set {
                    let v2 = v.clone();
                    let n = name;
                    chips.push((format!("{n}: {v}"), Box::new(move |f: &mut Facets| {
                        match n {
                            "cat" => f.category.remove(&v2),
                            "inst" => f.instrument.remove(&v2),
                            "is" => f.kind.remove(&v2),
                            "lib" => f.lib.remove(&v2),
                            _ => f.tag.remove(&v2),
                        };
                    })));
                }
            }
            if let Some(k) = &fc.key {
                chips.push((format!("key: {k}"), Box::new(|f: &mut Facets| f.key = None)));
            }
            if let Some(k) = &fc.folder {
                chips.push((format!("folder: {k}"), Box::new(|f: &mut Facets| f.folder = None)));
            }
            ui.horizontal_wrapped(|ui| {
                for (label, remove) in chips {
                    if ui.add(egui::Button::new(RichText::new(format!("{label}  ✕")).small()).fill(Color32::from_rgb(18, 60, 60))).clicked() {
                        remove(&mut self.facets);
                    }
                }
                // Range filters and toggles.
                let mut bpm_on = self.facets.bpm.is_some();
                if ui.checkbox(&mut bpm_on, RichText::new("BPM").small()).changed() {
                    self.facets.bpm = bpm_on.then_some((115.0, 130.0));
                }
                if let Some((a, b)) = &mut self.facets.bpm {
                    ui.add(egui::DragValue::new(a).range(40.0..=300.0).speed(0.5));
                    ui.label("–");
                    ui.add(egui::DragValue::new(b).range(40.0..=300.0).speed(0.5));
                }
                let mut dur_on = self.facets.dur.is_some();
                if ui.checkbox(&mut dur_on, RichText::new("Length").small()).changed() {
                    self.facets.dur = dur_on.then_some((0.0, 5.0));
                }
                if let Some((a, b)) = &mut self.facets.dur {
                    ui.add(egui::DragValue::new(a).range(0.0..=3600.0).speed(0.1).suffix("s"));
                    ui.label("–");
                    ui.add(egui::DragValue::new(b).range(0.0..=3600.0).speed(0.1).suffix("s"));
                }
                let mut t = self.facets.tonal;
                egui::ComboBox::from_id_salt("tonal")
                    .selected_text(match t { Some(true) => "Tonal", Some(false) => "Noisy", None => "Tonal/noisy" })
                    .width(90.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut t, None, "Any");
                        ui.selectable_value(&mut t, Some(true), "Tonal (pitched)");
                        ui.selectable_value(&mut t, Some(false), "Noisy");
                    });
                self.facets.tonal = t;
                ui.toggle_value(&mut self.facets.fav, "★ Favorites");
                if self.facets != Facets::default() && ui.small_button("Clear all").clicked() {
                    self.facets = Facets::default();
                }
            });
        });

        // ---- facet sidebar -------------------------------------------------------------
        let mut add = false;
        egui::SidePanel::left("facets").resizable(true).default_width(235.0).min_width(170.0).show_animated(ctx, self.set.sidebar, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                let get = |name: &str| self.data.facets.iter().find(|(n, _)| *n == name).map(|(_, v)| v.clone()).unwrap_or_default();
                let mut fc = self.facets.clone();
                // Libraries: always list all, with counts under the current query.
                let lib_counts = get("lib");
                let libs: Vec<(String, i64)> = self
                    .data
                    .libs
                    .iter()
                    .map(|l| (l.name.clone(), lib_counts.iter().find(|(n, _)| *n == l.name).map(|x| x.1).unwrap_or(0)))
                    .collect();
                if libs.is_empty() {
                    ui.add_space(8.0);
                    ui.label(RichText::new("No libraries yet.\nDrop folders here or add them below.\nSonem searches across all of them.").color(DIM));
                    if ui.button("+ Add folders").clicked() {
                        add = true;
                    }
                }
                facet_list(ui, "LIBRARIES", &libs, &mut fc.lib, |s| s.to_string(), 100);
                facet_list(ui, "TYPE", &get("domain"), &mut fc.domain, |s| domain_label(s).to_string(), 10);
                facet_list(ui, "CATEGORY", &get("category"), &mut fc.category, |s| s.to_string(), 60);
                facet_list(ui, "INSTRUMENT", &get("instrument"), &mut fc.instrument, |s| s.to_string(), 40);
                facet_list(ui, "KIND", &get("kind"), &mut fc.kind, |s| s.to_string(), 10);
                // Key: single choice.
                let keys = get("key");
                if !keys.is_empty() || fc.key.is_some() {
                    egui::CollapsingHeader::new(RichText::new("KEY").color(DIM).small().strong()).default_open(false).show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            for (k, c) in &keys {
                                let short = k.replace(" minor", "m").replace(" major", "");
                                let on = fc.key.as_deref() == Some(k.as_str());
                                if ui.selectable_label(on, format!("{short} {c}")).clicked() {
                                    fc.key = if on { None } else { Some(k.clone()) };
                                }
                            }
                        });
                        ui.label(RichText::new("Pitched SFX by note: type key:F# in search").small().color(DIM));
                    });
                }
                // Folder tree: libraries start collapsed at their top folders;
                // each level opens on click. Clicking a name filters to that subtree.
                let tree = self.data.tree.clone();
                if !tree.is_empty() {
                    egui::CollapsingHeader::new(RichText::new("FOLDERS").color(DIM).small().strong()).default_open(true).show(ui, |ui| {
                        if fc.folder.is_some() && ui.small_button("Show all folders").clicked() {
                            fc.folder = None;
                        }
                        for lib in &tree {
                            folder_node(ui, lib, &mut fc, true);
                        }
                    });
                }
                facet_list(ui, "TAGS", &get("tag"), &mut fc.tag, |s| s.to_string(), 60);
                self.facets = fc;
            });
        });

        if add {
            self.act(ctx, Act::AddFolders);
        }

        // ---- preview / waveform ------------------------------------------------------------
        egui::TopBottomPanel::bottom("preview").resizable(false).exact_height(132.0).frame(egui::Frame::none().fill(BG).inner_margin(egui::Margin::symmetric(10.0, 6.0))).show(ctx, |ui| {
            let Some(s) = self.selected().cloned() else {
                ui.centered_and_justified(|ui| ui.label(RichText::new("Select a sound · Up/Down browse · Space play · drag a row into Premiere, a DAW or Explorer").color(DIM)));
                return;
            };
            ui.horizontal(|ui| {
                let playing = self.player.playing();
                if ui.button(if playing { "⏸" } else { "▶" }).clicked() {
                    self.play_pause();
                }
                if ui.selectable_label(self.set.looping, "⟲").on_hover_text("Loop").clicked() {
                    self.set_loop(!self.set.looping);
                }
                ui.checkbox(&mut self.set.autoplay, RichText::new("Auto-play").small());
                ui.add(egui::Slider::new(&mut self.set.volume, 0.0..=1.0).show_value(false));
                let star = if s.favorite { "★" } else { "☆" };
                if ui.button(star).clicked() {
                    self.star(!s.favorite);
                }
                if ui.button("≈ Similar").on_hover_text("Sounds that sound like this one (spectrum, timbre, pitch, envelope)").clicked() {
                    self.similar(s.id);
                }
                if ui.button("Copy file").on_hover_text("Ctrl+C").clicked() {
                    self.act(ctx, Act::Copy);
                }
                if ui.button("Show in Explorer").clicked() {
                    self.reveal();
                }
                ui.label(RichText::new(&s.name).strong());
                let mut info = vec![domain_label(&s.domain).to_string()];
                for x in [&s.category, &s.instrument, &s.kind, &s.musical_key] {
                    if !x.is_empty() {
                        info.push(x.clone());
                    }
                }
                if !s.note.is_empty() {
                    info.push(format!("note {}", s.note));
                }
                if let Some(b) = s.bpm {
                    info.push(format!("{b:.0} BPM"));
                }
                info.push(fmt_dur(s.duration));
                if let (Some(sr), Some(ch)) = (s.sr, s.channels) {
                    info.push(format!("{:.1} kHz {}ch", sr as f64 / 1000.0, ch));
                }
                ui.label(RichText::new(info.join(" · ")).color(DIM));
            });
            // Waveform.
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 58.0), Sense::click_and_drag());
            let painter = ui.painter_at(rect);
            painter.rect_filled(rect, 4.0, Color32::from_rgb(14, 22, 32));
            // A sound that is not analysed yet has no stored waveform: draw nothing.
            if let Some(w) = self.wave.as_ref().filter(|w| !w.peaks.is_empty()) {
                let n = w.peaks.len();
                let mid = rect.center().y;
                let cols = rect.width() as usize;
                let pos = self.player.position();
                let dur = s.duration.unwrap_or(0.0);
                let play_x = pos.filter(|_| dur > 0.0).map(|p| rect.left() + (p / dur) as f32 * rect.width());
                for x in 0..cols {
                    let a = x * n / cols;
                    let b = ((x + 1) * n / cols).max(a + 1).min(n);
                    let v = w.peaks[a.min(n - 1)..b].iter().copied().max().unwrap_or(0) as f32 / 255.0;
                    let h = (v * rect.height() * 0.48).max(0.5);
                    let px = rect.left() + x as f32;
                    let col = if play_x.is_some_and(|p| px <= p) { MINT } else { Color32::from_rgb(70, 120, 125) };
                    painter.line_segment([egui::pos2(px, mid - h), egui::pos2(px, mid + h)], Stroke::new(1.0_f32, col));
                }
                if let Some(p) = play_x {
                    painter.line_segment([egui::pos2(p, rect.top()), egui::pos2(p, rect.bottom())], Stroke::new(1.0_f32, Color32::WHITE));
                }
                if !w.hires {
                    painter.text(rect.right_top() + Vec2::new(-6.0, 4.0), egui::Align2::RIGHT_TOP, "…", egui::FontId::proportional(11.0), DIM);
                }
            }
            if resp.clicked() || resp.dragged() {
                if let (Some(p), Some(d)) = (resp.interact_pointer_pos(), s.duration) {
                    let t = ((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0) as f64 * d;
                    if self.player.position().is_some() {
                        self.player.seek(t);
                    } else {
                        self.player.play(std::path::Path::new(&s.path), t, d);
                    }
                }
            }
            if resp.drag_started() && resp.dragged_by(egui::PointerButton::Secondary) {
                self.pending_drag = Some(PathBuf::from(&s.path));
            }
            ui.horizontal(|ui| {
                let desc = if s.desc.is_empty() { String::new() } else { format!("{}  ·  ", s.desc) };
                ui.label(RichText::new(format!("{desc}{}", s.tags)).small().color(DIM));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let r = ui.add(egui::TextEdit::singleline(&mut self.tag_edit).hint_text("+tag -tag").desired_width(140.0));
                    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !self.tag_edit.trim().is_empty() {
                        let (mut add, mut rm) = (vec![], vec![]);
                        for t in self.tag_edit.split(',').flat_map(|x| x.split_whitespace()) {
                            match t.strip_prefix('-') {
                                Some(x) => rm.push(x.to_string()),
                                None => add.push(t.trim_start_matches('+').to_string()),
                            }
                        }
                        let _ = self.tx.send(Req::Tags(s.id, add, rm));
                        self.tag_edit.clear();
                        self.request(true);
                    }
                });
            });
        });

        // ---- results table -------------------------------------------------------------------
        egui::CentralPanel::default().frame(egui::Frame::none().fill(BG).inner_margin(egui::Margin::symmetric(6.0, 4.0))).show(ctx, |ui| {
            if let Some(t) = self.data.title.clone() {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(t).color(MINT));
                    if ui.small_button("Back to search").clicked() {
                        self.request(true);
                    }
                });
            }
            let rows = self.data.rows.len();
            let mut clicked: Option<usize> = None;
            let mut drag_from: Option<usize> = None;
            let mut menu: Option<(usize, Act)> = None;
            let mut table = TableBuilder::new(ui)
                .striped(true)
                .sense(Sense::click_and_drag())
                .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
                .column(Column::exact(16.0))
                .column(Column::initial(300.0).at_least(120.0).clip(true).resizable(true))
                .column(Column::initial(150.0).clip(true).resizable(true))
                .column(Column::initial(56.0))
                .column(Column::initial(80.0).clip(true))
                .column(Column::initial(46.0))
                .column(Column::initial(240.0).clip(true).resizable(true))
                .column(Column::remainder().clip(true));
            if let Some(i) = self.scroll_to.take() {
                table = table.scroll_to_row(i, None);
            }
            table
                .header(18.0, |mut h| {
                    for t in ["", "Name", "Type", "Length", "Key / note", "BPM", "Tags", "Library · folder"] {
                        h.col(|ui| {
                            ui.label(RichText::new(t).small().color(DIM));
                        });
                    }
                })
                .body(|body| {
                    body.rows(20.0, rows, |mut row| {
                        let i = row.index();
                        let s = &self.data.rows[i];
                        row.set_selected(self.sel == Some(i));
                        row.col(|ui| {
                            if s.favorite {
                                ui.label(RichText::new("★").color(MINT).small());
                            }
                        });
                        row.col(|ui| {
                            ui.label(&s.name);
                        });
                        row.col(|ui| {
                            let mut t = domain_label(&s.domain).to_string();
                            if !s.instrument.is_empty() {
                                t = format!("{t} · {}", s.instrument);
                            } else if !s.category.is_empty() {
                                t = format!("{t} · {}", s.category.to_lowercase());
                            }
                            if s.kind == "loop" {
                                t.push_str(" ⟲");
                            }
                            ui.label(RichText::new(t).color(DIM));
                        });
                        row.col(|ui| {
                            ui.label(RichText::new(fmt_dur(s.duration)).color(DIM));
                        });
                        row.col(|ui| {
                            let k = if !s.musical_key.is_empty() { s.musical_key.replace(" minor", "m").replace(" major", "") } else { s.note.clone() };
                            ui.label(RichText::new(k).color(MINT));
                        });
                        row.col(|ui| {
                            if let Some(b) = s.bpm {
                                ui.label(format!("{b:.0}"));
                            }
                        });
                        row.col(|ui| {
                            ui.label(RichText::new(&s.tags).small().color(DIM));
                        });
                        row.col(|ui| {
                            ui.label(RichText::new(format!("{} · {}", s.lib, s.folder)).small().color(DIM));
                        });
                        let r = row.response();
                        if r.clicked() {
                            clicked = Some(i);
                        }
                        r.context_menu(|ui| {
                            for (t, a) in [("Copy file", Act::Copy), ("Find similar sounds", Act::Similar), ("Star / unstar", Act::Star), ("Show in Explorer", Act::Reveal)] {
                                if ui.button(t).clicked() {
                                    menu = Some((i, a));
                                    ui.close_menu();
                                }
                            }
                        });
                        if r.drag_started_by(egui::PointerButton::Primary) {
                            drag_from = Some(i);
                        }
                    });
                });
            if let Some(i) = clicked {
                self.select(i, self.set.autoplay);
            }
            if let Some((i, a)) = menu {
                if self.sel != Some(i) {
                    self.select(i, false);
                }
                self.act(ctx, a);
            }
            if let Some(i) = drag_from {
                if self.sel != Some(i) {
                    self.select(i, false);
                }
                self.pending_drag = Some(PathBuf::from(&self.data.rows[i].path));
            }
        });

        // ---- native drag-out (after layout; blocks until drop) ----------------------------------
        self.settings_window(ctx);
        self.after_frame(ctx);
        if let Some(path) = self.pending_drag.take() {
            if self.set.stop_on_drag {
                self.player.stop();
            }
            let peaks = self.wave.as_ref().map(|w| w.peaks.clone()).unwrap_or_default();
            let img = drag::Image::Raw(dragimg::chip(&peaks));
            let _ = drag::start_drag(frame, drag::DragItem::Files(vec![path]), img, |_r, _p| {}, drag::Options { skip_animatation_on_cancel_or_failure: true, ..Default::default() });
            // The OS drag loop swallowed the button release; reset pointer state.
            ctx.input_mut(|i| i.pointer = Default::default());
        }

        self.request(false);
    }
}
