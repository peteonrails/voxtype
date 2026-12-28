//! `voxtype setup browser-extension`: connect the voxtype browser extension
//! to voxtype.
//!
//! The extension reports who the Zoom or Google Meet web client shows as
//! talking. Chromium-family browsers hand those reports to a native
//! messaging host, a program named in a small JSON manifest in the
//! browser's profile directory. This writes that manifest for each browser
//! (per user, nothing system-wide), pointing at a two-line wrapper that
//! runs `voxtype meeting speaker-host`, since a manifest's `path` cannot
//! carry arguments. Packages can ship the wrapper at [`PACKAGED_HOST`].

use crate::meeting::speaker_names::host::HOST_NAME;
use serde_json::json;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// The extension's ID when loaded unpacked: its manifest carries a public
/// key, so the ID is the same on every machine.
pub const DEV_EXTENSION_ID: &str = "objooogogofibigdcmeonejabaiahmoo";

/// The extension's ID in the Chrome Web Store, which assigns it on first
/// publication. Empty until then; manifests allow it as soon as it is set.
pub const STORE_EXTENSION_ID: &str = "";

/// Where packages install the host wrapper.
pub const PACKAGED_HOST: &str = "/usr/lib/voxtype/meeting-speaker-host";

/// Where packages install the unpacked extension.
pub const PACKAGED_EXTENSION_DIR: &str = "/usr/share/voxtype/browser-extension";

/// A Chromium-family browser and its profile directory under
/// `$XDG_CONFIG_HOME`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Browser {
    pub id: &'static str,
    pub name: &'static str,
    profile_dir: &'static str,
}

/// Every browser this sets up, by the `--browser` name.
pub const BROWSERS: &[Browser] = &[
    Browser {
        id: "chrome",
        name: "Google Chrome",
        profile_dir: "google-chrome",
    },
    Browser {
        id: "chromium",
        name: "Chromium",
        profile_dir: "chromium",
    },
    Browser {
        id: "brave",
        name: "Brave",
        profile_dir: "BraveSoftware/Brave-Browser",
    },
    Browser {
        id: "edge",
        name: "Microsoft Edge",
        profile_dir: "microsoft-edge",
    },
    Browser {
        id: "vivaldi",
        name: "Vivaldi",
        profile_dir: "vivaldi",
    },
];

/// Where things go, so tests run against a temporary home.
#[derive(Debug, Clone)]
pub struct Env {
    pub config_home: PathBuf,
    pub data_dir: PathBuf,
    pub packaged_host: PathBuf,
    /// The command the wrapper runs
    pub voxtype: PathBuf,
    pub events_path: PathBuf,
}

impl Env {
    pub fn from_system(events_path: PathBuf) -> Self {
        let config_home = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .unwrap_or_else(|| PathBuf::from(".config"));
        Self {
            config_home,
            data_dir: crate::config::Config::data_dir(),
            packaged_host: packaged_host(),
            voxtype: voxtype_command(),
            events_path,
        }
    }

    fn manifest_path(&self, browser: &Browser) -> PathBuf {
        self.config_home
            .join(browser.profile_dir)
            .join("NativeMessagingHosts")
            .join(format!("{HOST_NAME}.json"))
    }

    fn has_profile(&self, browser: &Browser) -> bool {
        self.config_home.join(browser.profile_dir).is_dir()
    }

    fn user_host(&self) -> PathBuf {
        self.data_dir.join("meeting-speaker-host")
    }

    /// The host the manifests name: the packaged wrapper when there is one.
    fn host_path(&self) -> PathBuf {
        if is_executable(&self.packaged_host) {
            self.packaged_host.clone()
        } else {
            self.user_host()
        }
    }
}

/// The wrapper a package installed: at [`PACKAGED_HOST`], else under the
/// running binary's prefix, as a Nix profile (`<prefix>/bin/voxtype` and
/// `<prefix>/lib/voxtype/`) or a `/usr/local/lib/voxtype` install lays it
/// out. [`PACKAGED_HOST`] when there is none, which `host_path` then skips.
fn packaged_host() -> PathBuf {
    let packaged = PathBuf::from(PACKAGED_HOST);
    if is_executable(&packaged) {
        return packaged;
    }
    let exe = std::env::current_exe().ok();
    let dir = exe.as_deref().and_then(Path::parent);
    let beside = dir.map(|d| d.join("meeting-speaker-host"));
    let prefix = dir
        .and_then(Path::parent)
        .map(|p| p.join("lib/voxtype/meeting-speaker-host"));
    [beside, prefix]
        .into_iter()
        .flatten()
        .find(|p| is_executable(p))
        .unwrap_or(packaged)
}

/// The voxtype the wrapper should run: the one on `PATH`, which survives
/// upgrades that move the real binary, else this one.
fn voxtype_command() -> PathBuf {
    std::env::var_os("PATH")
        .into_iter()
        .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .map(|dir| dir.join("voxtype"))
        .find(|p| p.is_absolute() && is_executable(p))
        .or_else(|| std::env::current_exe().ok())
        .unwrap_or_else(|| PathBuf::from("/usr/bin/voxtype"))
}

fn is_executable(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// The extension IDs a manifest lets connect: the unpacked build always,
/// and the store's once it is known. An empty or malformed ID would make
/// Chromium reject the whole manifest, so a placeholder is never written.
pub fn allowed_origins() -> Vec<String> {
    [STORE_EXTENSION_ID, DEV_EXTENSION_ID]
        .iter()
        .filter(|id| id.len() == 32 && id.chars().all(|c| ('a'..='p').contains(&c)))
        .map(|id| format!("chrome-extension://{id}/"))
        .collect()
}

/// The native messaging host manifest naming `host`.
pub fn manifest(host: &Path) -> serde_json::Value {
    json!({
        "name": HOST_NAME,
        "description": "Voxtype meeting speaker events",
        "path": host.display().to_string(),
        "type": "stdio",
        "allowed_origins": allowed_origins(),
    })
}

fn wrapper_script(voxtype: &Path) -> String {
    let quoted = format!("'{}'", voxtype.display().to_string().replace('\'', r"'\''"));
    format!(
        "#!/bin/sh\n\
         # Written by `voxtype setup browser-extension`. The browser starts this\n\
         # when the voxtype extension connects; a host manifest cannot pass\n\
         # arguments, so it adds them here.\n\
         exec {quoted} meeting speaker-host \"$@\"\n"
    )
}

/// The browsers `--browser` picks; without it, those with a profile.
fn chosen<'a>(env: &Env, browser: Option<&str>) -> Vec<&'a Browser> {
    match browser {
        Some("all") => BROWSERS.iter().collect(),
        Some(id) => BROWSERS.iter().filter(|b| b.id == id).collect(),
        None => BROWSERS.iter().filter(|b| env.has_profile(b)).collect(),
    }
}

/// How one browser is set up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrowserState {
    /// No profile directory: not installed, or never started
    NoProfile,
    /// Installed, no manifest
    NotSetUp,
    /// A manifest voxtype can use
    Ready,
    /// A manifest that is broken or names a host that is gone
    Broken(String),
}

fn state(env: &Env, browser: &Browser) -> BrowserState {
    let path = env.manifest_path(browser);
    let Ok(text) = std::fs::read_to_string(&path) else {
        return if env.has_profile(browser) {
            BrowserState::NotSetUp
        } else {
            BrowserState::NoProfile
        };
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
        return BrowserState::Broken(format!("{} is not valid JSON", path.display()));
    };
    let host = value["path"].as_str().unwrap_or_default();
    if !is_executable(Path::new(host)) {
        return BrowserState::Broken(format!("the host {host:?} is missing or not executable"));
    }
    let dev = format!("chrome-extension://{DEV_EXTENSION_ID}/");
    let origins = value["allowed_origins"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if !allowed_origins()
        .iter()
        .all(|o| origins.iter().any(|v| v.as_str() == Some(o)))
        || !origins.iter().any(|v| v.as_str() == Some(&dev))
    {
        return BrowserState::Broken("it does not allow the voxtype extension".to_string());
    }
    BrowserState::Ready
}

/// Write the wrapper (unless packaged) and a manifest for each chosen
/// browser. Returns the manifests written.
pub fn install(env: &Env, browser: Option<&str>) -> std::io::Result<Vec<PathBuf>> {
    let browsers = chosen(env, browser);
    if browsers.is_empty() {
        return Ok(Vec::new());
    }
    let host = env.host_path();
    if host == env.user_host() {
        std::fs::create_dir_all(&env.data_dir)?;
        std::fs::write(&host, wrapper_script(&env.voxtype))?;
        std::fs::set_permissions(&host, std::fs::Permissions::from_mode(0o755))?;
    }
    let body = serde_json::to_string_pretty(&manifest(&host))? + "\n";
    let mut written = Vec::new();
    for b in browsers {
        let path = env.manifest_path(b);
        std::fs::create_dir_all(path.parent().expect("has a parent"))?;
        std::fs::write(&path, &body)?;
        written.push(path);
    }
    Ok(written)
}

/// Remove the manifests for the chosen browsers (all of them without
/// `--browser`), and the wrapper once no manifest is left. Returns what was
/// removed.
pub fn uninstall(env: &Env, browser: Option<&str>) -> std::io::Result<Vec<PathBuf>> {
    let browsers: Vec<&Browser> = match browser {
        None => BROWSERS.iter().collect(),
        Some(_) => chosen(env, browser),
    };
    let mut removed = Vec::new();
    for b in browsers {
        let path = env.manifest_path(b);
        if path.exists() {
            std::fs::remove_file(&path)?;
            removed.push(path);
        }
    }
    let any_left = BROWSERS.iter().any(|b| env.manifest_path(b).exists());
    if !any_left && env.user_host().exists() {
        std::fs::remove_file(env.user_host())?;
        removed.push(env.user_host());
    }
    Ok(removed)
}

/// Where to get the extension itself.
pub fn extension_hint() -> String {
    if !STORE_EXTENSION_ID.is_empty() {
        return format!(
            "Install the voxtype extension from the Chrome Web Store:\n  \
             https://chromewebstore.google.com/detail/{STORE_EXTENSION_ID}"
        );
    }
    let folder = if Path::new(PACKAGED_EXTENSION_DIR).is_dir() {
        PACKAGED_EXTENSION_DIR.to_string()
    } else {
        "the browser-extension/extension folder of the voxtype source".to_string()
    };
    format!(
        "The voxtype extension is not in the Chrome Web Store yet. To load it:\n  \
         open chrome://extensions (brave://extensions, edge://extensions),\n  \
         turn on Developer mode, choose Load unpacked and pick {folder}"
    )
}

fn status_json(env: &Env) -> serde_json::Value {
    let browsers: Vec<serde_json::Value> = BROWSERS
        .iter()
        .map(|b| {
            let (state, problem) = match state(env, b) {
                BrowserState::NoProfile => ("no-profile", None),
                BrowserState::NotSetUp => ("not-set-up", None),
                BrowserState::Ready => ("ready", None),
                BrowserState::Broken(why) => ("broken", Some(why)),
            };
            json!({
                "browser": b.id,
                "name": b.name,
                "state": state,
                "problem": problem,
                "manifest": env.manifest_path(b),
            })
        })
        .collect();
    let events = std::fs::metadata(&env.events_path).ok().map(|m| {
        json!({
            "bytes": m.len(),
            "modified": m.modified().ok().map(|t| chrono::DateTime::<chrono::Utc>::from(t).to_rfc3339()),
        })
    });
    json!({
        "host_name": HOST_NAME,
        "host": env.host_path(),
        "allowed_origins": allowed_origins(),
        "events_path": env.events_path,
        "events_file": events,
        "browsers": browsers,
    })
}

fn print_status(env: &Env) {
    println!("Browser extension for meeting speaker names\n");
    for b in BROWSERS {
        let line = match state(env, b) {
            BrowserState::NoProfile => "not found".to_string(),
            BrowserState::NotSetUp => {
                "not set up (run: voxtype setup browser-extension)".to_string()
            }
            BrowserState::Ready => "ready".to_string(),
            BrowserState::Broken(why) => {
                format!("broken: {why} (run: voxtype setup browser-extension)")
            }
        };
        println!("  {:<15} {}", b.name, line);
    }
    println!();
    println!("Host:    {}", env.host_path().display());
    match std::fs::metadata(&env.events_path) {
        Ok(m) => {
            let ago = m
                .modified()
                .ok()
                .and_then(|t| t.elapsed().ok())
                .map(|d| format!(", last written {}s ago", d.as_secs()))
                .unwrap_or_default();
            println!("Events:  {}{}", env.events_path.display(), ago);
        }
        Err(_) => println!(
            "Events:  {} (nothing yet: the extension has not connected since login)",
            env.events_path.display()
        ),
    }
    println!();
    println!("{}", extension_hint());
}

/// What `voxtype setup browser-extension` was asked to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Install,
    Status,
    Uninstall,
}

pub fn run(
    action: Action,
    browser: Option<&str>,
    json: bool,
    events_path: PathBuf,
) -> anyhow::Result<()> {
    let env = Env::from_system(events_path);
    match action {
        Action::Status if json => {
            println!("{}", serde_json::to_string_pretty(&status_json(&env))?);
        }
        Action::Status => print_status(&env),
        Action::Install => {
            let written = install(&env, browser)?;
            if written.is_empty() {
                anyhow::bail!(
                    "No Chromium-family browser profile found under {}.\n  \
                     Start the browser once, or name it: voxtype setup browser-extension --browser chrome",
                    env.config_home.display()
                );
            }
            for path in &written {
                println!("Wrote {}", path.display());
            }
            println!("Host:  {}", env.host_path().display());
            println!();
            println!("{}", extension_hint());
            println!();
            println!(
                "Then join a call in the browser and start a meeting: `voxtype meeting status`\n\
                 shows whether speaker events are arriving. Restart the browser if it was open."
            );
        }
        Action::Uninstall => {
            let removed = uninstall(&env, browser)?;
            if removed.is_empty() {
                println!("Nothing to remove.");
            }
            for path in removed {
                println!("Removed {}", path.display());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(dir: &Path) -> Env {
        let voxtype = dir.join("bin").join("voxtype");
        std::fs::create_dir_all(voxtype.parent().unwrap()).unwrap();
        std::fs::write(&voxtype, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&voxtype, std::fs::Permissions::from_mode(0o755)).unwrap();
        Env {
            config_home: dir.join("config"),
            data_dir: dir.join("data").join("voxtype"),
            packaged_host: dir.join("usr-lib").join("meeting-speaker-host"),
            voxtype,
            events_path: dir.join("run").join("meeting-speakers.ndjson"),
        }
    }

    #[test]
    fn manifests_go_where_each_browser_looks() {
        let dir = tempfile::tempdir().unwrap();
        let e = env(dir.path());
        let paths: Vec<String> = BROWSERS
            .iter()
            .map(|b| {
                e.manifest_path(b)
                    .strip_prefix(&e.config_home)
                    .unwrap()
                    .display()
                    .to_string()
            })
            .collect();
        assert_eq!(
            paths,
            [
                "google-chrome/NativeMessagingHosts/io.voxtype.meeting_speaker.json",
                "chromium/NativeMessagingHosts/io.voxtype.meeting_speaker.json",
                "BraveSoftware/Brave-Browser/NativeMessagingHosts/io.voxtype.meeting_speaker.json",
                "microsoft-edge/NativeMessagingHosts/io.voxtype.meeting_speaker.json",
                "vivaldi/NativeMessagingHosts/io.voxtype.meeting_speaker.json",
            ]
        );
    }

    #[test]
    fn install_writes_a_wrapper_and_manifests_for_browsers_that_exist() {
        let dir = tempfile::tempdir().unwrap();
        let e = env(dir.path());
        std::fs::create_dir_all(e.config_home.join("chromium")).unwrap();
        std::fs::create_dir_all(e.config_home.join("BraveSoftware/Brave-Browser")).unwrap();
        let written = install(&e, None).unwrap();
        assert_eq!(written.len(), 2);

        let host = e.user_host();
        let script = std::fs::read_to_string(&host).unwrap();
        assert!(script.starts_with("#!/bin/sh\n"));
        assert!(script.contains(&format!(
            "exec '{}' meeting speaker-host \"$@\"",
            e.voxtype.display()
        )));
        assert!(is_executable(&host));

        let m: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&written[0]).unwrap()).unwrap();
        assert_eq!(m["name"], "io.voxtype.meeting_speaker");
        assert_eq!(m["type"], "stdio");
        assert_eq!(m["path"], host.display().to_string());
        assert!(m["allowed_origins"].as_array().unwrap().contains(&json!(
            "chrome-extension://objooogogofibigdcmeonejabaiahmoo/"
        )));

        let chromium = BROWSERS.iter().find(|b| b.id == "chromium").unwrap();
        let chrome = BROWSERS.iter().find(|b| b.id == "chrome").unwrap();
        assert_eq!(state(&e, chromium), BrowserState::Ready);
        assert_eq!(state(&e, chrome), BrowserState::NoProfile);
        let status = status_json(&e);
        assert_eq!(status["browsers"][1]["state"], "ready");
        assert_eq!(status["browsers"][0]["state"], "no-profile");
    }

    #[test]
    fn one_browser_can_be_named_and_nothing_is_written_without_one() {
        let dir = tempfile::tempdir().unwrap();
        let e = env(dir.path());
        assert!(install(&e, None).unwrap().is_empty());
        assert!(!e.user_host().exists());
        let written = install(&e, Some("edge")).unwrap();
        assert_eq!(written, vec![e.manifest_path(&BROWSERS[3])]);
        assert_eq!(install(&e, Some("all")).unwrap().len(), BROWSERS.len());
    }

    #[test]
    fn a_packaged_host_is_used_instead_of_a_wrapper() {
        let dir = tempfile::tempdir().unwrap();
        let e = env(dir.path());
        std::fs::create_dir_all(e.packaged_host.parent().unwrap()).unwrap();
        std::fs::write(&e.packaged_host, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&e.packaged_host, std::fs::Permissions::from_mode(0o755)).unwrap();
        let written = install(&e, Some("chrome")).unwrap();
        let m: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&written[0]).unwrap()).unwrap();
        assert_eq!(m["path"], e.packaged_host.display().to_string());
        assert!(!e.user_host().exists());
    }

    #[test]
    fn a_manifest_whose_host_is_gone_is_broken() {
        let dir = tempfile::tempdir().unwrap();
        let e = env(dir.path());
        install(&e, Some("chrome")).unwrap();
        std::fs::remove_file(e.user_host()).unwrap();
        assert!(matches!(state(&e, &BROWSERS[0]), BrowserState::Broken(_)));
    }

    #[test]
    fn uninstall_removes_manifests_then_the_wrapper() {
        let dir = tempfile::tempdir().unwrap();
        let e = env(dir.path());
        install(&e, Some("chrome")).unwrap();
        install(&e, Some("brave")).unwrap();
        uninstall(&e, Some("chrome")).unwrap();
        assert!(e.user_host().exists(), "brave still uses it");
        let removed = uninstall(&e, None).unwrap();
        assert!(removed.contains(&e.user_host()));
        assert!(BROWSERS.iter().all(|b| !e.manifest_path(b).exists()));
        assert!(uninstall(&e, None).unwrap().is_empty());
    }

    #[test]
    fn only_well_formed_ids_are_allowed() {
        let origins = allowed_origins();
        assert!(origins.contains(&format!("chrome-extension://{DEV_EXTENSION_ID}/")));
        // The store ID is a placeholder until the listing exists.
        assert_eq!(origins.len(), 1 + (!STORE_EXTENSION_ID.is_empty()) as usize);
    }

    #[test]
    fn the_wrapper_quotes_its_path() {
        let s = wrapper_script(Path::new("/opt/it's here/voxtype"));
        assert!(s.contains(r"exec '/opt/it'\''s here/voxtype' meeting speaker-host"));
    }

    /// The wrapper packages ship runs `<prefix>/bin/voxtype` with the
    /// browser's arguments after `meeting speaker-host`.
    #[test]
    fn the_packaged_wrapper_runs_voxtype_under_its_prefix() {
        let dir = tempfile::tempdir().unwrap();
        let prefix = dir.path().join("usr");
        let lib = prefix.join("lib/voxtype");
        let bin = prefix.join("bin");
        std::fs::create_dir_all(&lib).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        let host = lib.join("meeting-speaker-host");
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("packaging/scripts/meeting-speaker-host"),
            &host,
        )
        .unwrap();
        let fake = bin.join("voxtype");
        std::fs::write(&fake, "#!/bin/sh\nprintf '%s|' \"$@\"\n").unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(
            is_executable(&host),
            "the in-repo wrapper must be executable"
        );
        let out = std::process::Command::new(&host)
            .arg("chrome-extension://objooogogofibigdcmeonejabaiahmoo/")
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            "meeting|speaker-host|chrome-extension://objooogogofibigdcmeonejabaiahmoo/|"
        );
    }

    #[test]
    fn the_default_events_path_is_in_the_runtime_dir() {
        use crate::meeting::speaker_names::feed;
        assert_eq!(
            feed::default_path(),
            crate::config::Config::runtime_dir().join("meeting-speakers.ndjson")
        );
    }
}
