//! Runs the real `sonem.exe` against libraries full of broken files. Nothing
//! in a library may stop the good files around it from being indexed.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

struct Env {
    dir: PathBuf,
}

impl Env {
    fn new(name: &str) -> Env {
        let dir = std::env::temp_dir().join(format!("sonem-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("lib")).unwrap();
        Env { dir }
    }
    fn lib(&self) -> PathBuf {
        self.dir.join("lib")
    }
    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_sonem"));
        c.args(args).env("SONEM_DATA", self.dir.join("data")).env("SONEM_FILE_TIMEOUT", "3").env("SONEM_TEST_FAULTS", "1");
        c
    }
    fn run(&self, args: &[&str]) -> String {
        let o = self.cmd(args).output().unwrap();
        let s = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        assert!(o.status.success(), "{args:?} failed: {s}");
        s
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// WAV bytes with full control over the (possibly nonsensical) header.
fn wav(format: u16, ch: u16, rate: u32, bits: u16, data: &[u8], claimed: u32) -> Vec<u8> {
    let align = ch.wrapping_mul(bits / 8);
    let mut v = b"RIFF".to_vec();
    v.extend(claimed.wrapping_add(36).to_le_bytes());
    v.extend(b"WAVEfmt ");
    v.extend(16u32.to_le_bytes());
    v.extend(format.to_le_bytes());
    v.extend(ch.to_le_bytes());
    v.extend(rate.to_le_bytes());
    v.extend(rate.wrapping_mul(align as u32).to_le_bytes());
    v.extend(align.to_le_bytes());
    v.extend(bits.to_le_bytes());
    v.extend(b"data");
    v.extend(claimed.to_le_bytes());
    v.extend(data);
    v
}

fn tone(secs: f64) -> Vec<u8> {
    let n = (44100.0 * secs) as usize;
    let d: Vec<u8> = (0..n).flat_map(|i| (((i as f64 * 0.05).sin() * 12000.0) as i16).to_le_bytes()).collect();
    let len = d.len() as u32;
    wav(1, 1, 44100, 16, &d, len)
}

fn garbage(n: usize, mut seed: u32) -> Vec<u8> {
    (0..n)
        .map(|_| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 17) as u8
        })
        .collect()
}

fn put(dir: &Path, name: &str, data: &[u8]) {
    let p = dir.join(name);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, data).unwrap();
}

#[test]
fn broken_files_never_stop_the_index() {
    let e = Env::new("broken");
    let l = e.lib();
    let good = tone(1.0);
    for i in 0..30 {
        put(&l, &format!("good/Rustle_Cloth_{i:02}.wav"), &good);
    }
    put(&l, "bad/empty.wav", b"");
    for ext in ["wav", "mp3", "flac", "ogg", "m4a", "aif", "caf", "aac", "wv", "opus"] {
        put(&l, &format!("bad/garbage.{ext}"), &garbage(60_000, 7));
        put(&l, &format!("bad/tiny.{ext}"), &garbage(5, 3));
        put(&l, &format!("bad/text.{ext}"), b"this is not audio");
    }
    put(&l, "bad/no_channels.wav", &wav(1, 0, 44100, 16, &garbage(4000, 1), 4000));
    put(&l, "bad/no_rate.wav", &wav(1, 1, 0, 16, &garbage(4000, 1), 4000));
    put(&l, "bad/odd_bits.wav", &wav(1, 2, 44100, 13, &garbage(4000, 1), 4000));
    put(&l, "bad/huge_claim.wav", &wav(1, 2, 44100, 16, &garbage(4000, 1), u32::MAX - 40));
    put(&l, "bad/header_only.wav", &wav(1, 2, 44100, 16, &[], 0));
    let nan: Vec<u8> = std::iter::repeat(f32::NAN.to_le_bytes()).take(30_000).flatten().collect();
    put(&l, "bad/nan.wav", &wav(3, 1, 44100, 32, &nan, nan.len() as u32));
    put(&l, "bad/truncated.wav", &good[..good.len() / 3]);
    put(&l, "bad/fault_hang.wav", &good);
    put(&l, "bad/fault_abort.wav", &good);
    put(&l, "bad/fault_panic.wav", &good);
    put(&l, "日本語 🎧/Ré#m_é♯ 120BPM_ñ 'quote\u{2019} %_[x].wav", &good);
    put(&l, &format!("deep/{}/{}/hit.wav", "a".repeat(120), "b".repeat(120)), &good); // past MAX_PATH

    e.run(&["add", l.to_str().unwrap()]);
    let t = Instant::now();
    let out = e.run(&["index", "--threads", "4"]);
    assert!(t.elapsed() < Duration::from_secs(40), "too slow: {out}");
    let bad = e.run(&["unreadable"]);
    assert!(!bad.contains("Rustle_Cloth"), "{bad}");
    assert!(!bad.contains("hit.wav") && !bad.contains("120BPM"), "{bad}");
    assert!(bad.lines().any(|l| l.contains("fault_hang") && l.contains("timed out")), "{bad}");
    assert!(bad.lines().any(|l| l.contains("fault_abort") && l.contains("crashed")), "{bad}");
    assert!(bad.lines().any(|l| l.contains("fault_panic") && l.contains("crashed")), "{bad}");
    let doc = e.run(&["doctor"]);
    assert!(doc.contains("catalog: ok") && doc.contains("search index: ok") && doc.contains("waiting for analysis: 0"), "{doc}");
    assert!(e.run(&["find", "rustle", "--limit", "1"]).starts_with("1 of 30"));
    // Nothing left to do, so a second run is a no-op.
    let again = e.run(&["index"]);
    assert!(again.contains("0 new, 0 changed, 0 removed") && again.contains("0 analysed"), "{again}");
}

#[test]
fn killed_run_resumes_and_only_one_runs() {
    let e = Env::new("resume");
    let good = tone(20.0);
    for i in 0..60 {
        put(&e.lib(), &format!("Whoosh_{i:02}.wav"), &good);
    }
    // Keeps the first run busy long enough to meet it.
    for i in 0..2 {
        put(&e.lib(), &format!("A_fault_hang_{i}.wav"), &good);
    }
    e.run(&["add", e.lib().to_str().unwrap()]);
    let mut first = e.cmd(&["index", "--threads", "2"]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    let second = e.cmd(&["index"]).output().unwrap();
    assert!(!second.status.success());
    assert!(String::from_utf8_lossy(&second.stderr).contains("already indexing"));
    first.kill().unwrap();
    first.wait().unwrap();
    let out = e.run(&["index", "--threads", "4"]);
    assert!(!out.contains("already indexing"), "{out}");
    let doc = e.run(&["doctor"]);
    assert!(doc.contains("catalog: ok") && doc.contains("waiting for analysis: 0"), "{doc}");
    assert_eq!(e.run(&["unreadable"]).lines().count(), 3);
}

#[test]
fn nested_twin_and_missing_libraries() {
    let e = Env::new("libs");
    let good = tone(0.5);
    put(&e.lib(), "a/SFX/one.wav", &good);
    put(&e.lib(), "a/SFX/extra.wav", &good);
    put(&e.lib(), "b/SFX/two.wav", &good);
    e.run(&["add", e.lib().to_str().unwrap()]);
    e.run(&["add", e.lib().join("a/SFX").to_str().unwrap()]); // inside the first
    e.run(&["add", e.lib().join("b/SFX").to_str().unwrap()]); // same name again
    let out = e.run(&["index"]);
    assert!(out.contains("3 new") && !out.contains("scan failed"), "{out}");
    let libs = e.run(&["libs"]);
    assert!(libs.contains("\tSFX\t") && libs.contains("\tSFX (b)\t"), "{libs}");
    e.run(&["fav", "1"]);
    // A drive that is not there keeps its records.
    std::fs::rename(e.lib(), e.dir.join("away")).unwrap();
    let out = e.run(&["index"]);
    assert!(out.contains("offline") && out.contains("0 removed"), "{out}");
    std::fs::rename(e.dir.join("away"), e.lib()).unwrap();
    std::fs::remove_file(e.lib().join("a/SFX/extra.wav")).unwrap();
    let out = e.run(&["index"]);
    assert!(out.contains("1 removed"), "{out}");
    // A folder emptied completely looks like an unmounted share: kept.
    std::fs::remove_file(e.lib().join("a/SFX/one.wav")).unwrap();
    let out = e.run(&["index"]);
    assert!(out.contains("0 removed") && out.contains("looks empty"), "{out}");
    // No query, however odd, may fail.
    for q in ["\"", "((", "a AND", "-", "-x", "key:", "key:é", "note:9", "bpm:..", "bpm:x", "dur:<", "type:", "tag:\"", "*", "NEAR(a b)", "日本", "id:", "folder:%", "lib:'", "♯♯♯", "x:y:z", "' OR 1=1 --"] {
        e.run(&["find", "--limit", "3", "--", q].iter().filter(|a| **a != "--").copied().collect::<Vec<_>>());
    }
}
