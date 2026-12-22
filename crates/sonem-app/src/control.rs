//! Local control channel: any AI or script can drive the open window.
//! Plain text over TCP on 127.0.0.1 (never exposed to the network):
//! send one command line, read the reply until the connection closes.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Duration;

pub const DEFAULT_PORT: u16 = 47820;

pub struct Cmd {
    pub line: String,
    pub reply: Sender<String>,
}

pub fn port() -> u16 {
    std::env::var("SONEM_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(DEFAULT_PORT)
}

pub fn spawn(ctx: eframe::egui::Context) -> Receiver<Cmd> {
    let (tx, rx) = channel::<Cmd>();
    std::thread::spawn(move || {
        let Ok(listener) = TcpListener::bind(("127.0.0.1", port())) else { return };
        for stream in listener.incoming().flatten() {
            let tx = tx.clone();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let mut line = String::new();
                let mut reader = BufReader::new(match stream.try_clone() {
                    Ok(s) => s,
                    Err(_) => return,
                });
                if reader.read_line(&mut line).is_err() {
                    return;
                }
                let (rtx, rrx) = channel();
                if tx.send(Cmd { line: line.trim().to_string(), reply: rtx }).is_err() {
                    return;
                }
                ctx.request_repaint();
                let answer = rrx.recv_timeout(Duration::from_secs(20)).unwrap_or_else(|_| "error: app did not answer".into());
                let mut s = stream;
                let _ = s.write_all(answer.as_bytes());
                let _ = s.write_all(b"\n");
            });
        }
    });
    rx
}

pub const HELP: &str = "app commands:
  state                      what the window shows (query, filters, results, selection, playback)
  search <query>             replace the search (same syntax as `sonem find`)
  filter <query>             add filters/words to the current search
  clear                      clear search and all filters
  select <id> | next | prev  select a sound (searches for it if not listed)
  play [id] | stop | pause   audition
  loop on|off
  similar [id]               list sounds similar to the selection
  fav [off]                  star the selection
  reveal                     show the selection in Explorer
  index [retry]              scan and analyse libraries now (retry: also unreadable files)
  pause-index                pause; index continues where it stopped
  add <folder>               add a library folder and index it";
