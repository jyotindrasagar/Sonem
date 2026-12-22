//! Selecting a part of the waveform and taking just that part elsewhere.

use super::*;
use egui::{pos2, vec2, Align2, Color32, Rect, Rounding, Stroke};
use soft::text;
use sonem_core::clip;
use std::sync::atomic::AtomicBool;

type Made = Result<(PathBuf, bool), String>;

/// The selected part of one sound, in seconds.
pub struct Sel {
    pub id: i64,
    pub a: f64,
    pub b: f64,
    /// The cut, made in the background as soon as the mouse is released.
    job: Option<mpsc::Receiver<Made>>,
    made: Option<Made>,
    /// It was dropped or copied somewhere, so the file has to stay.
    used: Arc<AtomicBool>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Grip {
    /// Selecting from this time on.
    New(f64),
    /// Moving one end; the other stays at this time.
    End(f64),
    /// Taking the selection out of the window.
    Out,
}

impl Drop for Sel {
    /// Cuts that were never used do not pile up in the clip folder.
    fn drop(&mut self) {
        if self.used.load(Relaxed) {
            return;
        }
        let (made, job) = (self.made.take(), self.job.take());
        let tidy = |m: Made| {
            if let Ok((p, true)) = m {
                let _ = std::fs::remove_file(p);
            }
        };
        match (made, job) {
            (Some(m), _) => tidy(m),
            (None, Some(j)) => {
                std::thread::spawn(move || {
                    if let Ok(m) = j.recv() {
                        tidy(m);
                    }
                });
            }
            _ => {}
        }
    }
}

pub fn clock(t: f64) -> String {
    if t >= 60.0 { format!("{}:{:05.2}", (t / 60.0) as u32, t % 60.0) } else { format!("{t:.2}") }
}

impl App {
    pub fn clip_dir(&self) -> PathBuf {
        if self.set.clip_dir.is_empty() { clip::default_dir() } else { PathBuf::from(&self.set.clip_dir) }
    }

    /// The selection, when it belongs to the sound in the player.
    pub fn part(&self) -> Option<(f64, f64)> {
        let id = self.selected()?.id;
        self.clip.as_ref().filter(|c| c.id == id).map(|c| (c.a, c.b))
    }

    pub fn select_part(&mut self, a: f64, b: f64) {
        let Some(s) = self.selected() else { return };
        let end = s.duration.unwrap_or(0.0);
        let (a, b) = (a.min(b).clamp(0.0, end), a.max(b).clamp(0.0, end));
        self.clip = Some(Sel { id: s.id, a, b, job: None, made: None, used: Default::default() });
    }

    /// Start cutting now, so the file is there by the time it is dragged.
    pub fn cut_part(&mut self) {
        let dir = self.clip_dir();
        let Some(path) = self.selected().map(|s| PathBuf::from(&s.path)) else { return };
        let Some(c) = self.clip.as_mut().filter(|c| c.job.is_none() && c.made.is_none()) else { return };
        let (tx, rx) = mpsc::channel();
        let (a, b) = (c.a, c.b);
        c.job = Some(rx);
        std::thread::spawn(move || {
            let r = std::panic::catch_unwind(|| clip::cut(&path, a, b, &dir).map_err(|e| format!("{e:#}")));
            let _ = tx.send(r.unwrap_or_else(|_| Err("this part cannot be cut".into())));
        });
    }

    /// The cut file. Normally ready long before this is asked.
    pub fn part_file(&mut self) -> Result<(PathBuf, Arc<AtomicBool>), String> {
        self.cut_part();
        let c = self.clip.as_mut().ok_or("nothing is selected")?;
        if c.made.is_none() {
            c.made = c.job.take().map(|j| j.recv_timeout(Duration::from_secs(20)).unwrap_or_else(|_| Err("cutting took too long".into())));
        }
        match &c.made {
            Some(Ok((p, _))) => Ok((p.clone(), c.used.clone())),
            Some(Err(e)) => Err(e.clone()),
            None => Err("nothing is selected".into()),
        }
    }

    /// Play the sound, or only its selected part, from the start.
    pub fn play_selected(&mut self) {
        if let Some(s) = self.selected().cloned() {
            let from = self.part().map_or(0.0, |p| p.0);
            self.player.play(std::path::Path::new(&s.path), from, s.duration.unwrap_or(0.0));
        }
    }

    /// Keep playback inside the selection: loop there, or stop at its end.
    pub fn hold_in_part(&mut self) {
        let (Some((a, b)), Some(t)) = (self.part(), self.player.position()) else { return };
        if self.clip_grip.is_none() && self.player.playing() && t >= b && t < b + 0.5 {
            if self.set.looping { self.player.seek(a) } else { self.player.stop() }
        }
    }

    /// The big waveform: click to jump, drag to select, drag the selection out.
    pub fn wave_strip(&mut self, ui: &mut egui::Ui, wr: Rect, s: &Sound, p: &Pal) {
        let d = s.duration.unwrap_or(0.0);
        let x_of = |t: f64| wr.left() + (t / d.max(1e-6)) as f32 * wr.width();
        let t_of = |x: f32| ((x - wr.left()) / wr.width()).clamp(0.0, 1.0) as f64 * d;
        let part = self.part();
        let hit = wr.expand2(vec2(0.0, 12.0));
        let resp = ui.interact(hit, ui.id().with("seek"), Sense::click_and_drag());
        // What the mouse would do at this place.
        let grip_at = |x: f32| match part {
            Some((_, b)) if (x - x_of(part.unwrap().0)).abs() <= 7.0 && x < x_of(b) - 3.0 => Grip::End(b),
            Some((a, b)) if (x - x_of(b)).abs() <= 7.0 => Grip::End(a),
            Some((a, b)) if x > x_of(a) && x < x_of(b) => Grip::Out,
            _ => Grip::New(t_of(x)),
        };
        if d > 0.0 {
            let origin = ui.input(|i| i.pointer.press_origin());
            if let (true, Some(o)) = (resp.drag_started_by(egui::PointerButton::Primary), origin) {
                let g = grip_at(o.x);
                if g == Grip::Out { self.clip_out = true } else { self.clip_grip = Some(g) }
            }
            if let (Some(g), Some(m)) = (self.clip_grip, resp.interact_pointer_pos()) {
                let (Grip::New(fixed) | Grip::End(fixed)) = g else { unreachable!() };
                self.select_part(fixed, t_of(m.x));
            }
            if self.clip_grip.is_some() && !ui.input(|i| i.pointer.primary_down()) {
                self.clip_grip = None;
                match self.part() {
                    // Too short to have been meant.
                    Some((a, b)) if b - a < 0.01 => self.clip = None,
                    Some(_) => {
                        self.cut_part();
                        if self.set.autoplay { self.play_selected() }
                    }
                    None => {}
                }
            }
            if let (true, Some(m)) = (resp.clicked(), resp.interact_pointer_pos()) {
                if !matches!(grip_at(m.x), Grip::Out | Grip::End(_)) {
                    self.clip = None;
                }
                let t = t_of(m.x);
                if self.player.position().is_some() { self.player.seek(t) } else { self.player.play(std::path::Path::new(&s.path), t, d) }
            }
        }

        // ---- drawing
        let part = self.part();
        let paint = ui.painter();
        let peaks = self.wave.as_ref().map(|w| w.peaks.as_slice()).unwrap_or_default();
        let played = self.player.position().filter(|_| d > 0.0).map(|t| (t / d) as f32);
        if let Some((a, b)) = part {
            let r = Rect::from_min_max(pos2(x_of(a), wr.top() - 8.0), pos2(x_of(b).max(x_of(a) + 2.0), wr.bottom() + 8.0));
            paint.rect_filled(r, Rounding::same(7.0), p.blue.gamma_multiply(if p.dark { 0.24 } else { 0.16 }));
            // The rest steps back; the part keeps its colours.
            soft::wave(paint, wr, peaks, None, p.wave.gamma_multiply(0.45), p.blue, 5.0);
            let inside = paint.with_clip_rect(r);
            soft::wave(&inside, wr, peaks, played, p.wave_sel, p.blue, 5.0);
            for x in [r.left(), r.right()] {
                paint.rect_filled(Rect::from_center_size(pos2(x, r.center().y), vec2(3.0, r.height())), Rounding::same(1.5), p.blue);
                paint.rect_filled(Rect::from_center_size(pos2(x, r.center().y), vec2(9.0, 22.0)), Rounding::same(4.5), p.blue);
            }
            // Its length, beside it when it is too narrow to hold the label.
            let g = paint.layout_no_wrap(format!("{} s", clock(b - a)), bold(11.5), Color32::WHITE);
            let tag = Rect::from_center_size(pos2(r.center().x, r.top() + 1.0), g.size() + vec2(14.0, 4.0));
            let tag = tag.translate(vec2((wr.left() - tag.left()).max(0.0) - (tag.right() - wr.right()).max(0.0), 0.0));
            paint.rect_filled(tag, Rounding::same(tag.height() / 2.0), p.blue);
            paint.galley(tag.min + vec2(7.0, 2.0), g, Color32::WHITE);
            if let Some(t) = played.filter(|t| (a..=b).contains(&(*t as f64 * d))) {
                paint.vline(wr.left() + t * wr.width(), r.y_range(), Stroke::new(1.5_f32, p.text));
            }
        } else {
            soft::wave(paint, wr, peaks, played, p.wave, p.blue, 5.0);
        }
        if peaks.is_empty() {
            text(paint, wr.center(), Align2::CENTER_CENTER, "Not indexed yet", font(12.5), p.muted);
        }
        let cursor = match (self.clip_grip, resp.hover_pos()) {
            (Some(_), _) => egui::CursorIcon::ResizeHorizontal,
            (None, Some(m)) => match grip_at(m.x) {
                Grip::Out => egui::CursorIcon::Grab,
                Grip::End(_) => egui::CursorIcon::ResizeHorizontal,
                Grip::New(_) => egui::CursorIcon::Text,
            },
            _ => egui::CursorIcon::Default,
        };
        resp.on_hover_cursor(cursor).on_hover_text(match part {
            None => "Drag across it to select a part. Click to jump there.",
            Some(_) => "Drag the selected part into Premiere, a DAW or a folder. Move its ends to adjust it. Click beside it to let it go.",
        });
    }
}
