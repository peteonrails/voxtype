//! `voxtype cloud`: the free tier, credentials and usage.

use std::io::{BufRead, IsTerminal, Write};
use std::path::PathBuf;

use voxtype::cloud::{self, device, store, CloudError, Session};
use voxtype::config::{self, Config};
use voxtype::CloudAction;

pub(crate) async fn run(
    action: CloudAction,
    config: &Config,
    config_override: Option<PathBuf>,
) -> anyhow::Result<()> {
    let cloud_config = config.voxtype_cloud.clone().unwrap_or_default();
    match action {
        CloudAction::Trial {
            yes,
            bridge,
            no_activate,
            json,
        } => {
            if !yes && !consent()? {
                println!("No trial started; nothing was sent.");
                return Ok(());
            }
            let started =
                tokio::task::spawn_blocking(move || cloud::start_trial(&cloud_config)).await?;
            let started = match started {
                Ok(started) => started,
                Err(e) => return fail(json, &e),
            };
            let activated = if no_activate {
                None
            } else {
                let path = super::config_set::resolve_config_path_for_write(config_override)?;
                if bridge {
                    voxtype::config_set::set_key(path, "voxtype-cloud.bridge", "true")?;
                    Some("bridge")
                } else {
                    voxtype::config_set::set_key(path, "engine", "voxtype-cloud")?;
                    Some("engine")
                }
            };
            if json {
                println!(
                    "{}",
                    serde_json::json!({
                        "ok": true,
                        "trial": started,
                        "activated": activated,
                        "restart_required": activated.is_some(),
                    })
                );
            } else {
                print_started(&started, activated);
            }
        }
        CloudAction::Status { online, json } => {
            let report = tokio::task::spawn_blocking(move || status(&cloud_config, online)).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                print_status(&report);
            }
        }
        CloudAction::DeviceId { json } => match device::device_id() {
            Ok(id) if json => println!(
                "{}",
                serde_json::json!({
                    "device_id": id,
                    "short": device::short(&id),
                    "disclosure": cloud::DEVICE_ID_DISCLOSURE,
                })
            ),
            Ok(id) => {
                println!("{id}\n");
                println!("{}", textwrap(cloud::DEVICE_ID_DISCLOSURE));
            }
            Err(e) => anyhow::bail!(e),
        },
        CloudAction::Plans { json } => {
            if json {
                println!("{}", serde_json::to_string_pretty(&plans_json())?);
            } else {
                print_plans();
            }
        }
    }
    Ok(())
}

fn plans_json() -> serde_json::Value {
    serde_json::json!({
        "plans": cloud::CLOUD_PLANS,
        "key_configuration": {
            "command": "voxtype keys set voxtype-cloud",
            "env_var": "VOXTYPE_CLOUD_LICENSE_KEY",
            "config_key": "voxtype-cloud.license_key_file",
            "default_file": "~/.config/voxtype/keys/voxtype-cloud",
        }
    })
}

fn print_plans() {
    println!("Voxtype Cloud Plans\n");
    for plan in cloud::CLOUD_PLANS {
        println!("  {:<22} {}", plan.name, plan.availability.label());
        println!("    {}", plan.summary);
    }
    println!();
    println!("License key configuration (early testers and paid tiers):");
    println!("  voxtype keys set voxtype-cloud          Save key to ~/.config/voxtype/keys/voxtype-cloud (0600)");
    println!("  VOXTYPE_CLOUD_LICENSE_KEY=...           Set via environment variable");
    println!("  [voxtype-cloud] license_key_file = ...  Point to a custom mode-0600 key file");
}

fn consent() -> anyhow::Result<bool> {
    let device = device::device_id()?;
    println!("{}\n", textwrap(cloud::DEVICE_ID_DISCLOSURE));
    println!(
        "This computer's device ID begins {}.",
        device::short(&device)
    );
    println!("Audio you dictate through the cloud is sent to Voxtype Cloud for transcription.");
    println!("Voxtype Cloud keeps no recordings and no transcripts.\n");
    if !std::io::stdin().is_terminal() {
        anyhow::bail!(
            "Not a terminal: pass --yes once the notice above has been shown to the user"
        );
    }
    print!("Start the free tier? [y/N] ");
    std::io::stdout().flush()?;
    let mut answer = String::new();
    std::io::stdin().lock().read_line(&mut answer)?;
    Ok(matches!(answer.trim(), "y" | "Y" | "yes" | "Yes"))
}

fn fail(json: bool, error: &CloudError) -> anyhow::Result<()> {
    if json {
        println!(
            "{}",
            serde_json::json!({ "ok": false, "error": error.to_string() })
        );
        std::process::exit(1);
    }
    anyhow::bail!("{error}")
}

fn print_started(started: &cloud::TrialStarted, activated: Option<&str>) {
    if started.registered {
        println!(
            "Voxtype Cloud trial started on this computer (device {}).",
            started.device
        );
    } else {
        println!("This computer already has a working Voxtype Cloud key.");
    }
    println!("License key: {}", started.key_location);
    println!("Model: {}", started.model);
    if let Some(seconds) = started.monthly_audio_seconds {
        println!(
            "Free tier: {} minutes of audio a month, meetings included",
            (seconds / 60.0).round()
        );
    }
    match activated {
        Some("bridge") => println!(
            "Dictation goes to the cloud only while your local model downloads ([voxtype-cloud] bridge = true)."
        ),
        Some(_) => println!("Dictation now uses Voxtype Cloud (engine = \"voxtype-cloud\")."),
        None => println!("Config unchanged."),
    }
    if activated.is_some() {
        println!("Restart the daemon to apply: systemctl --user restart voxtype");
    }
}

/// `voxtype cloud status --json`. Flat on purpose: a settings surface reads
/// each field without unwrapping results. Every `*_error` is `null` when its
/// value is there.
#[derive(serde::Serialize)]
struct StatusReport {
    endpoint: String,
    /// The full device ID; `null` when no machine ID could be read.
    device_id: Option<String>,
    device_error: Option<String>,
    /// Where the license key comes from, for display ("default key file
    /// ~/.config/voxtype/keys/voxtype-cloud", "environment variable ...");
    /// `null` without a usable key.
    license_key_source: Option<String>,
    license_key_error: Option<String>,
    /// Unix seconds; `null` with no cached token for this key and device.
    token_expires_at: Option<u64>,
    /// Whether the cached token had not yet expired when status ran; `null`
    /// without one. An expired token is renewed on the next dictation.
    token_valid: Option<bool>,
    upload_format: String,
    ffmpeg: bool,
    bridge: bool,
    /// This month's usage, with `--online` only.
    usage: Option<cloud::Usage>,
    usage_error: Option<String>,
}

fn status(cloud_config: &config::VoxtypeCloudConfig, online: bool) -> StatusReport {
    let session = Session::new(cloud_config);
    let license = session
        .as_ref()
        .map_err(|e| e.to_string())
        .and_then(|s| s.license().map_err(|e| e.to_string()));
    let token_expires_at = match (&session, &license) {
        (Ok(s), Ok(key)) => store::token_cache_path()
            .and_then(|path| {
                store::load_token(
                    &path,
                    s.endpoint(),
                    s.device_id(),
                    &store::key_tag(key.expose()),
                )
            })
            .map(|t| t.expires_at),
        _ => None,
    };
    let usage = match (&session, online) {
        (Ok(s), true) => Some(s.usage().map_err(|e| e.to_string())),
        (Err(e), true) => Some(Err(e.to_string())),
        _ => None,
    };
    let device = device::device_id().map_err(|e| e.to_string());
    let (usage, usage_error) = match usage {
        Some(Ok(usage)) => (Some(usage), None),
        Some(Err(e)) => (None, Some(e)),
        None => (None, None),
    };
    StatusReport {
        endpoint: cloud_config.endpoint().to_string(),
        device_error: device.as_ref().err().cloned(),
        device_id: device.ok(),
        license_key_source: license.as_ref().ok().map(|key| key.source.to_string()),
        license_key_error: license.err(),
        token_expires_at,
        token_valid: token_expires_at.map(|at| at > unix_now()),
        upload_format: format!("{:?}", cloud_config.upload_format).to_lowercase(),
        ffmpeg: cloud::opus::find_ffmpeg().is_some(),
        bridge: cloud_config.bridge,
        usage,
        usage_error,
    }
}

fn print_status(report: &StatusReport) {
    println!("Endpoint:     {}", report.endpoint);
    match (&report.device_id, &report.device_error) {
        (Some(id), _) => println!(
            "Device ID:    {} (`voxtype cloud device-id` explains it)",
            device::short(id)
        ),
        (None, e) => println!("Device ID:    unavailable: {}", e.as_deref().unwrap_or("")),
    }
    match (&report.license_key_source, &report.license_key_error) {
        (Some(source), _) => println!("License key:  from {source}"),
        (None, e) => println!("License key:  {}", e.as_deref().unwrap_or("none")),
    }
    println!(
        "Token:        {}",
        token_summary(
            report.token_expires_at,
            report.license_key_source.is_some(),
            unix_now()
        )
    );
    let format = if report.upload_format == "opus" && !report.ffmpeg {
        "opus requested, ffmpeg missing: sending WAV".to_string()
    } else {
        report.upload_format.clone()
    };
    println!("Upload:       {format}");
    println!(
        "Bridge:       {}",
        if report.bridge {
            "on: the cloud is used while the local model downloads"
        } else {
            "off"
        }
    );
    match (&report.usage, &report.usage_error) {
        (Some(usage), _) => match usage.remaining_audio_seconds {
            Some(left) => println!(
                "This month:   {:.0} min used, {:.0} min left (resets {})",
                usage.audio_seconds_used / 60.0,
                left / 60.0,
                usage.resets_at
            ),
            None => println!(
                "This month:   {:.0} min used",
                usage.audio_seconds_used / 60.0
            ),
        },
        (None, Some(e)) => println!("This month:   {e}"),
        (None, None) => {}
    }
    println!(
        "Plans:        Free / Early Tester (available now), Cloud Pro & Enterprise (coming soon). Run `voxtype cloud plans`."
    );
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// What `cloud status` says about the cached token at `now`. A token from
/// before a suspend or a long idle stays in the cache past its expiry; it
/// is shown as expired, not valid, because the next dictation renews it.
/// Without a license key nothing can fetch one, so it does not promise to.
fn token_summary(expires_at: Option<u64>, has_key: bool, now: u64) -> String {
    let Some(at) = expires_at else {
        if !has_key {
            return "none cached".to_string();
        }
        return "none cached (one is fetched on the next dictation)".to_string();
    };
    let when = local_time(at, now);
    if at > now {
        format!("cached, valid until {when}")
    } else {
        format!("cached, expired at {when} (renewed on the next dictation)")
    }
}

/// `at` as a local time, with the date when it is not on the day of `now`.
fn local_time(at: u64, now: u64) -> String {
    let local = |secs: u64| {
        chrono::DateTime::from_timestamp(secs as i64, 0).map(|t| t.with_timezone(&chrono::Local))
    };
    match (local(at), local(now)) {
        (Some(t), Some(n)) if t.date_naive() == n.date_naive() => t.format("%H:%M").to_string(),
        (Some(t), _) => t.format("%Y-%m-%d %H:%M").to_string(),
        _ => at.to_string(),
    }
}

/// Wrap prose at 76 columns for the terminal.
fn textwrap(text: &str) -> String {
    let mut out = String::new();
    let mut line = 0;
    for word in text.split_whitespace() {
        if line > 0 && line + 1 + word.len() > 76 {
            out.push('\n');
            line = 0;
        } else if line > 0 {
            out.push(' ');
            line += 1;
        }
        out.push_str(word);
        line += word.len();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_800_000_000;

    #[test]
    fn a_live_token_is_valid_until_its_expiry() {
        let line = token_summary(Some(NOW + 600), true, NOW);
        assert!(line.starts_with("cached, valid until "), "{line}");
    }

    #[test]
    fn an_expired_token_is_shown_as_expired() {
        for at in [NOW, NOW - 1, NOW - 3 * 86_400] {
            let line = token_summary(Some(at), true, NOW);
            assert!(line.starts_with("cached, expired at "), "{line}");
            assert!(!line.contains("valid"), "{line}");
        }
    }

    #[test]
    fn an_expiry_on_another_day_carries_its_date() {
        let line = token_summary(Some(NOW - 3 * 86_400), true, NOW);
        assert!(line.contains('-'), "expected a date in {line}");
    }

    #[test]
    fn no_token_says_one_is_fetched() {
        assert_eq!(
            token_summary(None, true, NOW),
            "none cached (one is fetched on the next dictation)"
        );
    }

    #[test]
    fn no_token_and_no_key_promises_nothing() {
        assert_eq!(token_summary(None, false, NOW), "none cached");
    }

    #[test]
    fn plans_json_includes_coming_soon_tiers_and_key_setup() {
        let doc = plans_json();
        let plans = doc["plans"].as_array().unwrap();
        assert_eq!(plans.len(), 3);
        assert_eq!(plans[0]["id"], "free");
        assert_eq!(plans[0]["availability"], "available");
        assert_eq!(plans[1]["id"], "pro");
        assert_eq!(plans[1]["availability"], "coming_soon");
        assert_eq!(plans[2]["id"], "enterprise");
        assert_eq!(plans[2]["availability"], "coming_soon");
        assert_eq!(
            doc["key_configuration"]["env_var"],
            "VOXTYPE_CLOUD_LICENSE_KEY"
        );
        assert_eq!(
            doc["key_configuration"]["config_key"],
            "voxtype-cloud.license_key_file"
        );
    }
}
