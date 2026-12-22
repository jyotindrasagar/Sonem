//! Background query thread: the UI never waits on SQLite.

use sonem_core::{
    db::{Db, Library, Sound},
    query::{self, Filter, Sort},
    similar::{Aspects, Index},
};
use std::sync::{
    mpsc::{channel, Receiver, Sender},
    Arc, Mutex,
};

pub enum Req {
    Search { gen: u64, filter: Filter, sort: Sort, limit: usize },
    Similar { gen: u64, id: i64, aspects: Aspects },
    Fav(i64, bool),
    Tags(i64, Vec<String>, Vec<String>),
    RemoveLibrary(i64),
    ReloadIndex,
}

#[derive(Default)]
pub struct Resp {
    pub gen: u64,
    pub rows: Vec<Sound>,
    pub total: i64,
    pub facets: Vec<(&'static str, Vec<(String, i64)>)>,
    pub libs: Vec<Library>,
    /// Set for a list of similar sounds, with how alike each row is (0..1).
    pub similar: Option<Vec<f32>>,
    pub tree: Vec<query::FolderNode>,
    /// Sounds per root note, C first.
    pub roots: [i64; 12],
}

pub const FACETS: &[&str] = &["category", "instrument", "kind"];

pub type Log = Arc<Mutex<Vec<String>>>;

pub fn spawn(ctx: eframe::egui::Context, log: Log) -> (Sender<Req>, Receiver<Resp>) {
    let (tx, rx) = channel::<Req>();
    let (otx, orx) = channel::<Resp>();
    std::thread::spawn(move || {
        let db = match Db::open_default() {
            Ok(d) => d,
            Err(e) => {
                log.lock().unwrap().push(format!("{e:#}"));
                ctx.request_repaint();
                return;
            }
        };
        let mut index: Option<Index> = None;
        while let Ok(mut req) = rx.recv() {
            // Only the newest search matters.
            while let Ok(next) = rx.try_recv() {
                match (&req, &next) {
                    (Req::Search { .. }, Req::Search { .. }) | (Req::Similar { .. }, Req::Search { .. }) | (Req::Similar { .. }, Req::Similar { .. }) => req = next,
                    _ => {
                        safe(&db, &mut index, req, &otx, &log);
                        req = next;
                    }
                }
            }
            safe(&db, &mut index, req, &otx, &log);
            ctx.request_repaint();
        }
    });
    (tx, orx)
}

/// A failing query is reported and answered with an empty list; it must not
/// take the query thread (and with it the whole search) down.
fn safe(db: &Db, index: &mut Option<Index>, req: Req, out: &Sender<Resp>, log: &Log) {
    let gen = match &req {
        Req::Search { gen, .. } | Req::Similar { gen, .. } => Some(*gen),
        _ => None,
    };
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| handle(db, index, req, out)));
    let msg = match r {
        Ok(Ok(())) => return,
        Ok(Err(e)) => format!("{e:#}"),
        Err(_) => "internal error in search (see crash.log)".to_string(),
    };
    log.lock().unwrap_or_else(|e| e.into_inner()).push(msg);
    if let Some(gen) = gen {
        let libs = db.libraries().unwrap_or_default();
        let _ = out.send(Resp { gen, libs, ..Default::default() });
    }
}

fn handle(db: &Db, index: &mut Option<Index>, req: Req, out: &Sender<Resp>) -> anyhow::Result<()> {
    match req {
        Req::Search { gen, filter, sort, limit } => {
            let rows = query::search(db, &filter, sort, limit, 0)?;
            let total = query::count(db, &filter)?;
            let facets = FACETS
                .iter()
                .map(|f| (*f, query::facet(db, &filter, f, 80).unwrap_or_default()))
                .collect();
            let libs = db.libraries().unwrap_or_default();
            let minor = filter.key.as_deref().and_then(|k| if k.contains("minor") { Some(true) } else if k.contains("major") { Some(false) } else { None });
            let roots = query::roots(db, &filter, minor).unwrap_or_default();
            let tree = query::folder_tree(db, &filter).unwrap_or_default();
            let _ = out.send(Resp { gen, rows, total, facets, libs, similar: None, tree, roots });
        }
        Req::Similar { gen, id, aspects } => {
            if index.is_none() {
                *index = Index::load(db).ok();
            }
            let (mut rows, mut like) = (vec![], vec![]);
            if let Some(ix) = index {
                if let Ok(sims) = ix.similar(id, 200, aspects, false) {
                    if let Ok(Some(s)) = db.sound(id) {
                        rows.push(s);
                        like.push(1.0);
                    }
                    for (sid, l) in sims {
                        if let Ok(Some(s)) = db.sound(sid) {
                            rows.push(s);
                            like.push(l);
                        }
                    }
                }
            }
            let total = rows.len().saturating_sub(1) as i64;
            let _ = out.send(Resp { gen, rows, total, libs: db.libraries().unwrap_or_default(), similar: Some(like), ..Default::default() });
        }
        Req::Fav(id, on) => {
            db.set_favorite(id, on)?;
        }
        Req::Tags(id, add, rm) => {
            db.edit_tags(id, &add, &rm)?;
        }
        Req::RemoveLibrary(id) => {
            db.remove_library(&id.to_string())?;
            *index = None;
        }
        Req::ReloadIndex => *index = None,
    }
    Ok(())
}
