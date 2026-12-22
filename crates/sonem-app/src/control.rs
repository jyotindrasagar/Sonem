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
        // After an update the closing window may still hold the port for a moment.
        let mut tries = 0;
        let listener = loop {
            match TcpListener::bind(("127.0.0.1", port())) {
                Ok(l) => break l,
                Err(_) if tries < 40 => {
                    tries += 1;
                    std::thread::sleep(Duration::from_millis(250));
                }
                Err(_) => return,
            }
        };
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
                // Child processes started meanwhile (workers, the restarted app)
                // can hold a copy of this socket; dropping ours would then not
                // end the connection and the caller would wait forever.
                let _ = s.shutdown(std::net::Shutdown::Both);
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
  random                     play a random sound from the results
  loop on|off
  key [A C# minor]           set the piano keys (no argument: any key)
  knob <tempo|length|tone|loudness> <-1..1>   0 = any
  browse folders|categories|off
  theme light|dark|windows
  window <1400x880>
  similar [id] [parts]       sounds similar to the selection; parts: tone,tune,tempo,length,loudness (default all)
  back                       leave the similar list, back to the search before it
  ai [look|launch <app>|use <app>|url <address>|model <name>|gentle on|off|start [count]]
                             local AI apps and describing sounds
  fav [off]                  star the selection
  clip <from> <to> | off     cut a part of the selection (seconds) into a WAV and select it
  keys [set <action> <keys...> | reset [action] | export <file> | import <file>]
                             keyboard shortcuts; without anything it lists them as JSON
  press <keys>               a pretend key press inside the window, e.g. press Ctrl+L
  mouse move|click <x> <y> | drag <x> <y> <x2> <y2>   a pretend mouse inside the window
  copy                       put the selected file on the clipboard
  settings [page|close]      open the settings window
  screenshot [file.png]      save a picture of the window
  reveal                     show the selection in Explorer
  index [retry]              scan and analyse libraries now (retry: also unreadable files)
  pause-index                pause; index continues where it stopped
  add <folder>               add a library folder and index it";
