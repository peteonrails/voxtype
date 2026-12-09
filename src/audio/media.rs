//! MPRIS media player control via direct D-Bus.
//!
//! Pauses playing players before recording starts and resumes only the
//! players we actually paused as soon as capture stops. The previous
//! implementation shelled out to `playerctl`, which had two failure modes
//! that hit real users:
//!
//!   * `playerctl -l` silently filters out some MPRIS-compliant players
//!     (e.g. `cliamp`) even when they expose a complete MPRIS interface
//!     on the bus, so voxtype never tried to pause them.
//!   * The resume path called `playerctl --player <stored-name> play`
//!     and ignored the exit code. If the player's bus name had gone
//!     away during the dictation window (Chromium's PID-suffixed names
//!     are particularly fragile), the resume silently no-opped and the
//!     user's music stayed paused. See Omarchy issue #6029.
//!
//! Talking D-Bus directly via zbus fixes both: we enumerate all owned
//! names matching `org.mpris.MediaPlayer2.*` ourselves and surface real
//! errors on resume.

/// PulseAudio/PipeWire stream volume captured before media ducking.
///
/// Only the Linux `imp` module reads these, but `Daemon` holds a
/// `Vec<DuckedMediaStream>` on every platform, so the type cannot be gated.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[derive(Debug, Clone)]
pub struct DuckedMediaStream {
    /// Sink-input index. Only valid while this one stream exists: a player
    /// that tears its stream down on pause comes back under a new index.
    index: u32,
    /// Per-channel volumes before ducking.
    volumes: Vec<String>,
    /// Per-channel volumes ducking set, so a stream that comes back from the
    /// same application can be recognised as still carrying the duck.
    ducked: Vec<String>,
    /// Which application the stream belongs to, stable across the streams
    /// it opens. Empty when the stream carries none of the properties.
    identity: Vec<(String, String)>,
    /// When a restore found the stream closed. The watch for its return
    /// gives up on it `RETURN_WATCH_TTL` later.
    gone_since: Option<tokio::time::Instant>,
}

#[cfg(target_os = "linux")]
mod imp {
    use super::DuckedMediaStream;
    use serde_json::Value;
    use std::collections::{HashMap, HashSet};
    use std::process::Stdio;
    use std::time::Duration;
    use tokio::io::{AsyncBufReadExt, BufReader};
    use tokio::process::Command;
    use tokio::sync::oneshot;
    use tokio::task::JoinHandle;
    use tokio::time::Instant;
    use tracing::{debug, warn};
    use zbus::{fdo::DBusProxy, Connection, Proxy};

    const MPRIS_PREFIX: &str = "org.mpris.MediaPlayer2.";
    const MPRIS_PATH: &str = "/org/mpris/MediaPlayer2";
    const MPRIS_IFACE: &str = "org.mpris.MediaPlayer2.Player";

    /// Pause all currently playing MPRIS media players.
    /// Returns the bus names of players that were paused so they can be resumed.
    /// Suffixes in `ignored` are matched against the part after the MPRIS prefix
    /// either exactly or as a `<entry>.<instance>` prefix (so `"chromium"`
    /// matches `chromium.instance1872063`).
    pub async fn pause_playing_players(ignored: &[String]) -> Vec<String> {
        let conn = match Connection::session().await {
            Ok(c) => c,
            Err(e) => {
                warn!("Failed to connect to session bus: {e}");
                return Vec::new();
            }
        };

        let players = match list_mpris_players(&conn, ignored).await {
            Ok(p) => p,
            Err(e) => {
                warn!("Failed to enumerate MPRIS players: {e}");
                return Vec::new();
            }
        };

        if players.is_empty() {
            debug!("No MPRIS players found");
            return Vec::new();
        }

        let mut paused = Vec::new();
        for bus_name in players {
            match player_status(&conn, &bus_name).await {
                Ok(status) if status == "Playing" => {
                    debug!(player = %bus_name, "Pausing media player");
                    match call_player(&conn, &bus_name, "Pause").await {
                        Ok(()) => paused.push(bus_name),
                        Err(e) => warn!(player = %bus_name, "Pause failed: {e}"),
                    }
                }
                Ok(status) => {
                    debug!(player = %bus_name, %status, "Skipping non-playing player")
                }
                Err(e) => debug!(player = %bus_name, "Status query failed: {e}"),
            }
        }

        if !paused.is_empty() {
            debug!("Paused {} media player(s)", paused.len());
        }
        paused
    }

    /// Resume previously-paused MPRIS media players.
    pub async fn resume_players(players: Vec<String>) {
        if players.is_empty() {
            return;
        }
        let conn = match Connection::session().await {
            Ok(c) => c,
            Err(e) => {
                warn!("Failed to connect to session bus for resume: {e}");
                return;
            }
        };

        let mut resumed = 0usize;
        for bus_name in &players {
            debug!(player = %bus_name, "Resuming media player");
            match call_player(&conn, bus_name, "Play").await {
                Ok(()) => resumed += 1,
                Err(e) => warn!(
                    player = %bus_name,
                    "Resume failed (player may have exited during dictation): {e}"
                ),
            }
        }

        debug!("Resumed {}/{} media player(s)", resumed, players.len());
    }

    /// Interval between ramp steps. Short enough to sound continuous, long
    /// enough to keep the number of `pactl` invocations per fade small.
    const FADE_STEP_MS: u64 = 20;

    /// Intermediate scaling factors for a fade, excluding the final target.
    ///
    /// The caller sets `to_percent` itself, which keeps the exact target and
    /// its error handling in a single place. Returns an empty vector when the
    /// fade is too short to produce a step, so `fade_ms = 0` means "instant".
    fn ramp_factors(from_percent: u8, to_percent: u8, fade_ms: u32) -> Vec<u8> {
        let steps = u64::from(fade_ms).div_ceil(FADE_STEP_MS);
        if steps <= 1 {
            return Vec::new();
        }

        let from = f32::from(from_percent);
        let span = f32::from(to_percent) - from;
        (1..steps)
            .map(|step| {
                let factor = from + span * (step as f32 / steps as f32);
                factor.round().clamp(0.0, f32::from(u8::MAX)) as u8
            })
            .collect()
    }

    /// Walk `streams` from `from_percent` towards `to_percent` over `fade_ms`,
    /// stopping short of the target — the caller writes that itself, which
    /// keeps the exact value and its error handling in one place.
    ///
    /// Best effort: a failed intermediate step is ignored, since the caller's
    /// final write is authoritative.
    async fn ramp_streams(
        streams: &[DuckedMediaStream],
        from_percent: u8,
        to_percent: u8,
        fade_ms: u32,
    ) {
        for factor in ramp_factors(from_percent, to_percent, fade_ms) {
            for stream in streams {
                let _ = Command::new("pactl")
                    .arg("set-sink-input-volume")
                    .arg(stream.index.to_string())
                    .args(scaled_volumes(&stream.volumes, factor))
                    .kill_on_drop(true)
                    .status()
                    .await;
            }
            tokio::time::sleep(std::time::Duration::from_millis(FADE_STEP_MS)).await;
        }
    }

    /// Set every stream to `amplitude_percent` of its original volume.
    async fn apply_volumes(streams: &[DuckedMediaStream], amplitude_percent: u8) {
        for stream in streams {
            let target = scaled_volumes(&stream.volumes, amplitude_percent);
            debug!(
                stream = stream.index,
                from = ?stream.volumes,
                to = ?target,
                factor_percent = amplitude_percent,
                "Ducking media stream"
            );
            match Command::new("pactl")
                .arg("set-sink-input-volume")
                .arg(stream.index.to_string())
                .args(&target)
                .kill_on_drop(true)
                .status()
                .await
            {
                Ok(status) if status.success() => {}
                Ok(status) => warn!(
                    stream = stream.index,
                    "Media ducking failed with status: {status}"
                ),
                Err(e) => warn!(
                    stream = stream.index,
                    "Failed to run pactl for media ducking: {e}"
                ),
            }
        }
    }

    /// Lower active sink-input volumes and return their original volumes.
    ///
    /// This intentionally does not use MPRIS transport controls. It can be
    /// enabled alongside `pause_media`, but when both are enabled the pause
    /// feature keeps its existing start/stop behavior and ducking only manages
    /// stream volume.
    ///
    /// The originals are captured before anything is written, and the fade
    /// itself runs on a spawned task so the caller can open the microphone
    /// without waiting out `fade_ms`. The returned handle is that task: the
    /// caller must await it before capturing originals again, or a second
    /// recording started mid-fade would record intermediate volumes as the new
    /// "originals" and media would drift permanently quieter.
    pub async fn duck_playing_audio(
        volume_percent: u8,
        fade_ms: u32,
    ) -> (Vec<DuckedMediaStream>, Option<JoinHandle<()>>) {
        let streams = match list_active_sink_inputs().await {
            Ok(streams) => streams,
            Err(e) => {
                warn!("Failed to enumerate audio streams for media ducking: {e}");
                return (Vec::new(), None);
            }
        };

        if streams.is_empty() {
            debug!("No active audio streams found for media ducking");
            return (Vec::new(), None);
        }

        let factor = volume_percent.min(150);
        let mut streams = streams;
        for stream in &mut streams {
            stream.ducked = scaled_volumes(&stream.volumes, factor);
        }
        let fading = streams.clone();
        let handle = tokio::spawn(async move {
            ramp_streams(&fading, 100, factor, fade_ms).await;
            apply_volumes(&fading, factor).await;
        });

        (streams, Some(handle))
    }

    /// Restore stream volumes captured by `duck_playing_audio`.
    ///
    /// Returns the streams that went away during the recording and so could
    /// not be restored by index. Players such as browsers close their stream
    /// a few seconds after being paused, and the session manager (WirePlumber's
    /// restore-stream, PulseAudio's module-stream-restore) remembers the last
    /// volume per application and applies it to the next stream: the ducked
    /// one. Hand the result to `watch_returning_streams`.
    pub async fn restore_ducked_audio(
        streams: Vec<DuckedMediaStream>,
        ducked_percent: u8,
        fade_ms: u32,
    ) -> (Vec<DuckedMediaStream>, Vec<u32>) {
        if streams.is_empty() {
            return (Vec::new(), Vec::new());
        }

        let (present, mut gone): (Vec<_>, Vec<_>) = match pactl_list("sink-inputs").await {
            Ok(current) => streams
                .into_iter()
                .partition(|stream| still_present(stream, &current)),
            Err(e) => {
                debug!("Failed to list audio streams before restoring, restoring by index: {e}");
                (streams, Vec::new())
            }
        };

        ramp_streams(&present, ducked_percent.min(150), 100, fade_ms).await;

        let total = present.len();
        let mut restored = Vec::new();
        for stream in present {
            debug!(stream = stream.index, "Restoring ducked media stream");
            match set_volumes(stream.index, &stream.volumes).await {
                Ok(status) if status.success() => restored.push(stream.index),
                Ok(status) => {
                    // Most likely closed between the listing and now.
                    debug!(
                        stream = stream.index,
                        "Media duck restore failed with status: {status}"
                    );
                    gone.push(stream);
                }
                Err(e) => warn!(
                    stream = stream.index,
                    "Failed to run pactl for media duck restore: {e}"
                ),
            }
        }

        debug!("Restored {}/{total} ducked media stream(s)", restored.len());
        // A stream without an identity could never be matched again, and
        // would keep the watch running for nothing.
        let unidentified = gone.len();
        gone.retain(|stream| !stream.identity.is_empty());
        if gone.len() < unidentified {
            debug!(
                "{} closed media stream(s) have no application properties; not watching for them",
                unidentified - gone.len()
            );
        }
        if !gone.is_empty() {
            debug!(
                "{} ducked media stream(s) closed during recording; restoring them when they return",
                gone.len()
            );
        }
        let now = Instant::now();
        for stream in &mut gone {
            stream.gone_since.get_or_insert(now);
        }
        (gone, restored)
    }

    /// How long the watch waits for a closed stream to come back. Long enough
    /// for media paused well past the end of a recording; bounded so a stream
    /// that never returns does not keep `pactl subscribe` running for good.
    const RETURN_WATCH_TTL: Duration = Duration::from_secs(60 * 60);

    /// How long a stream counts as just opened. The session manager applies
    /// the remembered, ducked volume as a stream starts. A stream that
    /// reaches that volume later got there another way, such as the user
    /// dragging its slider, and is left alone.
    const RETURN_SETTLE: Duration = Duration::from_secs(5);

    /// Restore streams that `restore_ducked_audio` could not, as their
    /// applications open new streams at the ducked volume.
    ///
    /// Runs until every stream is restored or has waited `RETURN_WATCH_TTL`,
    /// or `cancel` fires (or its sender is dropped), and returns the streams
    /// still waiting so the caller can hand them to the next restore. Only a
    /// stream opened in the last `RETURN_SETTLE`, from the same application,
    /// at the volume ducking set, is touched. `restored` are the streams the
    /// restore just set back: still open, so never a returning one.
    pub async fn watch_returning_streams(
        pending: Vec<DuckedMediaStream>,
        restored: Vec<u32>,
        mut cancel: oneshot::Receiver<()>,
    ) -> Vec<DuckedMediaStream> {
        let mut pending = drop_expired(pending);
        if pending.is_empty() || cancel.try_recv().is_ok() {
            return pending;
        }
        let mut watch = ReturnWatch {
            restored: restored.into_iter().collect(),
            opened: HashMap::new(),
        };

        // Subscribe before the first look so a stream opened in between is
        // not missed. The event lines are translated, so they are read in the
        // C locale.
        let mut child = match Command::new("pactl")
            .arg("subscribe")
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
        {
            Ok(child) => child,
            Err(e) => {
                warn!("Failed to watch for returning media streams: {e}");
                return restore_returned_streams(pending, &mut watch).await;
            }
        };
        let Some(stdout) = child.stdout.take() else {
            return restore_returned_streams(pending, &mut watch).await;
        };
        let mut events = BufReader::new(stdout).lines();

        pending = restore_returned_streams(pending, &mut watch).await;
        while !pending.is_empty() {
            let expiry = pending
                .iter()
                .filter_map(|stream| stream.gone_since)
                .min()
                .map_or_else(Instant::now, |since| since + RETURN_WATCH_TTL);
            tokio::select! {
                biased;
                _ = &mut cancel => break,
                _ = tokio::time::sleep_until(expiry) => pending = drop_expired(pending),
                line = events.next_line() => match line {
                    Ok(Some(line)) => match sink_input_event(&line) {
                        Some((SinkInputEvent::New, index)) => {
                            watch.opened.insert(index, Instant::now());
                            pending = restore_returned_streams(pending, &mut watch).await;
                        }
                        Some((SinkInputEvent::Change, _)) => {
                            pending = restore_returned_streams(pending, &mut watch).await;
                        }
                        None => {}
                    },
                    Ok(None) | Err(_) => {
                        debug!("pactl subscribe ended; no longer watching for returning media streams");
                        break;
                    }
                },
            }
        }
        let _ = child.kill().await;
        pending
    }

    /// What the watch knows about the streams it has seen.
    struct ReturnWatch {
        /// Streams the restore set back.
        restored: HashSet<u32>,
        /// When each open stream was first seen.
        opened: HashMap<u32, Instant>,
    }

    impl ReturnWatch {
        /// Streams that may not be taken for a returning one: those the
        /// restore set back, and those open longer than `RETURN_SETTLE`.
        /// Updates the bookkeeping for the streams open now first, so an
        /// index the server hands out again counts as a new stream.
        fn skip(&mut self, current: &Value, now: Instant) -> HashSet<u32> {
            let present: HashSet<u32> = current
                .as_array()
                .map(|streams| {
                    streams
                        .iter()
                        .filter_map(|stream| value_as_u32(stream.get("index")?))
                        .collect()
                })
                .unwrap_or_default();
            self.opened.retain(|index, _| present.contains(index));
            self.restored.retain(|index| present.contains(index));
            for &index in &present {
                self.opened.entry(index).or_insert(now);
            }
            present
                .into_iter()
                .filter(|index| {
                    self.restored.contains(index) || self.opened[index] + RETURN_SETTLE < now
                })
                .collect()
        }
    }

    fn drop_expired(pending: Vec<DuckedMediaStream>) -> Vec<DuckedMediaStream> {
        let now = Instant::now();
        let (waiting, expired): (Vec<_>, Vec<_>) = pending.into_iter().partition(|stream| {
            stream
                .gone_since
                .is_none_or(|since| now < since + RETURN_WATCH_TTL)
        });
        if !expired.is_empty() {
            debug!(
                "{} ducked media stream(s) did not come back within {} minutes; no longer watching for them",
                expired.len(),
                RETURN_WATCH_TTL.as_secs() / 60
            );
        }
        waiting
    }

    /// One pass of `watch_returning_streams`: restore each pending stream
    /// whose application has just opened a stream at the ducked volume.
    async fn restore_returned_streams(
        pending: Vec<DuckedMediaStream>,
        watch: &mut ReturnWatch,
    ) -> Vec<DuckedMediaStream> {
        let current = match pactl_list("sink-inputs").await {
            Ok(current) => current,
            Err(e) => {
                debug!("Failed to list audio streams: {e}");
                return pending;
            }
        };

        let skip = watch.skip(&current, Instant::now());
        let matches = find_returned_streams(&pending, &current, &skip);
        let mut remaining = Vec::new();
        for (position, stream) in pending.into_iter().enumerate() {
            let Some(&(_, index, channels)) = matches.iter().find(|(p, _, _)| *p == position)
            else {
                remaining.push(stream);
                continue;
            };
            // Another channel layout only matches a volume that was the same
            // on every channel, which pactl applies to all of them from one.
            let volumes = if channels == stream.volumes.len() {
                &stream.volumes[..]
            } else {
                &stream.volumes[..1]
            };
            match set_volumes(index, volumes).await {
                Ok(status) if status.success() => debug!(
                    stream = index,
                    previous = stream.index,
                    "Restored ducked media stream that came back under a new index"
                ),
                Ok(status) => {
                    debug!(
                        stream = index,
                        "Restoring a returned media stream failed with status: {status}"
                    );
                    remaining.push(stream);
                }
                Err(e) => {
                    warn!(
                        stream = index,
                        "Failed to run pactl to restore a returned media stream: {e}"
                    );
                    remaining.push(stream);
                }
            }
        }
        remaining
    }

    async fn set_volumes(
        index: u32,
        volumes: &[String],
    ) -> std::io::Result<std::process::ExitStatus> {
        Command::new("pactl")
            .arg("set-sink-input-volume")
            .arg(index.to_string())
            .args(volumes)
            .status()
            .await
    }

    /// Whether the stream ducking saved still exists under its index. The
    /// application is compared too, so an index reused by another stream is
    /// not mistaken for it.
    fn still_present(stream: &DuckedMediaStream, current: &Value) -> bool {
        current.as_array().is_some_and(|current| {
            current.iter().any(|candidate| {
                candidate.get("index").and_then(value_as_u32) == Some(stream.index)
                    && stream_identity(candidate) == stream.identity
            })
        })
    }

    /// Pair pending streams with current streams of the same application at
    /// the ducked volume, as `(position in pending, current index, channels)`. Each
    /// current stream is claimed at most once, and `skip` (streams the restore
    /// set back) never: another stream of the same application can sit at
    /// this one's ducked volume. A pending stream's own old index may match,
    /// since the server reuses freed indexes.
    fn find_returned_streams(
        pending: &[DuckedMediaStream],
        current: &Value,
        skip: &HashSet<u32>,
    ) -> Vec<(usize, u32, usize)> {
        let Some(current) = current.as_array() else {
            return Vec::new();
        };
        let mut claimed = HashSet::new();
        let mut matches = Vec::new();
        for (position, stream) in pending.iter().enumerate() {
            // Without an identity any stream at the same volume would match.
            if stream.identity.is_empty() {
                continue;
            }
            let found = current.iter().find_map(|candidate| {
                let index = value_as_u32(candidate.get("index")?)?;
                let volumes = stream_volumes(candidate);
                let returned = !claimed.contains(&index)
                    && !skip.contains(&index)
                    && stream_identity(candidate) == stream.identity
                    && volumes_match(&volumes, &stream.ducked);
                returned.then_some((index, volumes.len()))
            });
            if let Some((index, channels)) = found {
                claimed.insert(index);
                matches.push((position, index, channels));
            }
        }
        matches
    }

    /// Properties that name the application behind a stream, the same ones
    /// session managers key remembered stream volumes on. `node.name` only
    /// stands in when none of them is set.
    fn stream_identity(stream: &Value) -> Vec<(String, String)> {
        const KEYS: [&str; 4] = [
            "application.id",
            "application.name",
            "application.process.binary",
            "media.role",
        ];
        let Some(properties) = stream.get("properties") else {
            return Vec::new();
        };
        let pick = |keys: &[&str]| -> Vec<(String, String)> {
            keys.iter()
                .filter_map(|key| {
                    let value = properties.get(*key)?.as_str()?;
                    (!value.is_empty()).then(|| ((*key).to_owned(), value.to_owned()))
                })
                .collect()
        };
        let identity = pick(&KEYS);
        if identity.is_empty() {
            pick(&["node.name"])
        } else {
            identity
        }
    }

    /// Whether `current` is the volume ducking wrote, allowing for rounding.
    /// A stream reopened with another channel layout (stereo, then mono)
    /// matches when the ducked volume was the same on every channel.
    fn volumes_match(current: &[String], ducked: &[String]) -> bool {
        let percents = |volumes: &[String]| -> Option<Vec<f32>> {
            volumes
                .iter()
                .map(|volume| volume.trim().trim_end_matches('%').parse::<f32>().ok())
                .collect()
        };
        let (Some(current), Some(ducked)) = (percents(current), percents(ducked)) else {
            return false;
        };
        if current.is_empty() || ducked.is_empty() {
            return false;
        }
        if current.len() == ducked.len() {
            return current
                .iter()
                .zip(&ducked)
                .all(|(a, b)| (a - b).abs() <= 1.0);
        }
        let level = ducked[0];
        ducked
            .iter()
            .chain(&current)
            .all(|volume| (volume - level).abs() <= 1.0)
    }

    #[derive(Debug, PartialEq)]
    enum SinkInputEvent {
        New,
        Change,
    }

    /// A `pactl subscribe` line about a sink input appearing or changing, e.g.
    /// `Event 'new' on sink-input #113`, with the sink input's index.
    fn sink_input_event(line: &str) -> Option<(SinkInputEvent, u32)> {
        let rest = line.strip_prefix("Event '")?;
        let (kind, rest) = rest.split_once("' on sink-input #")?;
        let index = rest.trim().parse().ok()?;
        match kind {
            "new" => Some((SinkInputEvent::New, index)),
            "change" => Some((SinkInputEvent::Change, index)),
            _ => None,
        }
    }

    async fn list_active_sink_inputs() -> Result<Vec<DuckedMediaStream>, String> {
        // The client list only helps recognise voxtype's own streams, so it
        // is fetched alongside the streams, not after them, and recording
        // start waits no longer than it did for one `pactl` call.
        let (streams, clients) = tokio::join!(pactl_list("sink-inputs"), pactl_list("clients"));
        let clients = clients.unwrap_or_else(|e| {
            debug!("Failed to list audio clients, matching own streams by name only: {e}");
            Value::Null
        });
        Ok(parse_sink_inputs(&streams?, &clients, std::process::id()))
    }

    async fn pactl_list(what: &str) -> Result<Value, String> {
        let output = Command::new("pactl")
            .args(["-f", "json", "list", what])
            .output()
            .await
            .map_err(|e| e.to_string())?;

        if !output.status.success() {
            return Err(format!("pactl exited with {}", output.status));
        }

        serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())
    }

    /// Active sink inputs that ducking may lower: everything playing except
    /// voxtype's own streams. `clients` is `pactl -f json list clients`, or
    /// `Value::Null` when that could not be read.
    fn parse_sink_inputs(value: &Value, clients: &Value, own_pid: u32) -> Vec<DuckedMediaStream> {
        let Some(streams) = value.as_array() else {
            return Vec::new();
        };

        streams
            .iter()
            .filter(|stream| {
                !stream.get("mute").and_then(Value::as_bool).unwrap_or(false)
                    && !stream
                        .get("corked")
                        .and_then(Value::as_bool)
                        .unwrap_or(false)
            })
            .filter(|stream| {
                let own = is_voxtype_stream(stream, clients, own_pid);
                if own {
                    debug!(
                        stream = ?stream.get("index"),
                        "Leaving voxtype's own audio stream out of media ducking"
                    );
                }
                !own
            })
            .filter_map(|stream| {
                let index = value_as_u32(stream.get("index")?)?;
                let volumes = stream_volumes(stream);
                if volumes.is_empty() {
                    None
                } else {
                    Some(DuckedMediaStream {
                        index,
                        volumes,
                        ducked: Vec::new(),
                        identity: stream_identity(stream),
                        gone_since: None,
                    })
                }
            })
            .collect()
    }

    /// Whether a sink input is played by voxtype itself.
    ///
    /// The daemon's cue sounds go out through a stream it keeps open, so that
    /// stream is active when recording starts and used to be ducked with the
    /// media, which left the stop and completion cues playing quietly. Any
    /// voxtype process counts, not only this one: none of them is the media
    /// the user asked to have turned down.
    ///
    /// The stream alone often cannot say which process owns it. cpal plays
    /// through PipeWire's ALSA plugin, whose streams carry no
    /// `application.process.id`, only the binary's name inside
    /// `application.name` and `node.name`. The process id and binary are on
    /// the client the stream's `client` field points at, so both are checked.
    fn is_voxtype_stream(stream: &Value, clients: &Value, own_pid: u32) -> bool {
        let client = stream
            .get("client")
            .and_then(value_as_u32)
            .and_then(|index| {
                clients
                    .as_array()?
                    .iter()
                    .find(|client| client.get("index").and_then(value_as_u32) == Some(index))
            });

        [Some(stream), client]
            .into_iter()
            .flatten()
            .filter_map(|object| object.get("properties"))
            .any(|properties| owned_by_voxtype(properties, own_pid))
    }

    /// Whether a stream's or client's properties name this process or a
    /// voxtype binary.
    fn owned_by_voxtype(properties: &Value, own_pid: u32) -> bool {
        let text = |key: &str| properties.get(key).and_then(Value::as_str);

        let is_this_process = ["application.process.id", "pipewire.sec.pid"]
            .into_iter()
            .any(|key| properties.get(key).and_then(value_as_u32) == Some(own_pid));

        // PipeWire's ALSA plugin names its streams after the program:
        // "PipeWire ALSA [voxtype]" and "alsa_playback.voxtype".
        let alsa_program = text("application.name")
            .and_then(|name| name.strip_prefix("PipeWire ALSA [")?.strip_suffix(']'))
            .or_else(|| text("node.name")?.strip_prefix("alsa_playback."));

        is_this_process
            || [text("application.process.binary"), alsa_program]
                .into_iter()
                .flatten()
                .any(is_voxtype_binary)
    }

    /// Whether a program name is one of voxtype's binaries: `voxtype`, a
    /// variant such as `voxtype-onnx-cuda-13`, or a Nix wrapper's
    /// `.voxtype-wrapped`.
    fn is_voxtype_binary(name: &str) -> bool {
        name.trim_start_matches('.').starts_with("voxtype")
    }

    fn value_as_u32(value: &Value) -> Option<u32> {
        value
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .or_else(|| value.as_str()?.parse().ok())
    }

    fn stream_volumes(stream: &Value) -> Vec<String> {
        let Some(volume) = stream.get("volume").and_then(Value::as_object) else {
            return Vec::new();
        };
        let mut channels: Vec<_> = volume.iter().collect();
        channels.sort_by(|a, b| a.0.cmp(b.0));
        channels
            .into_iter()
            .filter_map(|(_, channel)| {
                channel
                    .get("value_percent")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned)
            })
            .collect()
    }

    /// Scale each channel's `value_percent` so the stream keeps
    /// `amplitude_percent` of its current amplitude.
    ///
    /// PulseAudio's percentage scale is cubic (`amplitude = (percent /
    /// 100)^3`), so keeping half the amplitude does NOT mean halving the
    /// percentage: the percentage only shrinks by the cube root of the
    /// requested fraction. Scaling the percentage directly instead — the
    /// previous behaviour — cubed the reduction, so a configured 50 left
    /// 12.5% of the amplitude (-18 dB) and 30 was effectively mute.
    fn scaled_volumes(volumes: &[String], amplitude_percent: u8) -> Vec<String> {
        let gain = (f32::from(amplitude_percent) / 100.0).cbrt();
        volumes
            .iter()
            .map(|volume| {
                let numeric = volume.trim().trim_end_matches('%');
                let Ok(value) = numeric.parse::<f32>() else {
                    return volume.clone();
                };
                let scaled = value * gain;
                format!("{scaled:.0}%")
            })
            .collect()
    }

    async fn list_mpris_players(
        conn: &Connection,
        ignored: &[String],
    ) -> zbus::Result<Vec<String>> {
        let dbus = DBusProxy::new(conn).await?;
        let names = dbus.list_names().await?;
        let mut out = Vec::new();
        for n in names {
            let s: &str = n.as_str();
            if !s.starts_with(MPRIS_PREFIX) {
                continue;
            }
            let suffix = &s[MPRIS_PREFIX.len()..];
            // Skip playerctld's aggregator: pausing it would double-fire
            // pause across every underlying player.
            if suffix == "playerctld" {
                continue;
            }
            if ignored.iter().any(|ig| {
                suffix == ig
                    || suffix.starts_with(ig) && suffix.as_bytes().get(ig.len()) == Some(&b'.')
            }) {
                debug!(player = %suffix, "Ignored by config");
                continue;
            }
            out.push(s.to_string());
        }
        Ok(out)
    }

    async fn player_status(conn: &Connection, bus_name: &str) -> zbus::Result<String> {
        let proxy = Proxy::new(conn, bus_name, MPRIS_PATH, MPRIS_IFACE).await?;
        proxy.get_property::<String>("PlaybackStatus").await
    }

    async fn call_player(
        conn: &Connection,
        bus_name: &str,
        method: &'static str,
    ) -> zbus::Result<()> {
        let proxy = Proxy::new(conn, bus_name, MPRIS_PATH, MPRIS_IFACE).await?;
        proxy.call::<_, _, ()>(method, &()).await
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// The cube-root correction changed what `duck_media_volume_percent`
        /// means, so the shipped default had to move with it or ducking would
        /// have quietly become nearly inaudible: the old default of 70 was
        /// applied to PulseAudio's cubic scale and actually left 0.70^3 of the
        /// amplitude. Pin that the new default reproduces the old depth, since
        /// a well-meaning "round it back up to 70" would silently undo it.
        #[test]
        fn default_duck_percent_preserves_pre_correction_loudness() {
            let old_default_amplitude = 0.70_f32.powi(3);
            let new_default_amplitude =
                f32::from(crate::config::AudioConfig::default().duck_media_volume_percent) / 100.0;

            assert!(
                (new_default_amplitude - old_default_amplitude).abs() < 0.01,
                "default duck depth drifted: {new_default_amplitude} vs {old_default_amplitude}"
            );
        }

        #[tokio::test]
        async fn list_skips_non_mpris_and_playerctld() {
            // We can't easily fake a real session bus, but we can at least
            // exercise the filter logic by running against the live bus and
            // confirming playerctld and ignored entries never appear.
            let Ok(conn) = Connection::session().await else {
                eprintln!("skip: no session bus");
                return;
            };
            let players = list_mpris_players(&conn, &["chromium".to_string()])
                .await
                .unwrap_or_default();
            for p in players {
                assert!(p.starts_with(MPRIS_PREFIX));
                let suffix = &p[MPRIS_PREFIX.len()..];
                assert_ne!(suffix, "playerctld");
                assert!(
                    !(suffix == "chromium" || suffix.starts_with("chromium.")),
                    "ignored prefix leaked: {p}"
                );
            }
        }

        #[test]
        fn ramp_is_skipped_when_the_fade_is_shorter_than_one_step() {
            assert!(ramp_factors(100, 55, 0).is_empty());
            assert!(ramp_factors(100, 55, FADE_STEP_MS as u32).is_empty());
        }

        #[test]
        fn ramp_walks_down_towards_the_target_without_reaching_it() {
            // 100 ms at a 20 ms step is 5 slices, so 4 intermediate factors;
            // the exact target is set by the caller, not by the ramp.
            let factors = ramp_factors(100, 50, 100);
            assert_eq!(factors, vec![90, 80, 70, 60]);
        }

        #[test]
        fn ramp_walks_up_when_restoring() {
            let factors = ramp_factors(50, 100, 100);
            assert_eq!(factors, vec![60, 70, 80, 90]);
        }

        #[test]
        fn ramp_stays_monotonic_and_inside_the_endpoints() {
            let factors = ramp_factors(100, 33, 250);
            assert!(!factors.is_empty());
            for pair in factors.windows(2) {
                assert!(pair[1] <= pair[0], "not monotonic: {factors:?}");
            }
            assert!(factors.iter().all(|&f| (33..=100).contains(&f)));
        }

        #[test]
        fn parses_active_sink_inputs_with_channel_volumes() {
            let value: Value = serde_json::json!([
                {
                    "index": 42,
                    "mute": false,
                    "corked": false,
                    "volume": {
                        "front-right": { "value_percent": "80%" },
                        "front-left": { "value_percent": "75%" }
                    }
                },
                {
                    "index": 43,
                    "mute": true,
                    "corked": false,
                    "volume": {
                        "mono": { "value_percent": "100%" }
                    }
                }
            ]);

            let streams = parse_sink_inputs(&value, &Value::Null, 1);
            assert_eq!(streams.len(), 1);
            assert_eq!(streams[0].index, 42);
            assert_eq!(streams[0].volumes, vec!["75%", "80%"]);
        }

        /// A playing sink input with the given `client` and properties.
        fn sink_input(index: u32, client: &str, properties: Value) -> Value {
            serde_json::json!({
                "index": index,
                "client": client,
                "mute": false,
                "corked": false,
                "volume": { "mono": { "value_percent": "100%" } },
                "properties": properties
            })
        }

        fn ducked_indexes(streams: &Value, clients: &Value, own_pid: u32) -> Vec<u32> {
            parse_sink_inputs(streams, clients, own_pid)
                .iter()
                .map(|stream| stream.index)
                .collect()
        }

        /// The stream the daemon plays its cues through, as `pactl` reported
        /// it on a PipeWire desktop: no process id anywhere on the stream,
        /// only the binary's name. It was ducked along with the media, so the
        /// stop and completion cues played quietly.
        #[test]
        fn own_cue_stream_is_not_ducked_when_only_its_name_identifies_it() {
            let streams = serde_json::json!([
                sink_input(
                    281,
                    "280",
                    serde_json::json!({
                        "application.name": "PipeWire ALSA [voxtype-onnx-migraphx]",
                        "node.name": "alsa_playback.voxtype-onnx-migraphx",
                        "media.name": "ALSA Playback"
                    })
                ),
                sink_input(
                    90,
                    "89",
                    serde_json::json!({
                        "application.name": "Firefox",
                        "application.process.binary": "firefox",
                        "application.process.id": "4000"
                    })
                ),
            ]);

            assert_eq!(ducked_indexes(&streams, &Value::Null, 1), vec![90]);
        }

        #[test]
        fn own_stream_is_recognised_by_the_process_id_of_its_client() {
            // Nothing on the stream names voxtype; only its client does.
            let streams = serde_json::json!([
                sink_input(7, "6", serde_json::json!({ "media.name": "Playback" })),
                sink_input(9, "8", serde_json::json!({ "media.name": "Playback" })),
            ]);
            let clients = serde_json::json!([
                { "index": 6, "properties": { "application.process.id": "4242" } },
                { "index": 8, "properties": { "application.process.id": "4243" } },
            ]);

            assert_eq!(ducked_indexes(&streams, &clients, 4242), vec![9]);
            assert_eq!(ducked_indexes(&streams, &clients, 4243), vec![7]);
            assert_eq!(ducked_indexes(&streams, &clients, 1), vec![7, 9]);
        }

        #[test]
        fn another_voxtype_process_is_recognised_by_its_client_binary() {
            let streams = serde_json::json!([sink_input(
                7,
                "6",
                serde_json::json!({ "media.name": "Playback" })
            )]);
            let clients = serde_json::json!([{
                "index": 6,
                "properties": {
                    "application.process.id": "777",
                    "application.process.binary": ".voxtype-wrapped"
                }
            }]);

            assert!(ducked_indexes(&streams, &clients, 1).is_empty());
        }

        #[test]
        fn other_programs_playing_through_alsa_are_still_ducked() {
            let streams = serde_json::json!([sink_input(
                12,
                "11",
                serde_json::json!({
                    "application.name": "PipeWire ALSA [mpv]",
                    "node.name": "alsa_playback.mpv"
                })
            )]);
            let clients = serde_json::json!([{
                "index": 11,
                "properties": {
                    "application.process.id": "500",
                    "application.process.binary": "mpv"
                }
            }]);

            assert_eq!(ducked_indexes(&streams, &clients, 1), vec![12]);
        }

        #[test]
        fn a_stream_with_no_client_or_properties_is_ducked() {
            let streams = serde_json::json!([{
                "index": 3,
                "client": "n/a",
                "mute": false,
                "corked": false,
                "volume": { "mono": { "value_percent": "100%" } }
            }]);

            assert_eq!(ducked_indexes(&streams, &Value::Null, 1), vec![3]);
        }

        #[test]
        fn scales_stream_volumes_relative_to_current_values() {
            // 70% of the amplitude = cube root of 0.7 on the cubic
            // percentage scale, applied per channel.
            assert_eq!(
                scaled_volumes(&["100%".to_string(), "80%".to_string()], 70),
                vec!["89%", "71%"]
            );
            assert_eq!(
                scaled_volumes(&["50%".to_string(), "25%".to_string()], 30),
                vec!["33%", "17%"]
            );
        }

        #[test]
        fn full_amplitude_leaves_volumes_unchanged() {
            assert_eq!(
                scaled_volumes(&["100%".to_string(), "37%".to_string()], 100),
                vec!["100%", "37%"]
            );
        }

        #[test]
        fn zero_amplitude_mutes() {
            assert_eq!(scaled_volumes(&["100%".to_string()], 0), vec!["0%"]);
        }

        #[test]
        fn half_amplitude_is_six_db_not_eighteen() {
            // 0.5^(1/3) = 0.7937: half the amplitude keeps ~79% of the cubic
            // percentage. The pre-change behaviour would have produced "50%",
            // which is only 12.5% of the amplitude.
            assert_eq!(scaled_volumes(&["100%".to_string()], 50), vec!["79%"]);
        }

        /// A playing stream owned by `app`, at `volume` on both channels.
        fn app_stream(index: u32, app: &str, volume: &str) -> Value {
            serde_json::json!({
                "index": index,
                "mute": false,
                "corked": false,
                "properties": {
                    "application.name": app,
                    "application.process.binary": app.to_lowercase(),
                    "media.name": format!("{app} track {index}"),
                },
                "volume": {
                    "front-left": { "value_percent": volume },
                    "front-right": { "value_percent": volume }
                }
            })
        }

        /// What `duck_playing_audio` saves for `app_stream(index, app, "100%")`
        /// ducked to `ducked`.
        fn ducked(index: u32, app: &str, ducked: &str) -> DuckedMediaStream {
            let mut stream = parse_sink_inputs(
                &serde_json::json!([app_stream(index, app, "100%")]),
                &Value::Null,
                1,
            )
            .remove(0);
            stream.ducked = vec![ducked.to_string(), ducked.to_string()];
            stream
        }

        #[test]
        fn identity_ignores_the_per_track_media_name() {
            let first = stream_identity(&app_stream(1, "Firefox", "100%"));
            let second = stream_identity(&app_stream(2, "Firefox", "100%"));
            assert!(!first.is_empty());
            assert_eq!(first, second);
            assert_ne!(first, stream_identity(&app_stream(3, "mpv", "100%")));
        }

        #[test]
        fn identity_falls_back_to_the_node_name() {
            let stream = serde_json::json!({
                "index": 1,
                "properties": { "node.name": "alsa_playback.game" }
            });
            assert_eq!(
                stream_identity(&stream),
                vec![("node.name".to_string(), "alsa_playback.game".to_string())]
            );
        }

        #[test]
        fn a_stream_is_still_present_only_under_its_own_index_and_application() {
            let saved = ducked(10, "Firefox", "70%");
            let same = serde_json::json!([app_stream(10, "Firefox", "70%")]);
            let reused = serde_json::json!([app_stream(10, "mpv", "70%")]);
            let gone = serde_json::json!([app_stream(11, "Firefox", "70%")]);
            assert!(still_present(&saved, &same));
            assert!(!still_present(&saved, &reused));
            assert!(!still_present(&saved, &gone));
        }

        /// The reported bug: the player closed its stream while paused, and
        /// the session manager reopened it at the remembered, ducked volume.
        #[test]
        fn a_stream_reopened_at_the_ducked_volume_is_found_under_its_new_index() {
            let pending = vec![ducked(10, "Firefox", "70%")];
            let current = serde_json::json!([
                app_stream(20, "mpv", "70%"),
                app_stream(21, "Firefox", "70%"),
            ]);
            assert_eq!(
                find_returned_streams(&pending, &current, &HashSet::new()),
                vec![(0, 21, 2)]
            );
        }

        #[test]
        fn a_reopened_stream_whose_volume_the_user_changed_is_left_alone() {
            let pending = vec![ducked(10, "Firefox", "70%")];
            let current = serde_json::json!([app_stream(21, "Firefox", "55%")]);
            assert!(find_returned_streams(&pending, &current, &HashSet::new()).is_empty());
        }

        #[test]
        fn rounding_of_the_ducked_volume_still_matches() {
            let pending = vec![ducked(10, "Firefox", "70%")];
            let current = serde_json::json!([app_stream(21, "Firefox", "71%")]);
            assert_eq!(
                find_returned_streams(&pending, &current, &HashSet::new()),
                vec![(0, 21, 2)]
            );
        }

        #[test]
        fn each_reopened_stream_restores_only_one_pending_stream() {
            let pending = vec![ducked(10, "Firefox", "70%"), ducked(11, "Firefox", "70%")];
            let current = serde_json::json!([app_stream(21, "Firefox", "70%")]);
            assert_eq!(
                find_returned_streams(&pending, &current, &HashSet::new()),
                vec![(0, 21, 2)]
            );
        }

        #[test]
        fn a_stream_without_identity_is_never_matched_by_volume_alone() {
            let mut pending = ducked(10, "Firefox", "70%");
            pending.identity.clear();
            let current = serde_json::json!([{
                "index": 21,
                "volume": {
                    "front-left": { "value_percent": "70%" },
                    "front-right": { "value_percent": "70%" }
                }
            }]);
            assert!(find_returned_streams(&[pending], &current, &HashSet::new()).is_empty());
        }

        /// The server reuses freed indexes, so the reopened stream can come
        /// back under the closed one's.
        #[test]
        fn a_reopened_stream_under_its_old_index_is_found() {
            let pending = vec![ducked(10, "Firefox", "70%")];
            let current = serde_json::json!([app_stream(10, "Firefox", "70%")]);
            assert_eq!(
                find_returned_streams(&pending, &current, &HashSet::new()),
                vec![(0, 10, 2)]
            );
        }

        /// Tab B stayed open and was restored to its own 70%, which is tab A's
        /// ducked volume. It must not be raised to tab A's original.
        #[test]
        fn a_stream_the_restore_set_back_is_never_taken_for_a_returning_one() {
            let pending = vec![ducked(10, "Firefox", "70%")];
            let current = serde_json::json!([app_stream(11, "Firefox", "70%")]);
            let restored = HashSet::from([11]);
            assert!(find_returned_streams(&pending, &current, &restored).is_empty());
        }

        #[test]
        fn empty_properties_do_not_make_an_identity() {
            let stream = serde_json::json!({
                "index": 5,
                "properties": { "application.id": "", "node.name": "alsa_playback.game" }
            });
            assert_eq!(
                stream_identity(&stream),
                vec![("node.name".to_string(), "alsa_playback.game".to_string())]
            );
        }

        #[test]
        fn recognises_sink_input_events_from_pactl_subscribe() {
            assert_eq!(
                sink_input_event("Event 'new' on sink-input #113"),
                Some((SinkInputEvent::New, 113))
            );
            assert_eq!(
                sink_input_event("Event 'change' on sink-input #113"),
                Some((SinkInputEvent::Change, 113))
            );
            assert_eq!(sink_input_event("Event 'remove' on sink-input #113"), None);
            assert_eq!(sink_input_event("Event 'change' on sink #56"), None);
        }

        #[test]
        fn a_stereo_stream_reopened_as_mono_matches_an_even_duck() {
            let pending = vec![ducked(10, "Firefox", "70%")];
            let current = serde_json::json!([{
                "index": 21,
                "properties": {
                    "application.name": "Firefox",
                    "application.process.binary": "firefox",
                },
                "volume": { "mono": { "value_percent": "70%" } }
            }]);
            assert_eq!(
                find_returned_streams(&pending, &current, &HashSet::new()),
                vec![(0, 21, 1)]
            );
            assert!(!volumes_match(
                &["70%".to_string()],
                &["70%".to_string(), "50%".to_string()]
            ));
        }

        /// A stream open for a while that reaches the ducked volume, such as
        /// the user dragging its slider past it, is not a returning stream.
        #[test]
        fn only_streams_opened_just_now_count_as_returning() {
            let mut watch = ReturnWatch {
                restored: HashSet::from([11]),
                opened: HashMap::new(),
            };
            let start = Instant::now();
            let current = serde_json::json!([
                app_stream(11, "Firefox", "70%"),
                app_stream(21, "Firefox", "70%"),
            ]);
            assert_eq!(watch.skip(&current, start), HashSet::from([11]));
            let later = start + RETURN_SETTLE + Duration::from_secs(1);
            assert_eq!(watch.skip(&current, later), HashSet::from([11, 21]));
            // Index 21 closes and the server hands it out again.
            watch.skip(&serde_json::json!([]), later);
            let reused = serde_json::json!([app_stream(21, "Firefox", "70%")]);
            assert!(watch.skip(&reused, later).is_empty());
        }

        #[tokio::test(start_paused = true)]
        async fn streams_that_never_return_are_dropped_after_the_ttl() {
            let mut stream = ducked(10, "Firefox", "70%");
            stream.gone_since = Some(Instant::now());
            let pending = drop_expired(vec![stream]);
            assert_eq!(pending.len(), 1);
            tokio::time::advance(RETURN_WATCH_TTL).await;
            assert!(drop_expired(pending).is_empty());
        }
    }
}

#[cfg(target_os = "linux")]
pub use imp::{
    duck_playing_audio, pause_playing_players, restore_ducked_audio, resume_players,
    watch_returning_streams,
};

// On non-Linux targets MPRIS doesn't apply. Keep the public API stable
// so the daemon doesn't need to cfg-gate every call site.
#[cfg(not(target_os = "linux"))]
pub async fn pause_playing_players(_ignored: &[String]) -> Vec<String> {
    Vec::new()
}

#[cfg(not(target_os = "linux"))]
pub async fn resume_players(_players: Vec<String>) {}

#[cfg(not(target_os = "linux"))]
pub async fn duck_playing_audio(
    _volume_percent: u8,
    _fade_ms: u32,
) -> (Vec<DuckedMediaStream>, Option<tokio::task::JoinHandle<()>>) {
    (Vec::new(), None)
}

#[cfg(not(target_os = "linux"))]
pub async fn restore_ducked_audio(
    _streams: Vec<DuckedMediaStream>,
    _ducked_percent: u8,
    _fade_ms: u32,
) -> (Vec<DuckedMediaStream>, Vec<u32>) {
    (Vec::new(), Vec::new())
}

#[cfg(not(target_os = "linux"))]
pub async fn watch_returning_streams(
    _pending: Vec<DuckedMediaStream>,
    _restored: Vec<u32>,
    _cancel: tokio::sync::oneshot::Receiver<()>,
) -> Vec<DuckedMediaStream> {
    Vec::new()
}
