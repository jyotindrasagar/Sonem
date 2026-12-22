//! "Find similar": what is compared, and the way back.

use super::*;
use sonem_core::similar::Aspects;

/// Name, and the word `Aspects::parse` knows.
pub const PARTS: [(&str, &str); 5] = [("Tone", "tone"), ("Tune", "tune"), ("Tempo", "tempo"), ("Length", "length"), ("Loudness", "loudness")];

/// One "Find similar" step. Several can follow each other; Back undoes one.
pub struct Sim {
    pub sound: Sound,
    /// Which of `PARTS` count; none means all of them.
    pub on: [bool; 5],
    /// What was selected before, to return to.
    back_to: Option<i64>,
}

impl Sim {
    pub fn aspects(&self) -> Aspects {
        Aspects::parse(&self.words().join(","))
    }
    fn words(&self) -> Vec<&'static str> {
        (0..5).filter(|i| self.on[*i]).map(|i| PARTS[i].1).collect()
    }
    /// The sound's own value for each part; None when it has none to compare.
    pub fn values(&self) -> [Option<String>; 5] {
        let s = &self.sound;
        [
            Some("Its sound".into()),
            Some(view::short_key(s)).filter(|k| !k.is_empty()).or(Some("Its notes".into())),
            s.bpm.map(|b| format!("{b:.0} BPM")),
            s.duration.map(|_| view::dur(s.duration)),
            s.loudness.map(|l| format!("{l:.0} dB")),
        ]
    }
    pub fn describe(&self) -> String {
        let w = self.words();
        if w.is_empty() { "everything".into() } else { w.join(" + ") }
    }
}

impl App {
    pub fn similar(&mut self, id: i64) {
        let Some(sound) = self.data.rows.iter().find(|s| s.id == id).cloned().or_else(|| self.db.as_ref().and_then(|d| d.sound(id).ok().flatten())) else {
            self.log.lock().unwrap().push(format!("no sound {id}"));
            return;
        };
        if self.sims.last().is_some_and(|s| s.sound.id == id) {
            return;
        }
        // Finding similar again keeps what the user chose to compare, where the new sound has it.
        let mut on = self.sims.last().map_or([false; 5], |s| s.on);
        let sim = Sim { sound, on, back_to: self.selected().map(|s| s.id) };
        let has = sim.values();
        for i in 0..5 {
            on[i] &= has[i].is_some();
        }
        self.sims.push(Sim { on, ..sim });
        self.send_similar();
    }

    pub fn send_similar(&mut self) {
        let Some(s) = self.sims.last() else { return };
        self.gen += 1;
        self.view.to_top = true;
        let _ = self.tx.send(Req::Similar { gen: self.gen, id: s.sound.id, aspects: s.aspects() });
        // Keep the similar list until the search or filters change.
        self.sent = Some((self.text.clone(), self.facets.clone(), sort_key(self.sort)));
    }

    /// `None` = everything, otherwise switch one part on or off.
    pub fn toggle_part(&mut self, part: Option<usize>) {
        let Some(s) = self.sims.last_mut() else { return };
        match part {
            None => s.on = [false; 5],
            Some(i) => s.on[i] = !s.on[i],
        }
        if s.on == [true; 5] {
            s.on = [false; 5];
        }
        self.send_similar();
    }

    /// Back to the list before the last "Find similar", with the same sound selected.
    pub fn back(&mut self) {
        let Some(s) = self.sims.pop() else { return };
        if self.sims.is_empty() { self.request(true) } else { self.send_similar() }
        self.pending_select = s.back_to.map(|id| (id, false));
    }
}
