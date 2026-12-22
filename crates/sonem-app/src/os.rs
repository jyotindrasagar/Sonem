//! Everything the app asks of the operating system, for Windows, macOS and Linux.

use std::path::Path;
use std::process::Command;

/// What the file browser is called here.
pub const FILES: &str = if cfg!(windows) { "Explorer" } else if cfg!(target_os = "macos") { "Finder" } else { "the file manager" };

/// A shortcut as it is written here: Ctrl is Cmd on a Mac.
pub fn keys(s: &str) -> String {
    if cfg!(target_os = "macos") { s.replace("Ctrl", "Cmd").replace("Alt", "Option") } else { s.into() }
}

fn run(program: &str, args: &[&std::ffi::OsStr]) {
    if let Ok(mut c) = Command::new(program).args(args).spawn() {
        std::thread::spawn(move || c.wait()); // or it lingers as a zombie on Unix
    }
}

/// Open a folder or a web address with whatever the user normally uses.
pub fn open(what: &str) {
    run(if cfg!(windows) { "explorer" } else if cfg!(target_os = "macos") { "open" } else { "xdg-open" }, &[what.as_ref()]);
}

pub fn open_text(p: &Path) {
    if cfg!(windows) {
        run("notepad", &[p.as_os_str()]);
    } else if cfg!(target_os = "macos") {
        run("open", &["-t".as_ref(), p.as_os_str()]);
    } else {
        run("xdg-open", &[p.as_os_str()]);
    }
}

/// Show a file in its folder.
pub fn reveal(path: &str) {
    if cfg!(windows) {
        run("explorer", &[format!("/select,{path}").as_ref()]);
    } else if cfg!(target_os = "macos") {
        run("open", &["-R".as_ref(), path.as_ref()]);
    } else if let Some(dir) = Path::new(path).parent() {
        run("xdg-open", &[dir.as_os_str()]);
    }
}

/// Put the file itself on the clipboard, as the file browser does.
#[cfg(windows)]
pub fn copy_file(path: &str) -> anyhow::Result<()> {
    let _open = clipboard_win::Clipboard::new_attempts(10).map_err(|e| anyhow::anyhow!("clipboard is busy: {e}"))?;
    clipboard_win::raw::empty().and_then(|_| clipboard_win::raw::set_file_list(&[path])).map_err(|e| anyhow::anyhow!("{e}"))
}

#[cfg(target_os = "macos")]
pub fn copy_file(path: &str) -> anyhow::Result<()> {
    // The path goes in as an argument, never as script text.
    let o = Command::new("osascript").args(["-e", "on run a", "-e", "set the clipboard to (POSIX file (item 1 of a))", "-e", "end run", path]).output()?;
    anyhow::ensure!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr).trim());
    Ok(())
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn copy_file(path: &str) -> anyhow::Result<()> {
    use std::io::Write;
    let uri: String = path.bytes().map(|b| if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    let tries: [(&str, &[&str]); 2] = [("wl-copy", &["--type", "text/uri-list"]), ("xclip", &["-selection", "clipboard", "-t", "text/uri-list"])];
    for (program, args) in tries {
        if (program == "wl-copy") != std::env::var_os("WAYLAND_DISPLAY").is_some() {
            continue;
        }
        let Ok(mut c) = Command::new(program).args(args).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn() else {
            anyhow::bail!("install `{program}` to copy files");
        };
        c.stdin.take().unwrap().write_all(format!("file://{uri}\r\n").as_bytes())?;
        std::thread::spawn(move || c.wait());
        return Ok(());
    }
    anyhow::bail!("no desktop to copy to")
}

/// Hand the file to the system's own drag and drop, and tell whether it was dropped.
#[cfg(any(windows, target_os = "macos"))]
pub fn drag_out(frame: &eframe::Frame, path: std::path::PathBuf, chip: Vec<u8>) -> Result<bool, String> {
    use std::sync::{atomic::{AtomicBool, Ordering::Relaxed}, Arc};
    // Windows answers before this returns. macOS answers later, so there it counts as dropped.
    let dropped = Arc::new(AtomicBool::new(cfg!(target_os = "macos")));
    let d = dropped.clone();
    let done = move |r: drag::DragResult, _p| d.store(matches!(r, drag::DragResult::Dropped), Relaxed);
    drag::start_drag(frame, drag::DragItem::Files(vec![path]), drag::Image::Raw(chip), done, drag::Options { skip_animatation_on_cancel_or_failure: true, ..Default::default() }).map_err(|e| e.to_string())?;
    Ok(dropped.load(Relaxed))
}

/// The window library has no drag-out on Linux: the file is copied instead.
#[cfg(not(any(windows, target_os = "macos")))]
pub fn drag_out(_: &eframe::Frame, path: std::path::PathBuf, _: Vec<u8>) -> Result<bool, String> {
    copy_file(&path.to_string_lossy()).map_err(|e| e.to_string())?;
    Ok(true)
}
