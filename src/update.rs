//! Telling the operator there is a newer bridge, and installing it when they
//! press the button.
//!
//! The builds are the files of this repository's GitHub releases. The site
//! serves the latest release's `manifest.json` at `/api/v1/bridge/releases` —
//! the same manifest the Go bridge 1.6 read, so it is offered this one too —
//! and answers `/api/v1/bridge/download/<file>` with a redirect to the file on
//! GitHub. `files` are the bare programs, `installers` what an installed copy
//! is updated with.
//!
//! Three rules, kept from the Go bridge:
//! - **Never in the way.** No network, the site down: silence. A bridge that
//!   stopped forwarding contacts over a version check would be a worse bridge.
//! - **Never behind the operator's back.** The check tells; only the button
//!   installs. Restarting mid-activation loses contacts.
//! - **Verify before touching anything.** The download is checked against the
//!   manifest's size and SHA-256 before the running program is moved.
//!
//! The checksum comes from the same server as the file, so it proves the file
//! arrived whole, not that the server is honest.

use crate::engine::Shared;
use chrono::{DateTime, Local};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

pub const DEFAULT_BASE: &str = "https://uahamaward.com";
const FIRST_CHECK: Duration = Duration::from_secs(5);
const INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

static BASE: OnceLock<String> = OnceLock::new();
/// Where this program was started from, taken once: after the swap the system
/// names the renamed old file, and restarting that would restart the old version.
static EXE: OnceLock<Option<PathBuf>> = OnceLock::new();

/// Called at startup with the `-update-url` or `UAHAM_BRIDGE_UPDATE_URL` value.
pub fn init(base: Option<String>) {
    let _ = BASE.set(
        base.unwrap_or_else(|| DEFAULT_BASE.to_string())
            .trim_end_matches('/')
            .to_string(),
    );
    let _ = EXE.set(std::env::current_exe().ok());
}

fn base() -> &'static str {
    BASE.get().map_or(DEFAULT_BASE, String::as_str)
}

fn exe() -> Option<&'static Path> {
    EXE.get().and_then(|e| e.as_deref())
}

/// A build made by CI is a release; one made at a desk has nothing to compare
/// itself with, unless it is pointed at a test server on purpose.
fn checks_enabled() -> bool {
    option_env!("UAHAM_BRIDGE_RELEASE").is_some() || BASE.get().is_some_and(|b| b != DEFAULT_BASE)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Status {
    #[default]
    Idle,
    /// A development build.
    Disabled,
    Checking,
    Current {
        checked: DateTime<Local>,
    },
    Available(Available),
    Downloading {
        version: String,
        done: u64,
        total: u64,
    },
    Installing {
        version: String,
    },
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Available {
    pub version: String,
    pub notes: Notes,
    pub size: u64,
    /// Why the button cannot be offered; `None` when it can.
    pub blocked: Option<Blocked>,
    plan: Option<Plan>,
}

#[cfg(test)]
impl Available {
    /// What the window shows when a release is out, for its screenshots.
    pub fn demo(version: &str, uk: &str, en: &str) -> Available {
        Available {
            version: version.into(),
            notes: Notes {
                uk: uk.into(),
                en: en.into(),
            },
            size: 9_400_000,
            blocked: None,
            plan: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Blocked {
    /// No build for this system in the release.
    NoBuild,
    /// The program's folder cannot be written to.
    ReadOnly,
    /// An installed package needs `pkexec` to be replaced.
    NoPkexec,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Notes {
    #[serde(default)]
    pub uk: String,
    #[serde(default)]
    pub en: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Plan {
    /// Put the new program where this one is.
    Replace(FileEntry),
    /// Run the Windows installer, which replaces the program and starts it.
    Setup(FileEntry),
    /// Install the Debian package with `pkexec dpkg -i`, then start the program.
    Deb(FileEntry),
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
struct Manifest {
    version: String,
    #[serde(default)]
    files: Vec<FileEntry>,
    #[serde(default)]
    installers: Vec<FileEntry>,
    #[serde(default)]
    notes: Notes,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
struct FileEntry {
    file: String,
    os: String,
    arch: String,
    #[serde(default)]
    kind: String,
    size: u64,
    sha256: String,
}

/// How this copy was installed, which decides what replaces it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Install {
    Portable,
    WindowsSetup,
    Deb,
}

fn install_kind() -> Install {
    let Some(exe) = exe() else {
        return Install::Portable;
    };
    if cfg!(windows)
        && exe
            .parent()
            .is_some_and(|d| d.join("unins000.exe").is_file())
    {
        Install::WindowsSetup
    } else if cfg!(target_os = "linux") && exe.starts_with("/usr") {
        Install::Deb
    } else {
        Install::Portable
    }
}

/// This system in the manifest's terms, which are Go's.
fn platform() -> (&'static str, &'static str) {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        other => other,
    };
    let arch = match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        "x86" => "386",
        other => other,
    };
    (os, arch)
}

/// Checks now and then, as the settings allow.
pub async fn watch(shared: Arc<Shared>) {
    if !checks_enabled() {
        shared_update(&shared, |s| *s = Status::Disabled);
        return;
    }
    tokio::time::sleep(FIRST_CHECK).await;
    loop {
        if shared.state().config.check_updates {
            check(&shared, false).await;
        }
        tokio::time::sleep(INTERVAL).await;
    }
}

/// The «Check now» button.
pub async fn check_now(shared: &Arc<Shared>) {
    check(shared, true).await;
}

async fn check(shared: &Arc<Shared>, asked: bool) {
    let busy = matches!(
        shared.state().update,
        Status::Downloading { .. } | Status::Installing { .. }
    );
    if busy || (!asked && !checks_enabled()) {
        return;
    }
    let before = shared.state().update.clone();
    shared_update(shared, |s| *s = Status::Checking);
    let result = tokio::task::spawn_blocking(fetch_manifest)
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r);
    shared_update(shared, |s| {
        *s = match result {
            Ok(manifest) if is_newer(&manifest.version, crate::engine::VERSION) => {
                Status::Available(evaluate(manifest))
            }
            Ok(_) => Status::Current {
                checked: Local::now(),
            },
            // Said only to someone who asked; a quiet check that fails leaves
            // what was there.
            Err(e) if asked => Status::Failed(e),
            Err(_) => before,
        }
    });
}

fn shared_update(shared: &Arc<Shared>, f: impl FnOnce(&mut Status)) {
    shared.update_status(f);
}

fn fetch_manifest() -> Result<Manifest, String> {
    let url = format!("{}/api/v1/bridge/releases", base());
    let mut response = agent().get(&url).call().map_err(|e| e.to_string())?;
    let text = response
        .body_mut()
        .with_config()
        .limit(1 << 20)
        .read_to_string()
        .map_err(|e| e.to_string())?;
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .user_agent(format!("uaham-bridge/{}", crate::engine::VERSION))
        .build()
        .into()
}

fn evaluate(manifest: Manifest) -> Available {
    let (os, arch) = platform();
    let matching = |list: &[FileEntry], kind: &str| {
        list.iter()
            .find(|f| f.os == os && f.arch == arch && (kind.is_empty() || f.kind == kind))
            .cloned()
    };
    let plan = match install_kind() {
        Install::WindowsSetup => matching(&manifest.installers, "setup").map(Plan::Setup),
        Install::Deb => matching(&manifest.installers, "deb").map(Plan::Deb),
        Install::Portable => matching(&manifest.files, "").map(Plan::Replace),
    };
    let blocked = match &plan {
        None => Some(Blocked::NoBuild),
        Some(Plan::Replace(_)) if !folder_writable() => Some(Blocked::ReadOnly),
        Some(Plan::Deb(_)) if find_in_path("pkexec").is_none() => Some(Blocked::NoPkexec),
        _ => None,
    };
    Available {
        version: manifest.version,
        notes: manifest.notes,
        size: plan.as_ref().map_or(0, |p| p.file().size),
        blocked,
        plan,
    }
}

impl Plan {
    fn file(&self) -> &FileEntry {
        match self {
            Plan::Replace(f) | Plan::Setup(f) | Plan::Deb(f) => f,
        }
    }
}

/// Tried rather than reasoned about: a program under Program Files needs
/// elevation, and finding out after the download would be rude.
fn folder_writable() -> bool {
    let Some(dir) = exe().and_then(Path::parent) else {
        return false;
    };
    let probe = dir.join(".uaham-write-test");
    let ok = std::fs::File::create(&probe).is_ok();
    let _ = std::fs::remove_file(probe);
    ok
}

fn find_in_path(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|d| d.join(name))
        .find(|p| p.is_file())
}

/// The «Update» button. Returns what to start once this program has let its
/// ports go, or `None` if it failed — and then says why.
pub async fn install(shared: &Arc<Shared>) -> Option<Command> {
    let Status::Available(available) = shared.state().update.clone() else {
        return None;
    };
    let (Some(plan), None) = (available.plan.clone(), available.blocked.clone()) else {
        return None;
    };
    let version = available.version.clone();
    shared_update(shared, |s| {
        *s = Status::Downloading {
            version: version.clone(),
            done: 0,
            total: available.size,
        }
    });

    let progress = {
        let shared = shared.clone();
        let version = version.clone();
        move |done: u64, total: u64| {
            shared_update(&shared, |s| {
                *s = Status::Downloading {
                    version: version.clone(),
                    done,
                    total,
                }
            });
        }
    };
    let result = tokio::task::spawn_blocking(move || {
        let staged = download(plan.file(), progress)?;
        Ok::<_, String>((plan, staged))
    })
    .await
    .map_err(|e| e.to_string())
    .and_then(|r| r);

    let (plan, staged) = match result {
        Ok(ok) => ok,
        Err(e) => {
            shared_update(shared, |s| *s = Status::Failed(e));
            return None;
        }
    };
    shared_update(shared, |s| *s = Status::Installing { version });
    match tokio::task::spawn_blocking(move || put_in_place(&plan, &staged))
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r)
    {
        Ok(command) => Some(command),
        Err(e) => {
            shared_update(shared, |s| *s = Status::Failed(e));
            None
        }
    }
}

/// Downloads and checks one file; returns where it was put.
fn download(entry: &FileEntry, progress: impl Fn(u64, u64)) -> Result<PathBuf, String> {
    let staged = match entry.kind.as_str() {
        // Installers go where installers go; the program itself beside the one
        // it replaces, so the swap is a rename within one disk.
        "setup" | "deb" => std::env::temp_dir().join(&entry.file),
        _ => exe()
            .map(|e| e.with_extension("new"))
            .ok_or("невідомий шлях до програми")?,
    };
    let url = format!("{}/api/v1/bridge/download/{}", base(), entry.file);
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(600)))
        .user_agent(format!("uaham-bridge/{}", crate::engine::VERSION))
        .build()
        .into();
    let response = agent.get(&url).call().map_err(|e| e.to_string())?;
    let mut body = response.into_body().into_reader().take(entry.size + 1);
    let mut out = std::fs::File::create(&staged).map_err(|e| e.to_string())?;
    let mut digest = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut done = 0u64;
    let mut reported = 0u64;
    let result = loop {
        match body.read(&mut buf) {
            Ok(0) => break Ok(()),
            Ok(n) => {
                digest.update(&buf[..n]);
                if let Err(e) = out.write_all(&buf[..n]) {
                    break Err(e.to_string());
                }
                done += n as u64;
                if done - reported >= 256 * 1024 {
                    reported = done;
                    progress(done, entry.size);
                }
            }
            Err(e) => break Err(e.to_string()),
        }
    };
    drop(out);
    let verdict = result.and_then(|()| {
        if done != entry.size {
            return Err(format!("розмір {done} замість {}", entry.size));
        }
        if !hex::encode(digest.finalize()).eq_ignore_ascii_case(&entry.sha256) {
            return Err("контрольна сума не збіглася".to_string());
        }
        Ok(())
    });
    if let Err(e) = verdict {
        let _ = std::fs::remove_file(&staged);
        return Err(e);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755));
    }
    Ok(staged)
}

fn put_in_place(plan: &Plan, staged: &Path) -> Result<Command, String> {
    let exe = exe().ok_or("невідомий шлях до програми")?;
    let args: Vec<String> = std::env::args().skip(1).collect();
    match plan {
        Plan::Replace(_) => {
            // A running program cannot be overwritten on Windows, but it can be
            // renamed: the old one steps aside and the new one removes it.
            let old = exe.with_extension("old");
            let _ = std::fs::remove_file(&old);
            std::fs::rename(exe, &old).map_err(|e| e.to_string())?;
            if let Err(e) = std::fs::rename(staged, exe) {
                // Never leave the operator without a bridge.
                let _ = std::fs::rename(&old, exe);
                return Err(e.to_string());
            }
            // The application is signed as a whole, and a program swapped
            // inside it breaks that seal: sign it again, as CI signed it.
            #[cfg(target_os = "macos")]
            if let Some(bundle) = exe
                .ancestors()
                .find(|p| p.extension().is_some_and(|e| e == "app"))
            {
                let _ = Command::new("/usr/bin/codesign")
                    .args(["--force", "--deep", "--sign", "-"])
                    .arg(bundle)
                    .status();
            }
            let mut command = Command::new(exe);
            command.args(args);
            Ok(command)
        }
        Plan::Setup(_) => {
            let mut command = Command::new(staged);
            command.args([
                "/SILENT",
                "/SUPPRESSMSGBOXES",
                "/NORESTART",
                "/SP-",
                "/RELAUNCH=1",
            ]);
            Ok(command)
        }
        Plan::Deb(_) => {
            let status = Command::new("pkexec")
                .args(["dpkg", "-i"])
                .arg(staged)
                .status()
                .map_err(|e| e.to_string())?;
            let _ = std::fs::remove_file(staged);
            if !status.success() {
                return Err(format!("dpkg: {status}"));
            }
            let mut command = Command::new(exe);
            command.args(args);
            Ok(command)
        }
    }
}

/// Removes the program the last update replaced. Windows lets it go only once
/// it has stopped running, which is now.
pub fn cleanup_previous() {
    if let Some(exe) = exe() {
        let _ = std::fs::remove_file(exe.with_extension("old"));
        let _ = std::fs::remove_file(exe.with_extension("new"));
        // The Go bridge 1.6 that installed this one named its copy so.
        let mut go_old = exe.as_os_str().to_owned();
        go_old.push(".old");
        let _ = std::fs::remove_file(go_old);
    }
}

/// Whether `candidate` is a newer dotted version than `current`. Anything
/// unreadable is not newer: a broken manifest must not replace a working program.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (parse_version(candidate), parse_version(current)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

fn parse_version(s: &str) -> Option<[u32; 3]> {
    let s = s.trim().trim_start_matches('v');
    let mut out = [0u32; 3];
    let parts: Vec<&str> = s.splitn(4, '.').collect();
    if parts.len() < 2 {
        return None;
    }
    for (i, part) in parts.iter().take(3).enumerate() {
        // "2.1.0-rc1": the number in front; a candidate is not newer than its release.
        let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
        out[i] = digits.parse().ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions_as_numbers() {
        assert!(is_newer("2.0.0", "1.6.0"));
        assert!(is_newer("2.10.0", "2.9.1"));
        assert!(!is_newer("2.0.0", "2.0.0"));
        assert!(!is_newer("1.6.0", "2.0.0"));
        assert!(!is_newer("2.1.0-rc1", "2.1.0"));
        assert!(!is_newer("garbage", "2.0.0"));
        assert!(is_newer("v2.0.1", "2.0.0"));
    }

    #[test]
    fn reads_the_manifest_the_platform_serves() {
        let raw = r#"{"version":"2.0.0","builtAt":"2026-12-04T15:00:00Z",
            "files":[{"file":"uaham-bridge_linux_amd64","os":"linux","arch":"amd64","label":"Linux","size":10,"sha256":"ab"}],
            "installers":[{"file":"uaham-bridge-windows-x64-setup.exe","os":"windows","arch":"amd64","kind":"setup","label":"Windows","size":20,"sha256":"cd"}],
            "notes":{"uk":"Що нового","en":"What's new"}}"#;
        let manifest: Manifest = serde_json::from_str(raw).unwrap();
        assert_eq!(manifest.files[0].os, "linux");
        assert_eq!(manifest.installers[0].kind, "setup");
        assert_eq!(manifest.notes.uk, "Що нового");
        let old: Manifest = serde_json::from_str(r#"{"version":"1.6.0","files":[]}"#).unwrap();
        assert!(
            old.installers.is_empty(),
            "the 1.x manifest has no installers and still reads"
        );
    }
}
