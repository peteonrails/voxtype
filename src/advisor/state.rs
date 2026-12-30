//! Persistent state for the Configuration Advisor (`$XDG_STATE_HOME/voxtype/advisor.json`).
//!
//! Tracks:
//! - Dismissed and snoozed suggestion IDs, keyed by evidence fingerprint so a
//!   dismissed suggestion stays quiet until its snooze expires or the machine's
//!   observed evidence changes.
//! - The last applied suggestion's undo snapshot (previous config text + path +
//!   changes), which survives restarts and restores comments verbatim.
//! - Optional local benchmark measurements from `voxtype advise benchmark`,
//!   which can be cleared at any time.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::config::Config;

use super::SettingChange;

/// File name inside [`Config::state_dir`].
pub const STATE_FILE: &str = "advisor.json";

/// Default number of tray prompts before a soft suggestion or optional nudge
/// automatically goes quiet (still reachable anytime in Settings → Health /
/// Audio).
pub const DEFAULT_MAX_TRAY_PROMPTS: u8 = 2;

/// Current wall-clock time as Unix epoch seconds.
pub fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Default state file path in `$XDG_STATE_HOME/voxtype/advisor.json`.
pub fn default_state_path() -> PathBuf {
    Config::state_dir().join(STATE_FILE)
}

/// Persistent advisor state stored locally on disk.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AdvisorState {
    #[serde(default)]
    pub dismissed: Vec<DismissedEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_undo: Option<UndoSnapshot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub benchmark: Option<BenchmarkRecord>,
    /// Low-nag tray prompt-count and dismissal tracking, keyed by
    /// `(id, fingerprint)`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tray_nudges: Vec<TrayNudgeEntry>,
    /// Unix epoch timestamp of the last completed Guided Voice Calibration,
    /// when recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calibrated_at_epoch_secs: Option<u64>,
}

/// Low-nag tracking for one tray guidance item, keyed by `(id, fingerprint)`.
///
/// Soft suggestions are encouraged once or twice (`prompt_count >= max_prompts`)
/// or until explicitly dismissed, then get out of the way. If `fingerprint`
/// changes (a genuinely new issue or offer), the nudge resurfaces cleanly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrayNudgeEntry {
    pub id: String,
    pub fingerprint: String,
    #[serde(default)]
    pub prompt_count: u8,
    #[serde(default)]
    pub dismissed: bool,
    #[serde(default)]
    pub last_prompted_at_epoch_secs: u64,
}

/// A user's decision to dismiss or snooze one suggestion for a specific
/// observed evidence state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DismissedEntry {
    pub id: String,
    /// Deterministic fingerprint of the suggestion's evidence when dismissed.
    /// If the observed evidence changes, the suggestion resurfaces.
    pub evidence_fingerprint: String,
    pub dismissed_at_epoch_secs: u64,
    /// When set, the dismissal expires at this timestamp (Unix epoch seconds).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snooze_until_epoch_secs: Option<u64>,
}

impl DismissedEntry {
    /// Whether this entry still suppresses a suggestion with `fingerprint` at
    /// `now_secs`.
    pub fn suppresses(&self, id: &str, fingerprint: &str, now_secs: u64) -> bool {
        if self.id != id || self.evidence_fingerprint != fingerprint {
            return false;
        }
        match self.snooze_until_epoch_secs {
            Some(until) => now_secs < until,
            None => true,
        }
    }
}

/// Snapshot of the config file immediately before an advisor suggestion was
/// applied, so `voxtype advise undo` can restore it verbatim (including
/// comments and formatting) even after a restart.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UndoSnapshot {
    pub suggestion_id: String,
    pub suggestion_title: String,
    pub applied_at_epoch_secs: u64,
    pub config_path: PathBuf,
    /// `None` when the config file did not exist before apply.
    pub previous_content: Option<String>,
    pub changes: Vec<SettingChange>,
}

/// Compact summary of the available undo snapshot for JSON / UI surfaces.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UndoSummary {
    pub suggestion_id: String,
    pub suggestion_title: String,
    pub applied_at_epoch_secs: u64,
    pub config_path: String,
    pub changes: Vec<SettingChange>,
}

impl From<&UndoSnapshot> for UndoSummary {
    fn from(snap: &UndoSnapshot) -> Self {
        Self {
            suggestion_id: snap.suggestion_id.clone(),
            suggestion_title: snap.suggestion_title.clone(),
            applied_at_epoch_secs: snap.applied_at_epoch_secs,
            config_path: snap.config_path.display().to_string(),
            changes: snap.changes.clone(),
        }
    }
}

/// Locally measured residency vs subprocess-isolation benchmark results.
/// Never uploaded; stored only in `advisor.json` and removable with
/// `voxtype advise benchmark --clear`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BenchmarkRecord {
    pub recorded_at_epoch_secs: u64,
    pub engine: String,
    pub model: String,
    /// Measured transcription latency (ms) with the model kept resident.
    pub resident_ms: u64,
    /// Measured transcription latency (ms) with per-utterance subprocess isolation.
    pub isolated_ms: u64,
    /// Peak resident set size (MB) observed while resident, when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resident_rss_mb: Option<u64>,
    /// Idle resident set size (MB) after an isolated run exits, when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub isolated_idle_rss_mb: Option<u64>,
    /// Duration of the synthetic local audio clip used for the measurement (ms).
    pub sample_duration_ms: u64,
    pub notes: String,
}

impl AdvisorState {
    /// Load state from `path`, returning an empty state if the file does not
    /// exist or cannot be parsed. Never mutates disk.
    pub fn load(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    /// Persist state atomically to `path`.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("create {}: {e}", parent.display()))?;
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| format!("serialize advisor state: {e}"))?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, json).map_err(|e| format!("write {}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, path).map_err(|e| format!("rename {}: {e}", path.display()))?;
        Ok(())
    }

    /// Record a permanent dismissal or timed snooze for `id` with its current
    /// `evidence_fingerprint`. Replaces any older entry for the same `id`.
    pub fn dismiss(
        &mut self,
        id: &str,
        evidence_fingerprint: &str,
        now_secs: u64,
        snooze_days: Option<u64>,
    ) {
        self.dismissed.retain(|e| e.id != id);
        let snooze_until_epoch_secs =
            snooze_days.map(|days| now_secs.saturating_add(days.saturating_mul(86_400)));
        self.dismissed.push(DismissedEntry {
            id: id.to_string(),
            evidence_fingerprint: evidence_fingerprint.to_string(),
            dismissed_at_epoch_secs: now_secs,
            snooze_until_epoch_secs,
        });
    }

    /// Remove any dismissal/snooze for `id`.
    pub fn undismiss(&mut self, id: &str) -> bool {
        let before = self.dismissed.len();
        self.dismissed.retain(|e| e.id != id);
        self.dismissed.len() != before
    }

    /// Find an active dismissal/snooze entry for `(id, fingerprint)` at `now_secs`.
    pub fn active_dismissal(
        &self,
        id: &str,
        fingerprint: &str,
        now_secs: u64,
    ) -> Option<&DismissedEntry> {
        self.dismissed
            .iter()
            .find(|e| e.suppresses(id, fingerprint, now_secs))
    }

    /// Clear any stored local benchmark measurement.
    pub fn clear_benchmark(&mut self) -> bool {
        self.benchmark.take().is_some()
    }

    /// Record that the user interacted with (or was prompted by) a tray nudge
    /// for `(id, fingerprint)`, incrementing its `prompt_count` and returning
    /// the updated count.
    ///
    /// If `fingerprint` changed since the last entry for `id`, the counter
    /// resets to `1` and `dismissed` resets to `false` so genuinely new issues
    /// or offers resurface cleanly.
    pub fn record_tray_prompt(&mut self, id: &str, fingerprint: &str, now_secs: u64) -> u8 {
        if let Some(entry) = self
            .tray_nudges
            .iter_mut()
            .find(|e| e.id == id && e.fingerprint == fingerprint)
        {
            entry.prompt_count = entry.prompt_count.saturating_add(1);
            entry.last_prompted_at_epoch_secs = now_secs;
            return entry.prompt_count;
        }
        self.tray_nudges.retain(|e| e.id != id);
        self.tray_nudges.push(TrayNudgeEntry {
            id: id.to_string(),
            fingerprint: fingerprint.to_string(),
            prompt_count: 1,
            dismissed: false,
            last_prompted_at_epoch_secs: now_secs,
        });
        1
    }

    /// Explicitly dismiss a tray nudge for `(id, fingerprint)`.
    pub fn dismiss_tray_nudge(&mut self, id: &str, fingerprint: &str, now_secs: u64) {
        if let Some(entry) = self
            .tray_nudges
            .iter_mut()
            .find(|e| e.id == id && e.fingerprint == fingerprint)
        {
            entry.dismissed = true;
            entry.last_prompted_at_epoch_secs = now_secs;
            return;
        }
        self.tray_nudges.retain(|e| e.id != id);
        self.tray_nudges.push(TrayNudgeEntry {
            id: id.to_string(),
            fingerprint: fingerprint.to_string(),
            prompt_count: 0,
            dismissed: true,
            last_prompted_at_epoch_secs: now_secs,
        });
    }

    /// Whether the tray nudge for `(id, fingerprint)` should stay quiet.
    ///
    /// Returns `true` when explicitly dismissed OR when `max_prompts > 0` and
    /// `prompt_count >= max_prompts`. Pass `max_prompts = 0` for urgent
    /// breakage that should stay visible until fixed or explicitly dismissed.
    pub fn is_tray_nudge_quiet(&self, id: &str, fingerprint: &str, max_prompts: u8) -> bool {
        let Some(entry) = self
            .tray_nudges
            .iter()
            .find(|e| e.id == id && e.fingerprint == fingerprint)
        else {
            return false;
        };
        if entry.dismissed {
            return true;
        }
        max_prompts > 0 && entry.prompt_count >= max_prompts
    }

    /// Current prompt count for `(id, fingerprint)`, or `0` if unseen or
    /// invalidated by a fingerprint change.
    pub fn tray_nudge_prompt_count(&self, id: &str, fingerprint: &str) -> u8 {
        self.tray_nudges
            .iter()
            .find(|e| e.id == id && e.fingerprint == fingerprint)
            .map(|e| e.prompt_count)
            .unwrap_or(0)
    }

    /// Clear any recorded prompt/dismissal state for `id`.
    pub fn clear_tray_nudge(&mut self, id: &str) -> bool {
        let before = self.tray_nudges.len();
        self.tray_nudges.retain(|e| e.id != id);
        self.tray_nudges.len() != before
    }

    /// Record that the user completed Guided Voice Calibration.
    pub fn mark_calibrated(&mut self, now_secs: u64) {
        self.calibrated_at_epoch_secs = Some(now_secs);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_tray_prompt_visible_at_zero_and_one_quiet_at_two() {
        let mut state = AdvisorState::default();
        let id = "tray.advisor_suggestions";
        let fp = "abc123";

        // 0 prompts: visible
        assert_eq!(state.tray_nudge_prompt_count(id, fp), 0);
        assert!(!state.is_tray_nudge_quiet(id, fp, DEFAULT_MAX_TRAY_PROMPTS));

        // 1 prompt: still visible
        assert_eq!(state.record_tray_prompt(id, fp, 1_000), 1);
        assert_eq!(state.tray_nudge_prompt_count(id, fp), 1);
        assert!(!state.is_tray_nudge_quiet(id, fp, DEFAULT_MAX_TRAY_PROMPTS));

        // 2 prompts: automatically quiet
        assert_eq!(state.record_tray_prompt(id, fp, 2_000), 2);
        assert_eq!(state.tray_nudge_prompt_count(id, fp), 2);
        assert!(state.is_tray_nudge_quiet(id, fp, DEFAULT_MAX_TRAY_PROMPTS));

        // Further prompts remain quiet
        assert_eq!(state.record_tray_prompt(id, fp, 3_000), 3);
        assert!(state.is_tray_nudge_quiet(id, fp, DEFAULT_MAX_TRAY_PROMPTS));
    }

    #[test]
    fn dismiss_tray_nudge_immediately_quiets() {
        let mut state = AdvisorState::default();
        let id = "tray.model_update";
        let fp = "offer-v1";

        assert!(!state.is_tray_nudge_quiet(id, fp, DEFAULT_MAX_TRAY_PROMPTS));
        state.dismiss_tray_nudge(id, fp, 1_000);
        assert!(state.is_tray_nudge_quiet(id, fp, DEFAULT_MAX_TRAY_PROMPTS));
        // Even urgent (max_prompts = 0) respects explicit dismissal.
        assert!(state.is_tray_nudge_quiet(id, fp, 0));
    }

    #[test]
    fn urgent_nudge_never_auto_quiets_from_prompt_count() {
        let mut state = AdvisorState::default();
        let id = "tray.upgrade_urgent";
        let fp = "retired-moonshine";

        for i in 1..=5 {
            assert_eq!(state.record_tray_prompt(id, fp, i * 100), i as u8);
            assert!(!state.is_tray_nudge_quiet(id, fp, 0));
        }

        state.dismiss_tray_nudge(id, fp, 600);
        assert!(state.is_tray_nudge_quiet(id, fp, 0));
    }

    #[test]
    fn tray_nudge_resurfaces_only_when_fingerprint_changes() {
        let mut state = AdvisorState::default();
        let id = "tray.advisor_suggestions";

        // Quiet via prompt count on fp1
        state.record_tray_prompt(id, "fp1", 100);
        state.record_tray_prompt(id, "fp1", 200);
        assert!(state.is_tray_nudge_quiet(id, "fp1", DEFAULT_MAX_TRAY_PROMPTS));

        // Different fingerprint resurfaces cleanly
        assert!(!state.is_tray_nudge_quiet(id, "fp2", DEFAULT_MAX_TRAY_PROMPTS));
        assert_eq!(state.tray_nudge_prompt_count(id, "fp2"), 0);

        // Recording a prompt on fp2 replaces the old entry and starts at 1
        assert_eq!(state.record_tray_prompt(id, "fp2", 300), 1);
        assert_eq!(state.tray_nudges.len(), 1);
        assert!(!state.is_tray_nudge_quiet(id, "fp2", DEFAULT_MAX_TRAY_PROMPTS));

        // Dismiss on fp2, then verify fp3 resurfaces
        state.dismiss_tray_nudge(id, "fp2", 400);
        assert!(state.is_tray_nudge_quiet(id, "fp2", DEFAULT_MAX_TRAY_PROMPTS));
        assert!(!state.is_tray_nudge_quiet(id, "fp3", DEFAULT_MAX_TRAY_PROMPTS));
    }

    #[test]
    fn older_advisor_json_without_tray_nudges_deserializes_cleanly() {
        let legacy_json = r#"{
            "dismissed": [
                {
                    "id": "output.kde-wayland-driver",
                    "evidence_fingerprint": "deadbeef",
                    "dismissed_at_epoch_secs": 1700000000
                }
            ]
        }"#;
        let state: AdvisorState = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(state.dismissed.len(), 1);
        assert!(state.tray_nudges.is_empty());
        assert!(state.calibrated_at_epoch_secs.is_none());

        // Round-trip save/load preserves tray_nudges and calibration timestamp
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("advisor.json");
        let mut updated = state;
        updated.record_tray_prompt("tray.calibrate", "calibrate:v1", 1_750_000_001);
        updated.dismiss_tray_nudge("tray.model_update", "fp-offer", 1_750_000_002);
        updated.mark_calibrated(1_750_000_003);
        updated.save(&path).unwrap();

        let reloaded = AdvisorState::load(&path);
        assert_eq!(reloaded, updated);
        assert_eq!(reloaded.tray_nudges.len(), 2);
        assert_eq!(reloaded.calibrated_at_epoch_secs, Some(1_750_000_003));
    }
}
