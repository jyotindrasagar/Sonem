//! Background query thread: the UI never waits on SQLite.

use sona_core::{
    db::{Db, Library, Sound},
    query::{self, Filter, Sort},
    similar::{Aspects, Index},
};
use std::sync::mpsc::{channel, Receiver, Sender};

pub enum Req {
    Search { gen: u64, filter: Filter, sort: Sort, limit: usize },
    Similar { gen: u64, id: i64 },
    Fav(i64, bool),
    Tags(i64, Vec<String>, Vec<String>),
    ReloadIndex,
}

pub struct Resp {
    pub gen: u64,
    pub rows: Vec<Sound>,
    pub total: i64,
    pub facets: Vec<(&'static str, Vec<(String, i64)>)>,
    pub libs: Vec<Library>,
    pub title: Option<String>,
    pub tree: Vec<query::FolderNode>,
}

pub const FACETS: &[&str] = &["domain", "category", "instrument", "kind", "key", "lib", "tag"];

pub fn spawn(ctx: eframe::egui::Context) -> (Sender<Req>, Receiver<Resp>) {
    let (tx, rx) = channel::<Req>();
    let (otx, orx) = channel::<Resp>();
    std::thread::spawn(move || {
        let db = match Db::open_default() {
            Ok(d) => d,
            Err(e) => {
                eprintln!("db: {e:#}");
                return;
            }
        };
        let mut index: Option<Index> = None;
        while let Ok(mut req) = rx.recv() {
            // Only the newest search matters.
            while let Ok(next) = rx.try_recv() {
                match (&req, &next) {
                    (Req::Search { .. }, Req::Search { .. }) | (Req::Similar { .. }, Req::Search { .. }) => req = next,
                    _ => {
                        handle(&db, &mut index, req, &otx);
                        req = next;
                    }
                }
            }
            handle(&db, &mut index, req, &otx);
            ctx.request_repaint();
        }
    });
    (tx, orx)
}

fn handle(db: &Db, index: &mut Option<Index>, req: Req, out: &Sender<Resp>) {
    match req {
        Req::Search { gen, filter, sort, limit } => {
            let rows = query::search(db, &filter, sort, limit, 0).unwrap_or_default();
            let total = query::count(db, &filter).unwrap_or(0);
            let facets = FACETS
                .iter()
                .map(|f| (*f, query::facet(db, &filter, f, if *f == "tag" { 60 } else { 80 }).unwrap_or_default()))
                .collect();
            let libs = db.libraries().unwrap_or_default();
            let tree = query::folder_tree(db, &filter).unwrap_or_default();
            let _ = out.send(Resp { gen, rows, total, facets, libs, title: None, tree });
        }
        Req::Similar { gen, id } => {
            if index.is_none() {
                *index = Index::load(db).ok();
            }
            let mut rows = vec![];
            if let Some(ix) = index {
                if let Ok(sims) = ix.similar(id, 200, Aspects::default(), false) {
                    if let Ok(Some(s)) = db.sound(id) {
                        rows.push(s);
                    }
                    for (sid, _) in sims {
                        if let Ok(Some(s)) = db.sound(sid) {
                            rows.push(s);
                        }
                    }
                }
            }
            let name = rows.first().map(|s| s.name.clone()).unwrap_or_default();
            let total = rows.len() as i64;
            let _ = out.send(Resp { gen, rows, total, facets: vec![], libs: db.libraries().unwrap_or_default(), title: Some(format!("Similar to {name}")), tree: vec![] });
        }
        Req::Fav(id, on) => {
            let _ = db.set_favorite(id, on);
        }
        Req::Tags(id, add, rm) => {
            let _ = db.edit_tags(id, &add, &rm);
        }
        Req::ReloadIndex => *index = None,
    }
}
