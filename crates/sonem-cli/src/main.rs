//! `sonem` — command-line access to the catalog, designed for AI agents:
//! compact one-line-per-sound output, a top-level map, and graph-style
//! nodes to walk from a category/tag/key to sounds and to similar sounds.

use anyhow::{bail, Result};
use sonem_core::{
    db::Db,
    ai, enrich, graph, index,
    query::{self, Filter, Sort},
    similar::{Aspects, Index},
};
use std::sync::{atomic::Ordering::Relaxed, Arc};

const GUIDE: &str = include_str!("../../../AI_GUIDE.md");

fn usage() -> &'static str {
    "sonem — Sonem sound library (AI-first CLI)

LIBRARIES
  sonem add <folder>...            add libraries (any number of folders)
  sonem remove <id|name>           remove a library from the catalog (files untouched)
  sonem libs                       list libraries
  sonem index [--threads N] [--scan-only] [--retry]
                                  scan + analyse audio (resumable; Ctrl+C safe)
                                  --retry also tries unreadable files again
  sonem unreadable                list files that could not be analysed, with the reason
  sonem doctor [--repair]         check the catalog, libraries and unfinished work
  sonem ai                        list local AI apps (Ollama, LM Studio, Jan...) and their models
  sonem ai launch <app>           start an installed AI app
  sonem enrich [--app A | --url U [--key K]] [--model M] [--max N] [--gentle]
                                  one-time descriptions/tags by a local AI; default: the first app running;
                                  --gentle takes breaks to keep the PC cool
  sonem export [dir]               write plain index files (MAP.md, sounds.tsv, hubs/*.md)
  sonem status                     progress of every stage
  sonem update [--check]           update Sonem from GitHub releases
  sonem version

CONTROL THE OPEN APP (no mouse needed)
  sonem app state | search <q> | filter <q> | clear | select <id> | next | prev
  sonem app play [id] | stop | pause | loop on|off | similar [id] | fav | reveal | index | add <folder>

LOOKUP (what an AI should use)
  sonem guide                      how to use this tool, for agents
  sonem map                        everything in the catalog with counts
  sonem find <query> [--limit N] [--offset N] [--sort name|dur|bpm|key] [--json] [--paths]
  sonem node <id | tag:x | cat:X | inst:x | key:F# | note:F# | type:x | lib:x | folder:x>
  sonem clip <id> <from> <to> [folder]   cut a part (seconds) into a WAV without loss
  sonem similar <id> [--k N] [--aspect tone,tune,tempo,length,loudness] [--same-type]
  sonem facets <query>             counts per type/category/instrument/key/kind/tag for a query
  sonem tree [lib] [folder]        browse the folder tree one level at a time
  sonem path <id>...               absolute file paths (to hand to other tools)
  sonem tag <id> +tag -tag ...     add/remove user tags
  sonem fav <id> [off]

Query: words + filters, e.g.  rustle cloth type:sfx dur:<3
       type:tonal_sfx note:F#    is:loop inst:hi-hat bpm:120..130    key:Am type:music
Data: $SONEM_DATA or ./Data beside the executable."
}

struct Args {
    pos: Vec<String>,
    flags: Vec<(String, Option<String>)>,
}

impl Args {
    fn parse(v: Vec<String>) -> Self {
        let mut pos = vec![];
        let mut flags = vec![];
        let mut i = 0;
        let valued = ["--limit", "--offset", "--sort", "--k", "--aspect", "--threads", "--model", "--max", "--url"];
        while i < v.len() {
            let a = &v[i];
            if valued.contains(&a.as_str()) {
                flags.push((a.clone(), v.get(i + 1).cloned()));
                i += 2;
                continue;
            }
            if a.starts_with("--") {
                flags.push((a.clone(), None));
            } else {
                pos.push(a.clone());
            }
            i += 1;
        }
        Self { pos, flags }
    }
    fn has(&self, f: &str) -> bool {
        self.flags.iter().any(|(k, _)| k == f)
    }
    fn get(&self, f: &str) -> Option<&str> {
        self.flags.iter().find(|(k, _)| k == f).and_then(|(_, v)| v.as_deref())
    }
    fn num(&self, f: &str, d: usize) -> usize {
        self.get(f).and_then(|v| v.parse().ok()).unwrap_or(d)
    }
}

fn main() {
    if index::pool::worker_main() {
        return;
    }
    sonem_core::log_panics();
    if let Err(e) = run() {
        eprintln!("error: {e:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let mut argv: Vec<String> = std::env::args().skip(1).collect();
    if argv.is_empty() {
        println!("{}", usage());
        return Ok(());
    }
    let cmd = argv.remove(0);
    let a = Args::parse(argv);
    let db_path = sonem_core::default_db_path();
    match cmd.as_str() {
        "help" | "-h" | "--help" => println!("{}", usage()),
        "version" | "--version" | "-V" => println!("sonem {}", sonem_core::update::CURRENT),
        "update" => {
            use sonem_core::update;
            update::cleanup();
            match update::check()? {
                None => println!("Sonem {} is the latest version", update::CURRENT),
                Some(rel) if a.has("--check") => println!("update available: {} -> {}\n{}", update::CURRENT, rel.version, rel.notes),
                Some(rel) => {
                    update::stage(&rel, |m| eprintln!("{m}"))?;
                    update::apply()?;
                    println!("updated {} -> {} (restart Sonem if it is open)", update::CURRENT, rel.version);
                }
            }
        }
        "app" => {
            // Drive the open Sonem window over its local control port.
            use std::io::{Read, Write};
            let port = std::env::var("SONEM_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(47820u16);
            let mut s = std::net::TcpStream::connect(("127.0.0.1", port))
                .map_err(|_| anyhow::anyhow!("Sonem is not running (no app on 127.0.0.1:{port}). Start SonemApp.exe first."))?;
            let line = if a.pos.is_empty() { "state".to_string() } else { a.pos.join(" ") };
            s.write_all(format!("{line}\n").as_bytes())?;
            let mut out = String::new();
            s.read_to_string(&mut out)?;
            print!("{out}");
        }
        "guide" => println!("{GUIDE}"),
        "add" => {
            let db = Db::open(&db_path)?;
            if a.pos.is_empty() {
                bail!("give one or more folders");
            }
            for p in &a.pos {
                let id = db.add_library(std::path::Path::new(p))?;
                println!("library {id}: {p}");
            }
            println!("run `sonem index` to scan and analyse");
        }
        "remove" => {
            let db = Db::open(&db_path)?;
            let n = db.remove_library(a.pos.first().map(String::as_str).unwrap_or(""))?;
            println!("removed {n} library");
        }
        "libs" => {
            let db = Db::open(&db_path)?;
            for l in db.libraries()? {
                println!("{}\t{}\tsounds={}\tanalysed={}\tdescribed={}\t{}", l.id, l.name, l.sounds, l.analyzed, l.enriched, l.path);
            }
        }
        "index" => {
            let prog = Arc::new(index::Progress::default());
            let p2 = prog.clone();
            std::thread::spawn(move || {
                let mut last = String::new();
                while !p2.stop.load(Relaxed) {
                    std::thread::sleep(std::time::Duration::from_millis(1500));
                    let st = p2.stage();
                    let line = format!("{st}: {}/{}", p2.done.load(Relaxed), p2.total.load(Relaxed));
                    if line != last && p2.running.load(Relaxed) {
                        eprintln!("{line}");
                        last = line;
                    }
                }
            });
            if a.has("--retry") {
                println!("{} unreadable files queued again", index::retry_failed(&Db::open(&db_path)?)?);
            }
            index::run(&db_path, a.num("--threads", 0), !a.has("--scan-only"), prog.clone(), |m| println!("{m}"))?;
            prog.stop.store(true, Relaxed);
        }
        "ai" => {
            if a.pos.first().is_some_and(|p| p == "launch") {
                ai::launch(a.pos.get(1).map_or("ollama", |s| s.as_str()))?;
                println!("starting; run `sonem ai` in a few seconds");
                return Ok(());
            }
            for (id, s) in ai::look(|_| String::new()) {
                let what = match s {
                    ai::State::Missing => "not on this PC".into(),
                    ai::State::Stopped => "installed, not running".into(),
                    ai::State::NeedsKey => "running, wants a key".into(),
                    ai::State::Running(m) => format!("running: {}", if m.is_empty() { "no models".into() } else { m.join(", ") }),
                };
                println!("{id}\t{what}");
            }
        }
        "enrich" => {
            let db = Db::open(&db_path)?;
            let key = a.get("--key").unwrap_or("");
            let link = match (a.get("--url"), a.get("--app")) {
                (Some(u), _) => ai::Link::detect(u, key),
                (_, Some(id)) => ai::link(id, key).ok_or_else(|| anyhow::anyhow!("unknown app '{id}'; see `sonem ai`"))?,
                _ => {
                    let up = ai::look(|_| String::new()).into_iter().find(|(_, s)| matches!(s, ai::State::Running(m) if !m.is_empty()));
                    ai::link(up.ok_or_else(|| anyhow::anyhow!("no AI app with a model is running; see `sonem ai`"))?.0, key).unwrap()
                }
            };
            let model = match a.get("--model") {
                Some(m) => m.to_string(),
                None => link.models()?.into_iter().next().ok_or_else(|| anyhow::anyhow!("that app has no models"))?,
            };
            let prog = index::Progress::default();
            let n = enrich::run(&db, &link, &model, a.num("--max", usize::MAX), a.has("--gentle"), &prog, |m| eprintln!("{m}"))?;
            println!("described {n} sounds with {model}");
        }
        "export" => {
            let db = Db::open(&db_path)?;
            let dir = a.pos.first().map(std::path::PathBuf::from).unwrap_or_else(|| sonem_core::data_dir().join("ai-index"));
            let n = graph::export(&db, &dir, a.num("--limit", 60))?;
            println!("exported {n} sounds to {}", dir.display());
        }
        "status" => {
            let db = Db::open(&db_path)?;
            let (n, an, en) = db.counts()?;
            let failed: i64 = db.conn.query_row("SELECT COUNT(*) FROM sounds WHERE failed<>''", [], |r| r.get(0))?;
            println!("sounds {n}\nanalysed {an} ({failed} unreadable)\nai-described {en}\ndb {}", db_path.display());
        }
        "unreadable" | "failed" => {
            let v = Db::open(&db_path)?.unreadable()?;
            println!("{} unreadable", v.len());
            for (id, why, path) in v {
                println!("#{id} | {why} | {path}");
            }
        }
        "doctor" => {
            let db = Db::open(&db_path)?;
            if a.has("--repair") {
                db.repair()?;
                println!("search index rebuilt");
            }
            print!("{}", db.doctor()?);
        }
        "map" => print!("{}", graph::map(&Db::open(&db_path)?)?),
        "find" | "search" | "q" => {
            let db = Db::open(&db_path)?;
            let f = Filter::parse(&a.pos.join(" "));
            let sort = match a.get("--sort") {
                Some("name") => Sort::Name,
                Some("dur") | Some("duration") => Sort::Duration,
                Some("bpm") => Sort::Bpm,
                Some("key") => Sort::Key,
                _ => Sort::Relevance,
            };
            let limit = a.num("--limit", 40);
            let res = query::search(&db, &f, sort, limit, a.num("--offset", 0))?;
            let total = query::count(&db, &f)?;
            if a.has("--json") {
                println!("{}", serde_json::to_string(&serde_json::json!({"total": total, "results": res}))?);
            } else if a.has("--paths") {
                for s in &res {
                    println!("{}", s.path);
                }
            } else {
                println!("{} of {total}", res.len());
                println!("{}", graph::rows(&res));
            }
        }
        "node" | "n" => {
            let db = Db::open(&db_path)?;
            let spec = a.pos.join(" ");
            print!("{}", graph::node(&db, &spec, a.num("--k", 6))?);
        }
        "similar" | "sim" => {
            let db = Db::open(&db_path)?;
            let id: i64 = a.pos.first().and_then(|s| s.trim_start_matches('#').parse().ok()).ok_or_else(|| anyhow::anyhow!("give a sound id"))?;
            let idx = Index::load(&db)?;
            let aspects = a.get("--aspect").map(Aspects::parse).unwrap_or_default();
            for (sid, score) in idx.similar(id, a.num("--k", 15), aspects, a.has("--same-type"))? {
                if let Some(s) = db.sound(sid)? {
                    println!("{score:.2} {}", graph::row(&s));
                }
            }
        }
        "clip" => {
            let db = Db::open(&db_path)?;
            let num = |i: usize| a.pos.get(i).and_then(|s| s.trim_start_matches('#').parse::<f64>().ok()).ok_or_else(|| anyhow::anyhow!("clip <id> <from> <to> [folder], in seconds"));
            let s = db.sound(num(0)? as i64)?.ok_or_else(|| anyhow::anyhow!("no such sound"))?;
            let dir = a.pos.get(3).map(std::path::PathBuf::from).unwrap_or_else(sonem_core::clip::default_dir);
            println!("{}", sonem_core::clip::cut(std::path::Path::new(&s.path), num(1)?, num(2)?, &dir)?.0.display());
        }
        "facets" => {
            let db = Db::open(&db_path)?;
            let f = Filter::parse(&a.pos.join(" "));
            println!("total {}", query::count(&db, &f)?);
            for facet in ["domain", "category", "instrument", "kind", "key", "lib", "tag"] {
                let v = query::facet(&db, &f, facet, 25)?;
                println!("{facet}: {}", v.iter().map(|(k, c)| format!("{k}({c})")).collect::<Vec<_>>().join(" "));
            }
        }
        "tree" => {
            // Folder tree, one level at a time: `sonem tree` (libraries),
            // `sonem tree <lib>` (its top folders), `sonem tree <lib> <folder/path>`.
            let db = Db::open(&db_path)?;
            let tree = query::folder_tree(&db, &Filter::default())?;
            let lib = a.pos.first().map(String::as_str);
            let folder = a.pos.get(1).map(|s| s.replace('\\', "/"));
            match lib {
                None => {
                    for l in &tree {
                        println!("{}  sounds={}  folders={}", l.name, l.sounds, l.children.len());
                    }
                }
                Some(name) => {
                    let l = tree.iter().find(|l| l.name.eq_ignore_ascii_case(name)).ok_or_else(|| anyhow::anyhow!("no library {name}"))?;
                    let node = match &folder {
                        Some(f) => l.find(f.trim_matches('/')).ok_or_else(|| anyhow::anyhow!("no folder {f}"))?,
                        None => l,
                    };
                    println!("{} / {}  sounds={} (here {})", l.name, node.path, node.sounds, node.files);
                    for c in &node.children {
                        println!("  {}/  sounds={}  subfolders={}  files_here={}", c.name, c.sounds, c.children.len(), c.files);
                    }
                    println!("list sounds: sonem find lib:\"{}\" folder:\"{}\"", l.name, node.path);
                }
            }
        }
        "path" => {
            let db = Db::open(&db_path)?;
            for p in &a.pos {
                if let Some(s) = db.sound(p.trim_start_matches('#').parse()?)? {
                    println!("{}", s.path);
                }
            }
        }
        "tag" => {
            let db = Db::open(&db_path)?;
            let id: i64 = a.pos.first().ok_or_else(|| anyhow::anyhow!("give an id"))?.trim_start_matches('#').parse()?;
            let (mut add, mut rm) = (vec![], vec![]);
            for t in &a.pos[1..] {
                if let Some(x) = t.strip_prefix('-') {
                    rm.push(x.to_string());
                } else {
                    add.push(t.trim_start_matches('+').to_string());
                }
            }
            db.edit_tags(id, &add, &rm)?;
            println!("{}", db.tags_of(id)?.iter().map(|t| t.0.clone()).collect::<Vec<_>>().join(" "));
        }
        "fav" => {
            let db = Db::open(&db_path)?;
            let id: i64 = a.pos.first().ok_or_else(|| anyhow::anyhow!("give an id"))?.trim_start_matches('#').parse()?;
            db.set_favorite(id, a.pos.get(1).map(String::as_str) != Some("off"))?;
        }
        other => bail!("unknown command {other}\n\n{}", usage()),
    }
    Ok(())
}
