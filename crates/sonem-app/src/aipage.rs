//! The Local AI settings page: which app, which model, and starting the work.

use super::*;
use sonem_core::ai::{self, State};

/// What the background checks found. Shared with their threads.
#[derive(Default)]
pub struct AiState {
    pub apps: Vec<(String, State)>,
    pub looking: bool,
    /// App being started, until it answers.
    starting: Option<String>,
    /// Model being downloaded: name, bytes done, total.
    pull: Option<(String, u64, u64)>,
    stop_pull: bool,
    pub message: String,
}

impl AiState {
    pub fn of(&self, id: &str) -> Option<&State> {
        self.apps.iter().find(|a| a.0 == id).map(|a| &a.1)
    }
    fn models(&self, id: &str) -> &[String] {
        match self.of(id) {
            Some(State::Running(m)) => m,
            _ => &[],
        }
    }
}

/// Text fields of the page, kept until they are applied.
#[derive(Default)]
pub struct AiEdit {
    url: Option<String>,
    key: String,
}

pub fn app_name(id: &str) -> &str {
    ai::app(id).map_or("Other app", |a| a.name)
}

impl App {
    fn ai_key(&self, id: &str) -> String {
        self.set.ai_keys.get(id).and_then(|k| ai::unseal(k)).unwrap_or_default()
    }

    /// Look for AI apps and their models. Never on the UI thread: it can take seconds.
    pub fn look_for_ai(&self, ctx: &egui::Context, start: Option<String>) {
        {
            let mut st = self.ai.lock().unwrap();
            if st.looking {
                return;
            }
            st.looking = true;
            st.message.clear();
            st.starting = start.clone();
        }
        let (st, ctx) = (self.ai.clone(), ctx.clone());
        let keys: std::collections::HashMap<String, String> = self.set.ai_keys.keys().map(|k| (k.clone(), self.ai_key(k))).collect();
        let url = self.set.ai_url.clone();
        std::thread::spawn(move || {
            let key = |id: &str| keys.get(id).cloned().unwrap_or_default();
            let all = || {
                let mut v: Vec<(String, State)> = ai::look(key).into_iter().map(|(i, s)| (i.to_string(), s)).collect();
                if !url.is_empty() {
                    v.push((ai::OTHER.into(), ai::Link::detect(&url, &key(ai::OTHER)).state()));
                }
                v
            };
            let mut msg = String::new();
            if let Some(id) = &start {
                match ai::launch(id) {
                    Err(e) => msg = format!("{e:#}"),
                    Ok(()) => {
                        let link = ai::link(id, &key(id)).unwrap();
                        let until = Instant::now() + Duration::from_secs(40);
                        while Instant::now() < until && link.state() == State::Stopped {
                            std::thread::sleep(Duration::from_millis(700));
                        }
                        if link.state() == State::Stopped {
                            let hint = ai::app(id).map_or("", |a| a.hint);
                            msg = format!("{} is open but does not answer yet. {hint}", app_name(id));
                        }
                    }
                }
            }
            let apps = all();
            let mut st = st.lock().unwrap();
            (st.apps, st.looking, st.starting, st.message) = (apps, false, None, msg);
            ctx.request_repaint();
        });
    }

    fn pull_model(&self, ctx: &egui::Context, model: &str) {
        let (st, ctx, m) = (self.ai.clone(), ctx.clone(), model.to_string());
        {
            let mut s = st.lock().unwrap();
            (s.pull, s.stop_pull) = (Some((m.clone(), 0, 0)), false);
            s.message.clear();
        }
        std::thread::spawn(move || {
            let link = ai::link("ollama", "").unwrap();
            let r = link.pull(&m, |done, total| {
                let mut s = st.lock().unwrap();
                if total > 0 {
                    s.pull = Some((m.clone(), done, total));
                }
                ctx.request_repaint();
                !s.stop_pull
            });
            let state = link.state();
            let mut s = st.lock().unwrap();
            s.pull = None;
            if let Some(a) = s.apps.iter_mut().find(|a| a.0 == "ollama") {
                a.1 = state;
            }
            s.message = match r {
                Ok(()) => format!("{m} is ready."),
                Err(_) if s.stop_pull => "Download stopped. It continues where it was next time.".into(),
                Err(e) => format!("Could not download {m}: {e:#}"),
            };
            ctx.request_repaint();
        });
    }

    /// Settle on an app and model once something is running. False when there is nothing to use.
    pub fn settle_ai(&mut self) -> bool {
        let st = self.ai.lock().unwrap();
        if self.set.ai_app.is_empty() || st.of(&self.set.ai_app).is_none() && !st.apps.is_empty() {
            if let Some(a) = st.apps.iter().find(|a| matches!(&a.1, State::Running(m) if !m.is_empty())) {
                self.set.ai_app = a.0.clone();
            }
        }
        let models = st.models(&self.set.ai_app);
        if !models.is_empty() && !models.contains(&self.set.ai_model) {
            self.set.ai_model = models[0].clone();
        }
        models.contains(&self.set.ai_model)
    }

    pub fn ai_link(&self) -> Option<ai::Link> {
        let id = self.set.ai_app.as_str();
        let key = self.ai_key(id);
        if id == ai::OTHER { Some(ai::Link { url: ai::clean_url(&self.set.ai_url), key, ollama: false }) } else { ai::link(id, &key) }
    }

    /// Describe sounds that have no description yet, at most `max`.
    pub fn start_ai(&mut self, ctx: &egui::Context, max: usize) -> Result<(), String> {
        if self.prog.running.load(Relaxed) {
            return Err("Sonem is already busy; pause that first".into());
        }
        if !self.settle_ai() {
            return Err("start an AI app and choose a model first".into());
        }
        self.prog.stop.store(false, Relaxed);
        self.prog.running.store(true, Relaxed);
        self.prog.set_stage("Starting the AI", 0);
        let job = self.ai_job(max);
        let (prog, tx, ctx) = (self.prog.clone(), self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            job();
            *prog.stage.lock().unwrap() = if prog.stopped() { "Paused".into() } else { "Up to date".into() };
            prog.running.store(false, Relaxed);
            let _ = tx.send(Req::ReloadIndex);
            ctx.request_repaint();
        });
        Ok(())
    }

    /// The describing itself, to run on a worker thread.
    pub fn ai_job(&self, max: usize) -> impl FnOnce() + Send {
        let (link, model, gentle) = (self.ai_link(), self.set.ai_model.clone(), self.set.ai_gentle);
        let (prog, log) = (self.prog.clone(), self.log.clone());
        let other = self.set.ai_app == ai::OTHER;
        move || {
            let Some(mut link) = link else { return };
            if other {
                link = ai::Link::detect(&link.url, &link.key);
            }
            let l = log.clone();
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                sonem_core::Db::open_default().and_then(|db| enrich::run(&db, &link, &model, max, gentle, &prog, move |m| l.lock().unwrap().push(m)))
            }));
            log.lock().unwrap().push(match r {
                Ok(Ok(n)) => format!("AI described {n} sounds"),
                Ok(Err(e)) => format!("AI: {e:#}"),
                Err(_) => "AI: internal error (see crash.log)".into(),
            });
        }
    }

    pub fn ai_text(&self) -> String {
        let st = self.ai.lock().unwrap();
        let mut o = format!("using: {} {}\ngentle: {}\nafter indexing: {}\n", self.set.ai_app, self.set.ai_model, self.set.ai_gentle, self.set.use_ai);
        for (id, s) in &st.apps {
            o.push_str(&format!("{id}: {}\n", match s {
                State::Missing => "not on this PC".into(),
                State::Stopped => "not running".into(),
                State::NeedsKey => "wants a key".into(),
                State::Running(m) => format!("running [{}]", m.join(", ")),
            }));
        }
        if st.looking { o.push_str("looking...\n"); }
        if let Some((m, d, t)) = &st.pull { o.push_str(&format!("downloading {m} {d}/{t}\n")); }
        if !st.message.is_empty() { o.push_str(&format!("{}\n", st.message)); }
        o
    }

    /// `ai …` on the control channel.
    pub fn ai_cmd(&mut self, ctx: &egui::Context, arg: &str) -> String {
        let (verb, rest) = arg.split_once(' ').unwrap_or((arg, ""));
        let rest = rest.trim();
        self.settle_ai();
        let known = |id: &str| ai::app(id).is_some() || id == ai::OTHER;
        match verb {
            "" => self.ai_text(),
            "look" => { self.look_for_ai(ctx, None); "looking; ask `ai` in a few seconds".into() }
            "launch" if ai::app(rest).is_some() => { self.set.ai_app = rest.into(); self.look_for_ai(ctx, Some(rest.into())); format!("starting {rest}") }
            "use" if known(rest) => { self.set.ai_app = rest.into(); self.settle_ai(); self.ai_text() }
            "url" => { self.set.ai_url = ai::clean_url(rest); self.set.ai_app = ai::OTHER.into(); self.look_for_ai(ctx, None); "looking; ask `ai` in a few seconds".into() }
            "model" => {
                if self.ai.lock().unwrap().models(&self.set.ai_app).iter().any(|m| m == rest) { self.set.ai_model = rest.into(); self.ai_text() } else { format!("error: no model '{rest}'\n{}", self.ai_text()) }
            }
            "gentle" => { self.set.ai_gentle = rest != "off"; self.ai_text() }
            "start" => match self.start_ai(ctx, rest.parse().unwrap_or(usize::MAX)) {
                Ok(()) => "describing sounds; `pause-index` pauses".into(),
                Err(e) => format!("error: {e}"),
            },
            _ => "error: ai [look | launch <app> | use <app> | url <address> | model <name> | gentle on|off | start [count]]".into(),
        }
    }

    pub fn page_ai(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.label("An AI on this PC can write a short description and extra tags for each sound. It only works while it is describing, never while you browse.");
        ui.add_space(8.0);
        let ready = self.settle_ai();
        let st = self.ai.clone();
        let st = st.lock().unwrap();
        let (mut look, mut launch, mut pull, mut stop_pull) = (false, None, None, false);

        // ---- 1. the app
        ui.horizontal(|ui| {
            ui.label(RichText::new("AI app").strong());
            look = ui.add_enabled(!st.looking, egui::Button::new("Look for apps")).clicked();
            if st.looking {
                ui.spinner();
            }
        });
        // Found apps first; the rest is only an offer.
        for missing in [false, true] {
            for a in &ai::APPS {
                let s = st.of(a.id);
                // Apps without an installer can only be noticed while they run.
                if (s == Some(&State::Missing)) != missing || s.is_none() || (missing && !["ollama", "lmstudio", "jan"].contains(&a.id)) {
                    continue;
                }
                let s = s.unwrap();
                ui.horizontal(|ui| {
                    ui.set_min_height(24.0);
                    let on = self.set.ai_app == a.id;
                    if ui.add_enabled(!missing, egui::RadioButton::new(on, a.name)).clicked() {
                        self.set.ai_app = a.id.into();
                    }
                    let starting = st.starting.as_deref() == Some(a.id);
                    let (t, warn) = match s {
                        _ if starting => ("Starting…".to_string(), false),
                        State::Running(m) if m.is_empty() => ("Running, no models yet".into(), true),
                        State::Running(m) => (format!("Running, {} model{}", m.len(), if m.len() == 1 { "" } else { "s" }), false),
                        State::NeedsKey => ("Running, wants an access key".into(), true),
                        State::Stopped => ("Found, not running".into(), false),
                        State::Missing => ("Not on this PC".into(), false),
                    };
                    let t = RichText::new(t).small();
                    ui.label(if warn { t.color(WARN) } else { t.weak() });
                    if matches!(s, State::Stopped) && !starting && ui.add_enabled(!st.looking, egui::Button::new("Start")).on_hover_text(a.hint).clicked() {
                        self.set.ai_app = a.id.into();
                        launch = Some(a.id.to_string());
                    }
                    if missing && ui.button("Get it").on_hover_text(a.site).clicked() {
                        os::open(a.site);
                    }
                });
            }
        }
        let other = self.set.ai_app == ai::OTHER;
        ui.horizontal(|ui| {
            if ui.radio(other, "Another app").clicked() {
                self.set.ai_app = ai::OTHER.into();
            }
            if !other {
                ui.label(RichText::new("Anything that works like the OpenAI API").small().weak());
            }
        });
        if other {
            ui.horizontal(|ui| {
                ui.add_space(22.0);
                ui.label("Address");
                let url = self.ai_edit.url.get_or_insert_with(|| self.set.ai_url.clone());
                let r = ui.add(egui::TextEdit::singleline(url).hint_text("localhost:8000").desired_width(260.0));
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if ui.add_enabled(!st.looking, egui::Button::new("Connect")).clicked() || enter {
                    self.set.ai_url = ai::clean_url(url);
                    self.ai_edit.url = None;
                    look = true;
                }
                match st.of(ai::OTHER) {
                    Some(State::Running(_)) => { ui.label(RichText::new("Connected").small().weak()); }
                    Some(State::NeedsKey) => { ui.label(RichText::new("Wants an access key").small().color(WARN)); }
                    Some(_) => { ui.label(RichText::new("Does not answer").small().color(WARN)); }
                    None => {}
                }
            });
            if !self.set.ai_url.is_empty() && !ai::is_local(&self.set.ai_url) {
                ui.label(RichText::new("This address is on the internet. File and folder names are sent there, never the audio. It may cost money.").small().color(WARN));
            }
        }
        if other || st.of(&self.set.ai_app) == Some(&State::NeedsKey) || self.set.ai_keys.contains_key(&self.set.ai_app) {
            ui.horizontal(|ui| {
                ui.add_space(22.0);
                ui.label("Key");
                let has = self.set.ai_keys.contains_key(&self.set.ai_app);
                ui.add(egui::TextEdit::singleline(&mut self.ai_edit.key).password(true).hint_text(if has { "saved" } else { "only if the app asks for one" }).desired_width(260.0));
                if ui.add_enabled(!self.ai_edit.key.trim().is_empty(), egui::Button::new("Save")).clicked() {
                    if let Some(k) = ai::seal(self.ai_edit.key.trim()) {
                        self.set.ai_keys.insert(self.set.ai_app.clone(), k);
                    }
                    self.ai_edit.key.clear();
                    look = true;
                }
                if has && ui.button("Forget").clicked() {
                    self.set.ai_keys.remove(&self.set.ai_app);
                    look = true;
                }
            });
        }

        // ---- 2. the model
        ui.add_space(8.0);
        let models = st.models(&self.set.ai_app);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Model").strong());
            look |= ui.add_enabled(!st.looking, egui::Button::new("Look for models")).clicked();
        });
        if models.is_empty() {
            ui.label(RichText::new(format!("No models yet. {}", if matches!(st.of(&self.set.ai_app), Some(State::Running(_))) { "Get one below, or in the app." } else { "Start the app above." })).weak());
        }
        for m in models {
            ui.horizontal(|ui| {
                ui.radio_value(&mut self.set.ai_model, m.clone(), m);
                if ai::is_suggested(m) {
                    ui.label(RichText::new("Good for this").small().weak());
                }
            });
        }
        if let Some((m, d, t)) = &st.pull {
            ui.horizontal(|ui| {
                ui.add(egui::ProgressBar::new(if *t > 0 { *d as f32 / *t as f32 } else { 0.0 }).desired_width(240.0));
                ui.label(RichText::new(format!("Downloading {m}, {:.1} of {:.1} GB", *d as f64 / 1e9, *t as f64 / 1e9)).small());
                stop_pull = ui.button("Stop").clicked();
            });
        } else if self.set.ai_app == "ollama" && matches!(st.of("ollama"), Some(State::Running(_))) {
            let missing: Vec<_> = ai::SUGGESTED.iter().filter(|s| !models.iter().any(|m| m == s.0)).collect();
            if !missing.is_empty() {
                egui::CollapsingHeader::new("Suggested models").default_open(models.is_empty()).show(ui, |ui| {
                    ui.label(RichText::new("Small ones are enough here. A model that does not fit in the graphics card is much slower.").small().weak());
                    for (name, size, why) in missing {
                        ui.horizontal(|ui| {
                            if ui.button("Download").clicked() {
                                pull = Some(*name);
                            }
                            ui.label(*name);
                            ui.label(RichText::new(format!("{size}. {why}.")).small().weak());
                        });
                    }
                });
            }
        } else if models.is_empty() {
            ui.label(RichText::new("Good choices: Qwen 3.5 4B, or Gemma 3 4B. Small ones are enough.").small().weak());
        }
        if !st.message.is_empty() {
            ui.label(RichText::new(&st.message).color(WARN));
        }
        drop(st);

        // ---- 3. go
        ui.add_space(8.0);
        ui.label(RichText::new("Describe sounds").strong());
        let (done, all) = self.data.libs.iter().fold((0, 0), |a, l| (a.0 + l.enriched, a.1 + l.sounds));
        ui.horizontal(|ui| {
            if self.prog.running.load(Relaxed) {
                if ui.button("Pause").clicked() {
                    self.prog.stop.store(true, Relaxed);
                }
                let (d, t) = (self.prog.done.load(Relaxed), self.prog.total.load(Relaxed));
                ui.add(egui::ProgressBar::new(if t > 0 { d as f32 / t as f32 } else { 0.0 }).desired_width(160.0));
                ui.label(RichText::new(if self.prog.stopped() { "Pausing after this batch…".into() } else { format!("{}  {d} of {t}", self.prog.stage()) }).small().weak());
                return;
            }
            let go = ready && done < all;
            let mut max = None;
            if ui.add_enabled(go, egui::Button::new(RichText::new("Start describing").strong())).on_disabled_hover_text("Start an AI app and choose a model first").clicked() {
                max = Some(usize::MAX);
            }
            if ui.add_enabled(go, egui::Button::new("Try it on 24")).on_hover_text("See how good and how fast this model is").clicked() {
                max = Some(24);
            }
            if let Some(m) = max {
                if let Err(e) = self.start_ai(ctx, m) {
                    self.ai.lock().unwrap().message = e;
                }
            }
            ui.label(RichText::new(format!("{done} of {all} done")).weak());
        });
        ui.checkbox(&mut self.set.ai_gentle, "Go easy on my PC").on_hover_text("Takes a break after every batch: about half the heat and power, twice the time");
        ui.checkbox(&mut self.set.use_ai, "Also describe new sounds after indexing");
        if stop_pull {
            self.ai.lock().unwrap().stop_pull = true;
        }
        if let Some(m) = pull {
            self.pull_model(ctx, m);
        }
        if launch.is_some() || look {
            self.look_for_ai(ctx, launch);
        }
    }
}
