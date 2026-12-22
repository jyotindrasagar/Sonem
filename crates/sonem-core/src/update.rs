//! Self-update from GitHub Releases.
//!
//! A release carries what each system needs: the plain program files for
//! Windows, one archive each for macOS and Linux. A release without files for
//! this system is skipped, so the systems can be released at their own pace.
//! Updating = download, verify size and SHA-256, put each file as `<name>.new`
//! beside the installed one, then swap: `<name>` -> `<name>.old`,
//! `<name>.new` -> `<name>`, which works while the program runs. The `.old`
//! files are removed on the next start. The catalog is never touched.

use anyhow::{anyhow, bail, Context, Result};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::Read;
use std::path::PathBuf;
use std::time::Duration;

/// By number, not by name, so that renaming the repository does not cut off updates.
const API: &str = "https://api.github.com/repositories/1505443621";
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
/// Files a release may replace, relative to `base()`. Anything else in it is ignored.
#[cfg(windows)]
pub const FILES: &[&str] = &["SonemApp.exe", "sonem.exe", "AI_GUIDE.md"];
/// The whole signed bundle changes together, or macOS would find it damaged.
#[cfg(target_os = "macos")]
pub const FILES: &[&str] = &["MacOS/SonemApp", "MacOS/sonem", "Resources/AI_GUIDE.md", "Resources/sonem.icns", "Info.plist", "_CodeSignature/CodeResources"];
#[cfg(not(any(windows, target_os = "macos")))]
pub const FILES: &[&str] = &["SonemApp", "sonem", "AI_GUIDE.md"];

/// What a release must contain to be meant for this system.
#[cfg(windows)]
const NEEDED: &str = "SonemApp.exe";
#[cfg(target_os = "macos")]
const NEEDED: &str = "Sonem-macos.zip";
#[cfg(not(any(windows, target_os = "macos")))]
const NEEDED: &str = "Sonem-linux-x86_64.tar.gz";
/// The folder inside the archive that `FILES` are relative to.
#[cfg(target_os = "macos")]
const INSIDE: &str = "Sonem.app/Contents";
#[cfg(not(any(windows, target_os = "macos")))]
const INSIDE: &str = "Sonem";

pub const PAGE: &str = "https://github.com/jyotindrasagar/Sona-0wO/releases";
const MARKER: &str = "update.staged";

/// GitHub token for private repositories: SONEM_GITHUB_TOKEN / GITHUB_TOKEN /
/// GH_TOKEN, else the GitHub CLI's login (`gh auth token`). Sent only to GitHub.
fn token() -> Option<String> {
    for k in ["SONEM_GITHUB_TOKEN", "GITHUB_TOKEN", "GH_TOKEN"] {
        if let Ok(t) = std::env::var(k) {
            if !t.trim().is_empty() {
                return Some(t.trim().to_string());
            }
        }
    }
    let mut cmd = std::process::Command::new("gh");
    cmd.args(["auth", "token"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let out = cmd.output().ok()?;
    let t = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (out.status.success() && !t.is_empty()).then_some(t)
}

fn get(url: &str, accept: &str) -> ureq::Request {
    let mut r = agent().get(url).set("User-Agent", "Sonem-updater").set("Accept", accept);
    if let Some(t) = token() {
        r = r.set("Authorization", &format!("Bearer {t}"));
    }
    r
}

#[derive(Debug, Clone)]
pub struct Asset {
    pub name: String,
    /// API URL: works for private repositories with a token.
    pub url: String,
    pub size: u64,
    pub sha256: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Release {
    pub version: String,
    pub notes: String,
    pub assets: Vec<Asset>,
}

pub fn install_dir() -> Result<PathBuf> {
    Ok(std::env::current_exe()?.parent().ok_or_else(|| anyhow!("no exe folder"))?.to_path_buf())
}

/// The folder `FILES` are relative to: the program's own, or a Mac bundle's `Contents`.
fn base() -> Result<PathBuf> {
    let dir = install_dir()?;
    if cfg!(target_os = "macos") {
        return dir.parent().filter(|p| p.ends_with("Contents")).map(PathBuf::from).ok_or_else(|| anyhow!("not running from Sonem.app"));
    }
    Ok(dir)
}

pub fn guide() -> Result<PathBuf> {
    Ok(base()?.join(if cfg!(target_os = "macos") { "Resources/AI_GUIDE.md" } else { "AI_GUIDE.md" }))
}

/// Whether Sonem may replace its own files here. Not when it was put in a
/// system folder, or when macOS runs a fresh download from a read-only copy.
pub fn can_install() -> bool {
    let Ok(dir) = base() else { return false };
    let probe = dir.join(format!("update.probe{}", std::process::id()));
    let ok = std::fs::write(&probe, b"").is_ok();
    let _ = std::fs::remove_file(probe);
    ok
}

fn parse_ver(v: &str) -> Vec<u64> {
    v.trim().trim_start_matches(['v', 'V']).split(['.', '-', '+']).map(|p| p.parse().unwrap_or(0)).take(3).collect()
}

pub fn is_newer(candidate: &str, current: &str) -> bool {
    parse_ver(candidate) > parse_ver(current)
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().redirect_auth_headers(ureq::RedirectAuthHeaders::SameHost).timeout_connect(Duration::from_secs(10)).timeout_read(Duration::from_secs(60)).build()
}

fn release(v: &Value) -> Option<Release> {
    if v["draft"] == true || v["prerelease"] == true {
        return None;
    }
    let version = v["tag_name"].as_str()?.trim_start_matches(['v', 'V']).to_string();
    let assets: Vec<Asset> = v["assets"]
        .as_array()?
        .iter()
        .filter_map(|a| {
            Some(Asset {
                name: a["name"].as_str()?.to_string(),
                url: a["url"].as_str()?.to_string(),
                size: a["size"].as_u64().unwrap_or(0),
                sha256: a["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).map(|s| s.to_lowercase()),
            })
        })
        .collect();
    assets.iter().any(|a| a.name == NEEDED).then(|| Release { version, notes: v["body"].as_str().unwrap_or("").to_string(), assets })
}

/// Newest published release for this system, if it is newer than this build.
pub fn check() -> Result<Option<Release>> {
    let resp = get(&format!("{API}/releases?per_page=50"), "application/vnd.github+json").call();
    let v: Value = match resp {
        Ok(r) => r.into_json()?,
        // A private repository without a usable token.
        Err(ureq::Error::Status(404, _)) => bail!("no release visible: the repository is private; sign in with `gh auth login` or set GITHUB_TOKEN"),
        Err(e) => return Err(anyhow!(e).context("could not reach GitHub")),
    };
    let best = v.as_array().into_iter().flatten().filter_map(release).max_by_key(|r| parse_ver(&r.version));
    Ok(best.filter(|r| is_newer(&r.version, CURRENT)))
}

fn download(url: &str) -> Result<Vec<u8>> {
    // GitHub answers with a redirect to signed storage; ureq drops the
    // Authorization header when the redirect leaves api.github.com.
    let resp = get(url, "application/octet-stream").call()?;
    let mut buf = Vec::new();
    resp.into_reader().take(512 * 1024 * 1024).read_to_end(&mut buf)?;
    Ok(buf)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Unpack a verified archive with the system's own tool and return the program files in it.
#[cfg(not(windows))]
fn unpack(archive: &[u8]) -> Result<Vec<(&'static str, Vec<u8>)>> {
    struct Temp(PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let t = Temp(std::env::temp_dir().join(format!("sonem-update-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&t.0);
    std::fs::create_dir(&t.0)?;
    let file = t.0.join(NEEDED);
    std::fs::write(&file, archive)?;
    let mut c = if cfg!(target_os = "macos") {
        let mut c = std::process::Command::new("ditto");
        c.args(["-x", "-k"]).arg(&file).arg(&t.0);
        c
    } else {
        let mut c = std::process::Command::new("tar");
        c.arg("-xzf").arg(&file).arg("-C").arg(&t.0);
        c
    };
    if !c.status()?.success() {
        bail!("could not unpack {NEEDED}");
    }
    FILES.iter().map(|f| Ok((*f, std::fs::read(t.0.join(INSIDE).join(f)).with_context(|| format!("{f} is missing in {NEEDED}"))?))).collect()
}

/// Download and verify every program file of a release next to the exe.
/// Returns the staged file names. Nothing is replaced yet.
pub fn stage(rel: &Release, progress: impl Fn(&str)) -> Result<Vec<String>> {
    let dir = base()?;
    // Checksums: GitHub's own asset digest, else the release's SHA256SUMS.txt.
    let mut sums: HashMap<String, String> = HashMap::new();
    if let Some(a) = rel.assets.iter().find(|a| a.name.eq_ignore_ascii_case("SHA256SUMS.txt")) {
        let text = String::from_utf8_lossy(&download(&a.url)?).into_owned();
        for line in text.lines() {
            let mut it = line.split_whitespace();
            if let (Some(h), Some(n)) = (it.next(), it.next()) {
                sums.insert(n.trim_start_matches('*').to_string(), h.to_lowercase());
            }
        }
    }
    let mut staged = vec![];
    for a in rel.assets.iter().filter(|a| a.name == NEEDED || cfg!(windows) && FILES.contains(&a.name.as_str())) {
        progress(&format!("Downloading {}", a.name));
        let data = download(&a.url)?;
        if a.size > 0 && data.len() as u64 != a.size {
            bail!("{}: size mismatch", a.name);
        }
        let want = a.sha256.clone().or_else(|| sums.get(&a.name).cloned()).ok_or_else(|| anyhow!("{}: release has no checksum, refusing", a.name))?;
        let got = hex(&Sha256::digest(&data));
        if got != want {
            bail!("{}: checksum mismatch", a.name);
        }
        #[cfg(windows)]
        let files = [(a.name.as_str(), data)];
        #[cfg(not(windows))]
        let files = unpack(&data)?;
        for (name, data) in files {
            let new = dir.join(format!("{name}.new"));
            std::fs::write(&new, &data)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&new, std::fs::Permissions::from_mode(if name.contains('.') { 0o644 } else { 0o755 }))?;
            }
            staged.push(name.to_string());
        }
    }
    if staged.is_empty() {
        bail!("release {} contains no program files", rel.version);
    }
    std::fs::write(dir.join(MARKER), &rel.version)?;
    Ok(staged)
}

/// Version waiting to be applied, if any.
pub fn staged_version() -> Option<String> {
    let marker = base().ok()?.join(MARKER);
    let v = std::fs::read_to_string(&marker).ok()?.trim().to_string();
    if is_newer(&v, CURRENT) {
        return Some(v);
    }
    // Left over from before a newer install: applying it would downgrade.
    let _ = std::fs::remove_file(marker);
    for name in FILES {
        let _ = std::fs::remove_file(base().ok()?.join(format!("{name}.new")));
    }
    None
}

/// Swap staged files into place. Safe while the programs are running.
pub fn apply() -> Result<Option<String>> {
    let dir = base()?;
    let Some(ver) = staged_version() else { return Ok(None) };
    for name in FILES {
        let new = dir.join(format!("{name}.new"));
        if !new.exists() {
            continue;
        }
        let cur = dir.join(name);
        let old = dir.join(format!("{name}.old"));
        let _ = std::fs::remove_file(&old);
        if cur.exists() {
            std::fs::rename(&cur, &old).with_context(|| format!("could not move {name} aside"))?;
        }
        if let Err(e) = std::fs::rename(&new, &cur) {
            // Put the previous version back so the install stays usable.
            let _ = std::fs::rename(&old, &cur);
            return Err(e).with_context(|| format!("could not install new {name}"));
        }
    }
    let _ = std::fs::remove_file(dir.join(MARKER));
    Ok(Some(ver))
}

/// Remove what an update leaves behind: the replaced programs, and pieces of a
/// download that never finished. After a restart the old program may still be
/// closing and cannot be deleted yet, so this keeps trying for a while.
pub fn cleanup() {
    let Ok(dir) = base() else { return };
    std::thread::spawn(move || {
        for _ in 0..30 {
            if clean(&dir, Duration::from_secs(3600)) {
                return;
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    });
}

/// True once nothing is left. `age` protects a download that is still going on.
fn clean(dir: &std::path::Path, age: Duration) -> bool {
    let mut done = true;
    for name in FILES {
        let old = dir.join(format!("{name}.old"));
        done &= !old.exists() || std::fs::remove_file(old).is_ok();
        let new = dir.join(format!("{name}.new"));
        let stale = new.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|e| e >= age));
        if stale && !dir.join(MARKER).exists() {
            let _ = std::fs::remove_file(new);
        }
    }
    done
}

/// Check, download, verify and install in one go. Returns the new version.
pub fn update_now(progress: impl Fn(&str)) -> Result<Option<String>> {
    let Some(rel) = check()? else { return Ok(None) };
    if !can_install() {
        bail!("version {} is out: download it from {PAGE}", rel.version);
    }
    stage(&rel, &progress)?;
    apply()
}

pub fn relaunch() -> Result<()> {
    let exe = install_dir()?.join(if cfg!(windows) { "SonemApp.exe" } else { "SonemApp" });
    std::process::Command::new(exe).spawn()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert!(super::is_newer("v2.0.2", "2.0.1"));
        assert!(super::is_newer("2.1.0", "2.0.9"));
        assert!(!super::is_newer("2.0.1", "2.0.1"));
        assert!(!super::is_newer("1.9.9", "2.0.1"));
    }

    #[test]
    fn leftovers_are_removed() {
        let d = std::env::temp_dir().join(format!("sonem-clean-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let put = |n: &str| std::fs::write(d.join(n), "x").unwrap();
        let (one, two) = (FILES[0], FILES[1]);
        for f in FILES { std::fs::create_dir_all(d.join(f).parent().unwrap()).unwrap() }
        for n in [two.to_string(), format!("{two}.old"), format!("{one}.old"), format!("{one}.new"), MARKER.into()] { put(&n) }
        let has = |n: String| d.join(n).exists();
        assert!(clean(&d, Duration::ZERO));
        // The waiting update stays, the replaced files go.
        assert!(has(two.into()) && has(format!("{one}.new")) && !has(format!("{two}.old")) && !has(format!("{one}.old")));
        std::fs::remove_file(d.join(MARKER)).unwrap();
        clean(&d, Duration::from_secs(3600));
        assert!(has(format!("{one}.new")));
        clean(&d, Duration::ZERO);
        assert!(!has(format!("{one}.new")));
        std::fs::remove_dir_all(d).unwrap();
    }

    /// A release for other systems only must not be offered here.
    #[test]
    fn releases_for_other_systems_are_skipped() {
        let rel = |name: &str| serde_json::json!({"tag_name": "v9.0.0", "assets": [{"name": name, "url": "u", "size": 1, "digest": "sha256:AB"}]});
        assert!(release(&rel("something-else.zip")).is_none());
        let r = release(&rel(NEEDED)).unwrap();
        assert_eq!((r.version.as_str(), r.assets[0].sha256.as_deref()), ("9.0.0", Some("ab")));
        let mut d = rel(NEEDED);
        d["prerelease"] = true.into();
        assert!(release(&d).is_none());
    }
}
