//! Local AI apps Sonem can use: finding them, starting them, listing their
//! models and asking them something. Ollama has its own interface; every
//! other app is reached over the OpenAI-style one they all offer.

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::time::Duration;

/// Sounds per question, and the context window that holds the longest such
/// question with its answer. More context only costs memory and power.
pub const BATCH: usize = 8;
const CONTEXT: u32 = 4096;

/// Id of the app whose address the user typed in.
pub const OTHER: &str = "other";

pub struct AppInfo {
    pub id: &'static str,
    pub name: &'static str,
    pub url: &'static str,
    /// Where to get it.
    pub site: &'static str,
    /// What the user must do in the app when starting it is not enough.
    pub hint: &'static str,
}

pub const APPS: [AppInfo; 6] = [
    AppInfo { id: "ollama", name: "Ollama", url: "http://127.0.0.1:11434", site: "https://ollama.com/download", hint: "" },
    AppInfo { id: "lmstudio", name: "LM Studio", url: "http://127.0.0.1:1234", site: "https://lmstudio.ai", hint: "In LM Studio, open Developer and switch the server on." },
    AppInfo { id: "jan", name: "Jan", url: "http://127.0.0.1:1337", site: "https://jan.ai", hint: "In Jan, open Settings, Local API Server and press Start." },
    AppInfo { id: "gpt4all", name: "GPT4All", url: "http://127.0.0.1:4891", site: "https://www.nomic.ai/gpt4all", hint: "In GPT4All, open Settings and enable the local API server." },
    AppInfo { id: "koboldcpp", name: "KoboldCpp", url: "http://127.0.0.1:5001", site: "https://github.com/LostRuins/koboldcpp/releases", hint: "Start KoboldCpp and load a model." },
    AppInfo { id: "llamacpp", name: "llama.cpp", url: "http://127.0.0.1:8080", site: "https://github.com/ggml-org/llama.cpp/releases", hint: "Start llama-server with a model." },
];

/// Models that do this job well: Ollama name, download size, who it suits.
pub const SUGGESTED: [(&str, &str, &str); 3] = [
    ("qwen3.5:4b", "3.3 GB", "Fast. Good for most PCs"),
    ("qwen3.5:9b", "6.6 GB", "Better text. For 8 GB graphics cards and up"),
    ("gemma3:4b", "3.4 GB", "Another light one"),
];

pub fn app(id: &str) -> Option<&'static AppInfo> {
    APPS.iter().find(|a| a.id == id)
}

/// True for a model that belongs to one of the suggested families.
pub fn is_suggested(model: &str) -> bool {
    let m = model.to_lowercase();
    ["qwen3.5", "qwen3", "gemma3", "gemma-3", "gemma4", "gemma-4"].iter().any(|f| m.contains(f))
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Missing,
    /// On this PC, but not answering.
    Stopped,
    /// Answers, but wants an access key.
    NeedsKey,
    Running(Vec<String>),
}

/// How to reach one AI app.
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub url: String,
    pub key: String,
    pub ollama: bool,
}

/// A typed address in the form requests need: with http, without a trailing /v1.
pub fn clean_url(u: &str) -> String {
    let u = u.trim().trim_end_matches('/');
    let u = u.strip_suffix("/v1").unwrap_or(u).trim_end_matches('/');
    if u.is_empty() || u.contains("://") { u.to_string() } else { format!("http://{u}") }
}

fn host(url: &str) -> &str {
    let h = url.split("://").last().unwrap_or("").split('/').next().unwrap_or("");
    let h = h.rsplit('@').next().unwrap_or(h);
    if let Some(v6) = h.strip_prefix('[') { v6.split(']').next().unwrap_or(v6) } else { h.split(':').next().unwrap_or(h) }
}

/// This PC or the home network, as opposed to an online service.
pub fn is_local(url: &str) -> bool {
    let h = host(url);
    match h.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(a)) => a.is_loopback() || a.is_private() || a.is_link_local(),
        Ok(std::net::IpAddr::V6(a)) => a.is_loopback(),
        Err(_) => h == "localhost" || h.ends_with(".local") || !h.contains('.'),
    }
}

fn listening(url: &str) -> bool {
    let port = url.split("://").last().and_then(|r| r.split('/').next()).and_then(|h| h.rsplit(':').next()).and_then(|p| p.parse().ok());
    let port: u16 = port.unwrap_or(if url.starts_with("https") { 443 } else { 80 });
    (host(url), port).to_socket_addrs().ok().into_iter().flatten().any(|a| TcpStream::connect_timeout(&a, Duration::from_millis(if is_local(url) { 700 } else { 4000 })).is_ok())
}

impl Link {
    fn req(&self, r: ureq::Request) -> ureq::Request {
        if self.key.is_empty() { r } else { r.set("Authorization", &format!("Bearer {}", self.key)) }
    }

    /// The app at an address of unknown kind.
    pub fn detect(url: &str, key: &str) -> Link {
        let url = clean_url(url);
        let ollama = ureq::get(&format!("{url}/api/version")).timeout(Duration::from_secs(4)).call().ok().and_then(|r| r.into_json::<Value>().ok()).is_some_and(|v| v["version"].is_string());
        Link { url, key: key.trim().into(), ollama }
    }

    pub fn state(&self) -> State {
        if self.url.is_empty() || !listening(&self.url) {
            return State::Stopped;
        }
        let path = if self.ollama { "/api/tags" } else { "/v1/models" };
        match self.req(ureq::get(&format!("{}{path}", self.url))).timeout(Duration::from_secs(8)).call() {
            Err(ureq::Error::Status(401 | 403, _)) => State::NeedsKey,
            Err(_) => State::Stopped,
            Ok(r) => match r.into_json::<Value>() {
                Ok(v) => {
                    let (list, name) = if self.ollama { (&v["models"], "name") } else { (&v["data"], "id") };
                    let Some(list) = list.as_array() else { return State::Stopped };
                    // Embedding and speech models cannot write descriptions.
                    let ok = |m: &str| !["embed", "bge-", "minilm", "whisper", "rerank"].iter().any(|x| m.to_lowercase().contains(x));
                    let mut m: Vec<String> = list.iter().filter_map(|m| m[name].as_str()).filter(|m| ok(m)).map(String::from).collect();
                    m.sort_by_key(|m| !is_suggested(m));
                    State::Running(m)
                }
                Err(_) => State::Stopped, // some other program on this port
            },
        }
    }

    pub fn models(&self) -> Result<Vec<String>> {
        match self.state() {
            State::Running(m) => Ok(m),
            State::NeedsKey => bail!("{} wants an access key", self.url),
            _ => bail!("no AI app answers at {}", self.url),
        }
    }

    /// Ask for a JSON answer.
    pub fn ask(&self, model: &str, prompt: &str) -> Result<Value> {
        let post = |path: &str, body: &Value| self.req(ureq::post(&format!("{}{path}", self.url))).timeout(Duration::from_secs(600)).send_json(body);
        if self.ollama {
            let body = json!({"model": model, "prompt": prompt, "format": "json", "stream": false, "think": false, "options": {"temperature": 0.2, "num_ctx": CONTEXT}});
            let v: Value = post("/api/generate", &body).map_err(explain)?.into_json()?;
            return json_in(v["response"].as_str().unwrap_or(""));
        }
        let mut body = json!({"model": model, "messages": [{"role": "user", "content": prompt}], "temperature": 0.2, "max_tokens": 1500, "stream": false,
            "chat_template_kwargs": {"enable_thinking": false}});
        let r = match post("/v1/chat/completions", &body) {
            // Strict servers refuse the fields they do not know.
            Err(ureq::Error::Status(400 | 422, _)) => {
                body.as_object_mut().unwrap().remove("chat_template_kwargs");
                post("/v1/chat/completions", &body)
            }
            r => r,
        };
        let v: Value = r.map_err(explain)?.into_json()?;
        json_in(v["choices"][0]["message"]["content"].as_str().unwrap_or(""))
    }

    /// Free the memory the model used. Only Ollama can be told to.
    pub fn unload(&self, model: &str) {
        if self.ollama {
            let _ = ureq::post(&format!("{}/api/generate", self.url)).timeout(Duration::from_secs(10)).send_json(json!({"model": model, "keep_alive": 0}));
        }
    }

    /// Download a model through Ollama. `progress` gets bytes done and total and returns false to stop.
    pub fn pull(&self, model: &str, progress: impl Fn(u64, u64) -> bool) -> Result<()> {
        let r = ureq::post(&format!("{}/api/pull", self.url)).send_json(json!({"model": model, "stream": true})).map_err(explain)?;
        let mut ok = false;
        for line in BufReader::new(r.into_reader()).lines() {
            let v: Value = serde_json::from_str(&line?)?;
            if let Some(e) = v["error"].as_str() {
                bail!("{e}");
            }
            ok |= v["status"] == "success";
            if !progress(v["completed"].as_u64().unwrap_or(0), v["total"].as_u64().unwrap_or(0)) {
                bail!("stopped");
            }
        }
        if ok { Ok(()) } else { Err(anyhow!("the download ended early")) }
    }
}

/// The app's own words for what went wrong, not just a status number.
fn explain(e: ureq::Error) -> anyhow::Error {
    match e {
        ureq::Error::Status(code, r) => {
            let t = r.into_string().unwrap_or_default();
            let v: Value = serde_json::from_str(&t).unwrap_or(Value::Null);
            let m = v["error"]["message"].as_str().or(v["error"].as_str()).map(String::from).unwrap_or(t);
            anyhow!("the AI app answered {code}: {}", m.chars().take(200).collect::<String>())
        }
        e => anyhow!("the AI app did not answer: {e}"),
    }
}

/// The JSON in an answer that may be wrapped in thoughts, prose or ``` fences.
fn json_in(text: &str) -> Result<Value> {
    let t = text.rsplit("</think>").next().unwrap_or(text).trim();
    if let Ok(v) = serde_json::from_str(t) {
        return Ok(v);
    }
    for (open, close) in [('{', '}'), ('[', ']')] {
        if let (Some(a), Some(b)) = (t.find(open), t.rfind(close)) {
            if a < b {
                if let Ok(v) = serde_json::from_str(&t[a..=b]) {
                    return Ok(v);
                }
            }
        }
    }
    Err(anyhow!("the model did not answer in the asked form"))
}

// ---- on this PC --------------------------------------------------------------

fn env_dir(k: &str) -> PathBuf {
    std::env::var_os(k).map(PathBuf::from).unwrap_or_default()
}

fn first(c: Vec<PathBuf>) -> Option<PathBuf> {
    c.into_iter().find(|p| p.is_absolute() && p.is_file())
}

/// The program to start for an app, when it is installed.
fn program(id: &str) -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        let name = match id { "ollama" => "Ollama.app", "lmstudio" => "LM Studio.app", "jan" => "Jan.app", "gpt4all" => "gpt4all/bin/gpt4all.app", _ => return None };
        return [PathBuf::from("/Applications"), env_dir("HOME").join("Applications")].into_iter().map(|d| d.join(name)).find(|p| p.is_dir());
    }
    if cfg!(unix) {
        let home = env_dir("HOME");
        return first(match id {
            "ollama" => ["/usr/local/bin", "/usr/bin", "/opt/ollama/bin"].map(|d| PathBuf::from(d).join("ollama")).into(),
            "lmstudio" => vec![home.join(".lmstudio/bin/lms")],
            "jan" => vec!["/usr/bin/jan".into(), "/usr/bin/Jan".into()],
            "gpt4all" => vec![home.join("gpt4all/bin/chat")],
            _ => vec![],
        });
    }
    let (local, home, pf) = (env_dir("LOCALAPPDATA").join("Programs"), env_dir("USERPROFILE"), env_dir("ProgramFiles"));
    first(match id {
        "ollama" => vec![local.join("Ollama/ollama app.exe"), pf.join("Ollama/ollama app.exe")],
        "lmstudio" => vec![local.join("LM Studio/LM Studio.exe"), pf.join("LM Studio/LM Studio.exe")],
        "jan" => vec![local.join("jan/Jan.exe"), pf.join("Jan/Jan.exe"), local.join("../jan/Jan.exe")],
        "gpt4all" => vec![home.join("gpt4all/bin/chat.exe"), pf.join("gpt4all/bin/chat.exe")],
        _ => vec![],
    })
}

/// Start an installed app. Its server may need a few seconds after this.
pub fn launch(id: &str) -> Result<()> {
    let exe = program(id).ok_or_else(|| anyhow!("{} was not found on this computer", app(id).map_or(id, |a| a.name)))?;
    let lms = first(vec![env_dir("USERPROFILE").join(".lmstudio/bin/lms.exe"), env_dir("HOME").join(".lmstudio/bin/lms")]).filter(|_| id == "lmstudio");
    let mut c = if let Some(lms) = lms {
        // Its command-line helper switches the server on as well.
        let mut c = std::process::Command::new(lms);
        c.args(["server", "start"]);
        c
    } else if cfg!(target_os = "macos") {
        let mut c = std::process::Command::new("open");
        c.arg("-a").arg(&exe);
        c
    } else {
        let mut c = std::process::Command::new(&exe);
        if cfg!(unix) && id == "ollama" {
            c.arg("serve");
        }
        c
    };
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // no console window
    }
    c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    c.spawn().with_context(|| format!("could not start {}", exe.display()))?;
    Ok(())
}

pub fn link(id: &str, key: &str) -> Option<Link> {
    app(id).map(|a| Link { url: a.url.into(), key: key.trim().into(), ollama: id == "ollama" })
}

/// Look at every known app at the same time. Takes about a second.
pub fn look(key: impl Fn(&str) -> String) -> Vec<(&'static str, State)> {
    let jobs: Vec<_> = APPS.iter().map(|a| (a.id, link(a.id, &key(a.id)).unwrap())).map(|(id, l)| std::thread::spawn(move || (id, l.state()))).collect();
    jobs.into_iter()
        .filter_map(|j| j.join().ok())
        .map(|(id, s)| (id, if s == State::Stopped && program(id).is_none() { State::Missing } else { s }))
        .collect()
}

// ---- access keys ---------------------------------------------------------------

#[cfg(windows)]
mod vault {
    #[repr(C)]
    struct Blob(u32, *mut u8);
    #[link(name = "crypt32")]
    extern "system" {
        fn CryptProtectData(i: *const Blob, d: *const u16, e: *const Blob, r: *const u8, p: *const u8, f: u32, o: *mut Blob) -> i32;
        fn CryptUnprotectData(i: *const Blob, d: *mut *mut u16, e: *const Blob, r: *const u8, p: *const u8, f: u32, o: *mut Blob) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn LocalFree(p: *mut u8) -> *mut u8;
    }
    pub fn run(data: &[u8], seal: bool) -> Option<Vec<u8>> {
        let i = Blob(data.len() as u32, data.as_ptr() as *mut u8);
        let mut o = Blob(0, std::ptr::null_mut());
        // SAFETY: both blobs outlive the call; Windows allocates the output, freed below. 1 = never show a prompt.
        unsafe {
            let ok = if seal {
                CryptProtectData(&i, std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), 1, &mut o)
            } else {
                CryptUnprotectData(&i, std::ptr::null_mut(), std::ptr::null(), std::ptr::null(), std::ptr::null(), 1, &mut o)
            };
            if ok == 0 || o.1.is_null() {
                return None;
            }
            let v = std::slice::from_raw_parts(o.1, o.0 as usize).to_vec();
            LocalFree(o.1);
            Some(v)
        }
    }
}
#[cfg(not(windows))]
mod vault {
    /// No encryption here: the settings file itself is readable by its owner only.
    pub fn run(d: &[u8], _: bool) -> Option<Vec<u8>> {
        Some(d.to_vec())
    }
}

/// Make a key storable. On Windows it is encrypted so that only this user can read it back.
pub fn seal(key: &str) -> Option<String> {
    vault::run(key.as_bytes(), true).map(|b| b.iter().map(|x| format!("{x:02x}")).collect())
}

pub fn unseal(hex: &str) -> Option<String> {
    let b: Option<Vec<u8>> = (0..hex.len()).step_by(2).map(|i| hex.get(i..i + 2).and_then(|h| u8::from_str_radix(h, 16).ok())).collect();
    String::from_utf8(vault::run(&b?, false)?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn addresses() {
        assert_eq!(clean_url(" localhost:1234/v1/ "), "http://localhost:1234");
        assert_eq!(clean_url("https://openrouter.ai/api/v1"), "https://openrouter.ai/api");
        for u in ["http://127.0.0.1:1", "http://192.168.1.5:8080", "http://localhost", "http://nas:11434", "http://[::1]:80"] {
            assert!(is_local(u), "{u}");
        }
        assert!(!is_local("https://api.example.com/v1") && !is_local("http://8.8.8.8:80"));
    }

    #[test]
    fn json_inside_other_text() {
        for t in ["{\"items\":[1]}", "<think>{hm}</think>\n{\"items\":[1]}", "Sure!\n```json\n{\"items\":[1]}\n```"] {
            assert_eq!(json_in(t).unwrap()["items"][0], 1, "{t}");
        }
        assert!(json_in("[{\"id\":1},{\"id\":2}]").unwrap().is_array());
        assert!(json_in("no").is_err() && json_in("").is_err() && json_in("}{").is_err());
    }

    #[test]
    #[cfg(windows)]
    fn keys_come_back() {
        let s = seal("abc-ß").unwrap();
        assert!(!s.contains("6162632d")); // "abc-" in hex
        assert_eq!(unseal(&s).unwrap(), "abc-ß");
        assert!(unseal("zz").is_none() && unseal("00ff").is_none());
    }

    /// A stand-in for LM Studio and the like: wants a key, refuses unknown fields.
    #[test]
    fn openai_style_app() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || {
            for s in l.incoming() {
                let mut s = s.unwrap();
                let (mut buf, mut t) = (vec![0; 65536], String::new());
                loop {
                    let n = s.read(&mut buf).unwrap_or(0);
                    t.push_str(&String::from_utf8_lossy(&buf[..n]));
                    let Some((head, body)) = t.split_once("\r\n\r\n") else { if n == 0 { break } else { continue } };
                    let len: usize = head.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length: ").and_then(|v| v.parse().ok())).unwrap_or(0);
                    if n == 0 || body.len() >= len || head.to_lowercase().contains("chunked") && body.ends_with("0\r\n\r\n") { break }
                }
                let (code, body) = if t.is_empty() {
                    continue;
                } else if !t.contains("Bearer k1") {
                    ("401 No", "{}".to_string())
                } else if t.starts_with("GET /v1/models") {
                    ("200 OK", r#"{"data":[{"id":"nomic-embed-text"},{"id":"llama"},{"id":"qwen3-4b"}]}"#.into())
                } else if t.contains("chat_template_kwargs") {
                    ("400 Bad", "{}".into())
                } else {
                    ("200 OK", r#"{"choices":[{"message":{"content":"Here: {\"items\":[{\"id\":7}]}"}}]}"#.into())
                };
                let _ = s.write_all(format!("HTTP/1.1 {code}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes());
            }
        });
        assert_eq!(Link { url: url.clone(), key: "".into(), ollama: false }.state(), State::NeedsKey);
        let k = Link::detect(&url, "k1");
        assert!(!k.ollama);
        assert_eq!(k.state(), State::Running(vec!["qwen3-4b".into(), "llama".into()]));
        assert_eq!(k.ask("qwen3-4b", "hi").unwrap()["items"][0]["id"], 7);
        assert_eq!(Link { url: "http://127.0.0.1:9".into(), key: "".into(), ollama: false }.state(), State::Stopped);
    }
}
