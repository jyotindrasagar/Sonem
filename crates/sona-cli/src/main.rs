//! `sona` — command-line access to the catalog, designed for AI agents:
//! compact one-line-per-sound output, a top-level map, and graph-style
//! nodes to walk from a category/tag/key to sounds and to similar sounds.

use anyhow::{bail, Result};
use sona_core::{
    db::Db,
    enrich, graph, index,
    query::{self, Filter, Sort},
    similar::{Aspects, Index},
};
use std::sync::{atomic::Ordering::Relaxed, Arc};

const GUIDE: &str = include_str!("../../../AI_GUIDE.md");

fn usage() -> &'static str {
    "sona — Sona 2.0 sound library (AI-first CLI)

LIBRARIES
  sona add <folder>...            add libraries (any number of folders)
  sona remove <id|name>           remove a library from the catalog (files untouched)
  sona libs                       list libraries
  sona index [--threads N] [--scan-only]
                                  scan + analyse audio (resumable; Ctrl+C safe)
  sona enrich [--model M] [--max N] [--url U]
                                  one-time local-LLM descriptions/tags (Ollama)
  sona export [dir]               write plain index files (MAP.md, sounds.tsv, hubs/*.md)
  sona status                     progress of every stage
  sona update [--check]           update Sona from GitHub releases
  sona version

CONTROL THE OPEN APP (no mouse needed)
  sona app state | search <q> | filter <q> | clear | select <id> | next | prev
  sona app play [id] | stop | pause | loop on|off | similar [id] | fav | reveal | index | add <folder>

LOOKUP (what an AI should use)
  sona guide                      how to use this tool, for agents
  sona map                        everything in the catalog with counts
  sona find <query> [--limit N] [--offset N] [--sort name|dur|bpm|key] [--json] [--paths]
  sona node <id | tag:x | cat:X | inst:x | key:F# | note:F# | type:x | lib:x | folder:x>
  sona similar <id> [--k N] [--aspect spectrum,timbre,pitch,amplitude] [--same-type]
  sona facets <query>             counts per type/category/instrument/key/kind/tag for a query
  sona tree [lib] [folder]        browse the folder tree one level at a time
  sona path <id>...               absolute file paths (to hand to other tools)
  sona tag <id> +tag -tag ...     add/remove user tags
  sona fav <id> [off]

Query: words + filters, e.g.  rustle cloth type:sfx dur:<3
       type:tonal_sfx note:F#    is:loop inst:hi-hat bpm:120..130    key:Am type:music
Data: $SONA_DATA or ./Data beside the executable."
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
    let db_path = sona_core::default_db_path();
    match cmd.as_str() {
        "help" | "-h" | "--help" => println!("{}", usage()),
        "version" | "--version" | "-V" => println!("sona {}", sona_core::update::CURRENT),
        "update" => {
            use sona_core::update;
            update::cleanup();
            match update::check()? {
                None => println!("Sona {} is the latest version", update::CURRENT),
                Some(rel) if a.has("--check") => println!("update available: {} -> {}\n{}", update::CURRENT, rel.version, rel.notes),
                Some(rel) => {
                    update::stage(&rel, |m| eprintln!("{m}"))?;
                    update::apply()?;
                    println!("updated {} -> {} (restart Sona2 if it is open)", update::CURRENT, rel.version);
                }
            }
        }
        "app" => {
            // Drive the open Sona2 window over its local control port.
            use std::io::{Read, Write};
            let port = std::env::var("SONA_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(47820u16);
            let mut s = std::net::TcpStream::connect(("127.0.0.1", port))
                .map_err(|_| anyhow::anyhow!("Sona2 is not running (no app on 127.0.0.1:{port}). Start Sona2.exe first."))?;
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
            println!("run `sona index` to scan and analyse");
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
                    let st = p2.stage.lock().unwrap().clone();
                    let line = format!("{st}: {}/{}", p2.done.load(Relaxed), p2.total.load(Relaxed));
                    if line != last && p2.running.load(Relaxed) {
                        eprintln!("{line}");
                        last = line;
                    }
                }
            });
            index::run(&db_path, a.num("--threads", 0), !a.has("--scan-only"), prog.clone(), |m| println!("{m}"))?;
            prog.stop.store(true, Relaxed);
        }
        "enrich" => {
            let db = Db::open(&db_path)?;
            let url = a.get("--url").unwrap_or(enrich::DEFAULT_URL).to_string();
            let model = match a.get("--model") {
                Some(m) => m.to_string(),
                None => enrich::models(&url)?.into_iter().next().ok_or_else(|| anyhow::anyhow!("no Ollama models installed"))?,
            };
            let prog = index::Progress::default();
            let n = enrich::run(&db, &url, &model, a.num("--max", usize::MAX), &prog, |m| eprintln!("{m}"))?;
            println!("described {n} sounds with {model}");
        }
        "export" => {
            let db = Db::open(&db_path)?;
            let dir = a.pos.first().map(std::path::PathBuf::from).unwrap_or_else(|| sona_core::data_dir().join("ai-index"));
            let n = graph::export(&db, &dir, a.num("--limit", 60))?;
            println!("exported {n} sounds to {}", dir.display());
        }
        "status" => {
            let db = Db::open(&db_path)?;
            let (n, an, en) = db.counts()?;
            let failed: i64 = db.conn.query_row("SELECT COUNT(*) FROM sounds WHERE failed<>''", [], |r| r.get(0))?;
            println!("sounds {n}\nanalysed {an} ({failed} unreadable)\nai-described {en}\ndb {}", db_path.display());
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
            // Folder tree, one level at a time: `sona tree` (libraries),
            // `sona tree <lib>` (its top folders), `sona tree <lib> <folder/path>`.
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
                    println!("list sounds: sona find lib:\"{}\" folder:\"{}\"", l.name, node.path);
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
