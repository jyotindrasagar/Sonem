//! Self-update from GitHub Releases.
//!
//! A release carries the program files as plain assets (SonemApp.exe, sonem.exe,
//! AI_GUIDE.md) plus SHA256SUMS.txt. Updating = download each to `<name>.new`
//! beside the running exe, verify size and SHA-256, then swap: Windows lets a
//! running exe be renamed, so `<name>` -> `<name>.old`, `<name>.new` -> `<name>`.
//! The `.old` files are removed on the next start. The Data folder is never touched.

use anyhow::{anyhow, bail, Context, Result};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::Read;
use std::path::PathBuf;
use std::time::Duration;

pub const REPO: &str = "jyotindrasagar/Sona-0wO";
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
/// Files a release may replace. Anything else in a release is ignored.
pub const FILES: &[&str] = &["SonemApp.exe", "sonem.exe", "AI_GUIDE.md"];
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

fn parse_ver(v: &str) -> Vec<u64> {
    v.trim().trim_start_matches(['v', 'V']).split(['.', '-', '+']).map(|p| p.parse().unwrap_or(0)).take(3).collect()
}

pub fn is_newer(candidate: &str, current: &str) -> bool {
    parse_ver(candidate) > parse_ver(current)
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(10)).timeout_read(Duration::from_secs(60)).build()
}

/// Latest published release, if it is newer than this build.
pub fn check() -> Result<Option<Release>> {
    let resp = get(&format!("https://api.github.com/repos/{REPO}/releases/latest"), "application/vnd.github+json").call();
    let v: Value = match resp {
        Ok(r) => r.into_json()?,
        // No release yet, or a private repository without a usable token.
        Err(ureq::Error::Status(404, _)) => {
            if token().is_none() {
                bail!("no release visible: the repository is private; sign in with `gh auth login` or set GITHUB_TOKEN");
            }
            return Ok(None);
        }
        Err(e) => return Err(anyhow!(e).context("could not reach GitHub")),
    };
    let version = v["tag_name"].as_str().unwrap_or("").trim_start_matches(['v', 'V']).to_string();
    if version.is_empty() || !is_newer(&version, CURRENT) {
        return Ok(None);
    }
    let assets = v["assets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| {
            Some(Asset {
                name: a["name"].as_str()?.to_string(),
                url: a["url"].as_str()?.to_string(),
                size: a["size"].as_u64().unwrap_or(0),
                sha256: a["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).map(|s| s.to_lowercase()),
            })
        })
        .collect();
    Ok(Some(Release { version, notes: v["body"].as_str().unwrap_or("").to_string(), assets }))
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

/// Download and verify every program file of a release next to the exe.
/// Returns the staged file names. Nothing is replaced yet.
pub fn stage(rel: &Release, progress: impl Fn(&str)) -> Result<Vec<String>> {
    let dir = install_dir()?;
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
    for a in rel.assets.iter().filter(|a| FILES.contains(&a.name.as_str())) {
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
        std::fs::write(dir.join(format!("{}.new", a.name)), &data)?;
        staged.push(a.name.clone());
    }
    if staged.iter().all(|n| n != "SonemApp.exe" && n != "sonem.exe") {
        bail!("release {} contains no program files", rel.version);
    }
    std::fs::write(dir.join(MARKER), &rel.version)?;
    Ok(staged)
}

/// Version waiting to be applied, if any.
pub fn staged_version() -> Option<String> {
    let marker = install_dir().ok()?.join(MARKER);
    let v = std::fs::read_to_string(&marker).ok()?.trim().to_string();
    if is_newer(&v, CURRENT) {
        return Some(v);
    }
    // Left over from before a newer install: applying it would downgrade.
    let _ = std::fs::remove_file(marker);
    for name in FILES {
        let _ = std::fs::remove_file(install_dir().ok()?.join(format!("{name}.new")));
    }
    None
}

/// Swap staged files into place. Safe while the programs are running.
pub fn apply() -> Result<Option<String>> {
    let dir = install_dir()?;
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

/// Remove leftovers of a previous swap (fails silently while still in use).
pub fn cleanup() {
    if let Ok(dir) = install_dir() {
        for name in FILES {
            let _ = std::fs::remove_file(dir.join(format!("{name}.old")));
        }
    }
}

/// Check, download, verify and install in one go. Returns the new version.
pub fn update_now(progress: impl Fn(&str)) -> Result<Option<String>> {
    let Some(rel) = check()? else { return Ok(None) };
    stage(&rel, &progress)?;
    apply()
}

pub fn relaunch(exe_name: &str) -> Result<()> {
    let exe = install_dir()?.join(exe_name);
    std::process::Command::new(exe).spawn()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn versions() {
        assert!(super::is_newer("v2.0.2", "2.0.1"));
        assert!(super::is_newer("2.1.0", "2.0.9"));
        assert!(!super::is_newer("2.0.1", "2.0.1"));
        assert!(!super::is_newer("1.9.9", "2.0.1"));
    }
}

