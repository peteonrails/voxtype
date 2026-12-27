//! Safe review, atomic apply, dismiss, and undo for Configuration Advisor
//! suggestions (#1015).
//!
//! Guarantees:
//! - [`preview_suggestion`] computes the exact key diff before writing.
//! - [`apply_suggestion`] validates engine, model, backend, and language
//!   together as one atomic change, writes via [`ConfigEditor`] (preserving
//!   comments and unrelated keys), and persists an [`UndoSnapshot`] to
//!   `advisor.json` so [`undo_last`] survives restarts.
//! - Running daemon restarts are deferred whenever a dictation or meeting is
//!   active, using the same busy detection as the TUI.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::config::schema;
use crate::model_selection;
use crate::tui::ConfigEditor;

use super::state::{now_epoch_secs, AdvisorState, UndoSnapshot};
use super::{SettingChange, Suggestion};

/// Activity state of the running daemon when deciding whether a restart can
/// happen immediately or must be deferred.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DaemonActivity {
    NotRunning,
    Idle,
    RecordingDictation,
    ActiveMeeting,
    Unknown,
}

impl DaemonActivity {
    /// Probe the live daemon's activity from its lockfile and state files.
    pub fn detect(config: &crate::config::Config) -> Self {
        if !crate::daemon_status::is_daemon_running() {
            return DaemonActivity::NotRunning;
        }
        let state_text = config
            .resolve_state_file()
            .and_then(|p| std::fs::read_to_string(p).ok());
        let meeting_path = crate::config::Config::runtime_dir().join("meeting-state");
        let meeting = std::fs::read_to_string(meeting_path);
        match crate::tui::app_busy_reason(state_text.as_deref(), meeting) {
            None => DaemonActivity::Idle,
            Some(crate::tui::BusyKind::Dictation) => DaemonActivity::RecordingDictation,
            Some(crate::tui::BusyKind::Meeting) => DaemonActivity::ActiveMeeting,
            Some(crate::tui::BusyKind::Unknown) => DaemonActivity::Unknown,
        }
    }

    pub fn is_busy(self) -> bool {
        matches!(
            self,
            DaemonActivity::RecordingDictation | DaemonActivity::ActiveMeeting
        )
    }
}

#[derive(Debug, thiserror::Error)]
pub enum AdvisorError {
    #[error("suggestion '{0}' not found")]
    NotFound(String),
    #[error("suggestion '{id}' cannot be applied automatically: {reason}")]
    NotApplicable { id: String, reason: String },
    #[error("suggestion '{0}' has no config changes to apply")]
    NoChanges(String),
    #[error("validation failed (config unchanged): {0}")]
    Validation(String),
    #[error("config editor error: {0}")]
    Editor(String),
    #[error("state file error: {0}")]
    State(String),
    #[error("nothing to undo")]
    NothingToUndo,
}

/// Exact preview of what [`apply_suggestion`] will change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApplyPreview {
    pub suggestion_id: String,
    pub suggestion_title: String,
    pub config_path: String,
    pub applicable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable_reason: Option<String>,
    pub restart_required: bool,
    pub changes: Vec<SettingChange>,
}

/// Result of applying a suggestion.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApplyOutcome {
    pub suggestion_id: String,
    pub config_path: String,
    pub changes: Vec<SettingChange>,
    pub restart_required: bool,
    pub restart_deferred: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub defer_reason: Option<String>,
    pub undo_saved: bool,
}

/// Result of undoing the last applied suggestion.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UndoOutcome {
    pub suggestion_id: String,
    pub config_path: String,
    pub restored_changes: Vec<SettingChange>,
    pub restart_deferred: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub defer_reason: Option<String>,
}

/// Build an explicit review preview without touching disk.
pub fn preview_suggestion(config_path: &Path, suggestion: &Suggestion) -> ApplyPreview {
    ApplyPreview {
        suggestion_id: suggestion.id.clone(),
        suggestion_title: suggestion.title.clone(),
        config_path: config_path.display().to_string(),
        applicable: suggestion.applicable,
        unavailable_reason: suggestion.unavailable_reason.clone(),
        restart_required: suggestion.restart_required,
        changes: suggestion.changes.clone(),
    }
}

/// Validate a candidate `Config` atomically across engine, model, backend,
/// and language before committing to disk.
fn validate_candidate_atomic(candidate: &crate::config::Config) -> Result<(), AdvisorError> {
    let engine_name = candidate.engine.name();
    let model = candidate.model_name();

    model_selection::validate_backend(engine_name, model).map_err(AdvisorError::Validation)?;
    model_selection::validate_gguf_backend(candidate).map_err(AdvisorError::Validation)?;

    if candidate.engine == crate::config::TranscriptionEngine::Gguf {
        let gguf = candidate.gguf.clone().unwrap_or_default();
        model_selection::validate_gguf_choice(
            &gguf.model,
            &gguf.architecture,
            &gguf.language,
            gguf.streaming,
        )
        .map_err(AdvisorError::Validation)?;
    }

    // Reject English-only Whisper model paired with an explicit non-English language.
    if candidate.engine == crate::config::TranscriptionEngine::Whisper
        && candidate.whisper.effective_mode() == crate::config::WhisperMode::Local
        && crate::setup::model::whisper_model_english_only(model) == Some(true)
    {
        if let Some(lang) = candidate.active_language() {
            let base = lang
                .split(['-', '_'])
                .next()
                .unwrap_or(lang)
                .to_ascii_lowercase();
            if base != "en" && base != "auto" {
                return Err(AdvisorError::Validation(format!(
                    "Whisper model '{model}' is English-only and incompatible with language '{lang}'"
                )));
            }
        }
    }

    Ok(())
}

/// Apply `suggestion` to `config_path` atomically, preserving comments and
/// unrelated settings, saving an undo snapshot to `state_path`, and respecting
/// `daemon_activity` so dictation or meetings are never interrupted.
pub fn apply_suggestion(
    config_path: &Path,
    state_path: &Path,
    suggestion: &Suggestion,
    daemon_activity: DaemonActivity,
) -> Result<ApplyOutcome, AdvisorError> {
    if !suggestion.applicable {
        return Err(AdvisorError::NotApplicable {
            id: suggestion.id.clone(),
            reason: suggestion
                .unavailable_reason
                .clone()
                .unwrap_or_else(|| "prerequisites not met".into()),
        });
    }
    if suggestion.changes.is_empty() {
        return Err(AdvisorError::NoChanges(suggestion.id.clone()));
    }

    // Capture exact file text before editing for verbatim undo (comments + formatting).
    let previous_content = match std::fs::read_to_string(config_path) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => {
            return Err(AdvisorError::Editor(format!(
                "read {}: {e}",
                config_path.display()
            )))
        }
    };

    let mut editor = ConfigEditor::load_from_path(config_path.to_path_buf())
        .map_err(|e| AdvisorError::Editor(e.to_string()))?;

    // Validate and stage every change on the in-memory document first.
    for change in &suggestion.changes {
        let found = schema::find_key(&change.key).ok_or_else(|| {
            AdvisorError::Validation(format!("unknown config key '{}'", change.key))
        })?;
        let typed = schema::validate_value(found.spec(), &change.raw_value)
            .map_err(|e| AdvisorError::Validation(format!("{}: {e}", change.key)))?;
        schema::apply(&mut editor, &found, &typed);
    }

    // Parse the combined candidate config and validate engine+model+backend+language together.
    let candidate = editor
        .candidate_config()
        .map_err(|e| AdvisorError::Validation(e.to_string()))?;
    validate_candidate_atomic(&candidate)?;

    // Save undo snapshot first so a crash after write still leaves undo recoverable.
    let mut state = AdvisorState::load(state_path);
    state.last_undo = Some(UndoSnapshot {
        suggestion_id: suggestion.id.clone(),
        suggestion_title: suggestion.title.clone(),
        applied_at_epoch_secs: now_epoch_secs(),
        config_path: config_path.to_path_buf(),
        previous_content,
        changes: suggestion.changes.clone(),
    });
    state.save(state_path).map_err(AdvisorError::State)?;

    // Atomic write + post-write parse validation through ConfigEditor.
    editor
        .save()
        .map_err(|e| AdvisorError::Editor(e.to_string()))?;

    let (restart_deferred, defer_reason) =
        compute_restart_deferral(suggestion.restart_required, daemon_activity);

    Ok(ApplyOutcome {
        suggestion_id: suggestion.id.clone(),
        config_path: config_path.display().to_string(),
        changes: suggestion.changes.clone(),
        restart_required: suggestion.restart_required,
        restart_deferred,
        defer_reason,
        undo_saved: true,
    })
}

/// Restore the previous config file verbatim from the persisted [`UndoSnapshot`].
pub fn undo_last(
    state_path: &Path,
    daemon_activity: DaemonActivity,
) -> Result<UndoOutcome, AdvisorError> {
    let mut state = AdvisorState::load(state_path);
    let snapshot = state.last_undo.clone().ok_or(AdvisorError::NothingToUndo)?;

    let target: PathBuf = snapshot.config_path.clone();
    match &snapshot.previous_content {
        Some(prev) => {
            // Validate the restored text parses cleanly before overwriting.
            let _: crate::config::Config = toml::from_str(prev).map_err(|e| {
                AdvisorError::Validation(format!("undo snapshot invalid TOML: {e}"))
            })?;
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(|e| {
                    AdvisorError::Editor(format!("create {}: {e}", parent.display()))
                })?;
            }
            let tmp = target.with_extension("toml.undo.tmp");
            std::fs::write(&tmp, prev)
                .map_err(|e| AdvisorError::Editor(format!("write {}: {e}", tmp.display())))?;
            std::fs::rename(&tmp, &target)
                .map_err(|e| AdvisorError::Editor(format!("rename {}: {e}", target.display())))?;
        }
        None => {
            if target.exists() {
                std::fs::remove_file(&target).map_err(|e| {
                    AdvisorError::Editor(format!("remove {}: {e}", target.display()))
                })?;
            }
        }
    }

    state.last_undo = None;
    state.save(state_path).map_err(AdvisorError::State)?;

    let (restart_deferred, defer_reason) = compute_restart_deferral(true, daemon_activity);

    Ok(UndoOutcome {
        suggestion_id: snapshot.suggestion_id,
        config_path: target.display().to_string(),
        restored_changes: snapshot.changes,
        restart_deferred,
        defer_reason,
    })
}

fn compute_restart_deferral(
    restart_required: bool,
    activity: DaemonActivity,
) -> (bool, Option<String>) {
    if !restart_required {
        return (false, None);
    }
    match activity {
        DaemonActivity::RecordingDictation => (
            true,
            Some("Daemon is mid-dictation; restart deferred until idle.".into()),
        ),
        DaemonActivity::ActiveMeeting => (
            true,
            Some("Daemon is recording a meeting; restart deferred until the meeting ends.".into()),
        ),
        DaemonActivity::Unknown => (
            true,
            Some(
                "Could not confirm daemon is idle; restart manually with `systemctl --user \
                 restart voxtype`."
                    .into(),
            ),
        ),
        DaemonActivity::NotRunning | DaemonActivity::Idle => (false, None),
    }
}

/// Format an [`ApplyPreview`] as human-readable diff lines.
pub fn format_preview(preview: &ApplyPreview) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "Review suggestion [{}]: {}\n",
        preview.suggestion_id, preview.suggestion_title
    ));
    out.push_str(&format!("  Target config: {}\n", preview.config_path));
    if !preview.applicable {
        out.push_str(&format!(
            "  Status: cannot apply automatically ({})\n",
            preview
                .unavailable_reason
                .as_deref()
                .unwrap_or("prerequisites not met")
        ));
    }
    if preview.changes.is_empty() {
        out.push_str("  Changes: (none)\n");
    } else {
        out.push_str("  Planned changes:\n");
        for c in &preview.changes {
            out.push_str(&format!(
                "    {} : {} -> {}\n",
                c.key,
                format_json_compact(&c.from),
                format_json_compact(&c.to)
            ));
        }
    }
    if preview.restart_required {
        out.push_str(
            "  Restart: daemon restart required (deferred if recording or in a meeting)\n",
        );
    }
    out
}

fn format_json_compact(v: &Json) -> String {
    match v {
        Json::Null => "(default)".to_string(),
        other => other.to_string(),
    }
}
