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
    }
    Ok(())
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

#[derive(serde::Serialize)]
struct StatusReport {
    endpoint: String,
    device: Result<String, String>,
    license_key: Result<String, String>,
    token_expires_at: Option<u64>,
    /// Whether the cached token had not yet expired when status ran; `null`
    /// without one. An expired token is renewed on the next dictation.
    token_valid: Option<bool>,
    upload_format: String,
    ffmpeg: bool,
    bridge: bool,
    usage: Option<Result<cloud::Usage, String>>,
}

fn status(cloud_config: &config::VoxtypeCloudConfig, online: bool) -> StatusReport {
    let session = Session::new(cloud_config);
    let license = session
        .as_ref()
        .map_err(|e| e.to_string())
        .and_then(|s| s.license().map_err(|e| e.to_string()));
    let token_expires_at = match (&session, &license) {
        (Ok(s), Ok(key)) => store::load_token(
            &store::token_cache_path(),
            s.endpoint(),
            s.device_id(),
            &store::key_tag(key.expose()),
        )
        .map(|t| t.expires_at),
        _ => None,
    };
    let usage = match (&session, online) {
        (Ok(s), true) => Some(s.usage().map_err(|e| e.to_string())),
        (Err(e), true) => Some(Err(e.to_string())),
        _ => None,
    };
    StatusReport {
        endpoint: cloud_config.endpoint().to_string(),
        device: device::device_id().map_err(|e| e.to_string()),
        license_key: license.map(|key| key.source.to_string()),
        token_expires_at,
        token_valid: token_expires_at.map(|at| at > unix_now()),
        upload_format: format!("{:?}", cloud_config.upload_format).to_lowercase(),
        ffmpeg: cloud::opus::find_ffmpeg().is_some(),
        bridge: cloud_config.bridge,
        usage,
    }
}

fn print_status(report: &StatusReport) {
    println!("Endpoint:     {}", report.endpoint);
    match &report.device {
        Ok(id) => println!(
            "Device ID:    {} (`voxtype cloud device-id` explains it)",
            device::short(id)
        ),
        Err(e) => println!("Device ID:    unavailable: {e}"),
    }
    match &report.license_key {
        Ok(source) => println!("License key:  from {source}"),
        Err(e) => println!("License key:  {e}"),
    }
    println!(
        "Token:        {}",
        token_summary(report.token_expires_at, unix_now())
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
    match &report.usage {
        Some(Ok(usage)) => match usage.remaining_audio_seconds {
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
        Some(Err(e)) => println!("This month:   {e}"),
        None => {}
    }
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
fn token_summary(expires_at: Option<u64>, now: u64) -> String {
    let Some(at) = expires_at else {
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
        let line = token_summary(Some(NOW + 600), NOW);
        assert!(line.starts_with("cached, valid until "), "{line}");
    }

    #[test]
    fn an_expired_token_is_shown_as_expired() {
        for at in [NOW, NOW - 1, NOW - 3 * 86_400] {
            let line = token_summary(Some(at), NOW);
            assert!(line.starts_with("cached, expired at "), "{line}");
            assert!(!line.contains("valid"), "{line}");
        }
    }

    #[test]
    fn an_expiry_on_another_day_carries_its_date() {
        let line = token_summary(Some(NOW - 3 * 86_400), NOW);
        assert!(line.contains('-'), "expected a date in {line}");
    }

    #[test]
    fn no_token_says_one_is_fetched() {
        assert_eq!(
            token_summary(None, NOW),
            "none cached (one is fetched on the next dictation)"
        );
    }
}
