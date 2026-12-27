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
}
