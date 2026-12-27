//! Configuration Health page in `voxtype configure` (#1016).
//!
//! Reads the exact same [`AdvisorReport`] as `voxtype advise --json` and the
//! graphical settings health view. Opening this page never mutates config,
//! starts downloads, or records audio.

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    layout::Rect,
    text::{Line, Span},
    widgets::{Paragraph, Wrap},
    Frame,
};

use crate::advisor::{
    self, apply_suggestion, default_state_path, gather_input, now_epoch_secs, preview_suggestion,
    undo_last, AdvisorReport, AdvisorState, CliOverrides, DaemonActivity,
};
use crate::config;

use super::app::{Action, App};
use super::common::{self, FeedbackLevel};
use super::theme;

/// Load the current advisor report for the TUI's active config path without
/// mutating anything.
pub fn load_report() -> AdvisorReport {
    let config_path = super::config_editor::tui_config_path();
    let cfg = config::load_config(config_path.as_deref()).unwrap_or_default();
    let state_path = default_state_path();
    let input = gather_input(
        &cfg,
        config_path.as_deref(),
        &CliOverrides::default(),
        &state_path,
    );
    advisor::analyze(&input, false)
}

pub fn handle_key(app: &mut App, key: KeyEvent) -> Action {
    if app.health.is_none() {
        app.health = Some(load_report());
    }
    let count = app.health.as_ref().map_or(0, |r| r.suggestions.len());

    match key.code {
        KeyCode::Up | KeyCode::Char('k') => {
            if app.health_cursor > 0 {
                app.health_cursor -= 1;
                app.health_preview = false;
            }
        }
        KeyCode::Down | KeyCode::Char('j') => {
            if count > 0 && app.health_cursor + 1 < count {
                app.health_cursor += 1;
                app.health_preview = false;
            }
        }
        KeyCode::Char('r') => {
            app.health = Some(load_report());
            app.health_cursor = 0;
            app.health_preview = false;
            app.notice = Some((FeedbackLevel::Ok, "Refreshed configuration health".into()));
        }
        KeyCode::Char('c') => return Action::RunCalibrate,
        KeyCode::Enter => {
            let Some(suggestion) = app
                .health
                .as_ref()
                .and_then(|r| r.suggestions.get(app.health_cursor))
                .cloned()
            else {
                return Action::None;
            };
            if !suggestion.applicable {
                if suggestion.id == "binary.legacy-1x-artifacts" {
                    return Action::CleanupLegacyBinaries;
                }
                if suggestion.id == "model.onnx-to-gguf" {
                    return Action::RunMigrate;
                }
                let reason = suggestion
                    .unavailable_reason
                    .unwrap_or_else(|| "prerequisites not met".into());
                app.notice = Some((FeedbackLevel::Warn, format!("Cannot apply: {reason}")));
                return Action::None;
            }
            if !app.health_preview {
                app.health_preview = true;
                app.notice = Some((
                    FeedbackLevel::Ok,
                    "Review diff below, then press Enter again to apply (Esc to cancel)".into(),
                ));
                return Action::None;
            }
            let Some(config_path) = super::config_editor::tui_config_path() else {
                app.notice = Some((FeedbackLevel::Err, "No config path available".into()));
                return Action::None;
            };
            let cfg = config::load_config(Some(&config_path)).unwrap_or_default();
            let state_path = default_state_path();
            let activity = DaemonActivity::detect(&cfg);
            match apply_suggestion(&config_path, &state_path, &suggestion, activity) {
                Ok(outcome) => {
                    app.health_preview = false;
                    app.health = Some(load_report());
                    app.health_cursor = 0;
                    if outcome.restart_required && !outcome.restart_deferred {
                        app.restart_pending = true;
                        app.apply_saved();
                    } else if let Some(reason) = outcome.defer_reason {
                        app.notice = Some((FeedbackLevel::Warn, format!("Applied. {reason}")));
                    } else {
                        app.notice = Some((
                            FeedbackLevel::Ok,
                            format!("Applied '{}' (press u to undo)", outcome.suggestion_id),
                        ));
                    }
                }
                Err(e) => {
                    app.health_preview = false;
                    app.notice = Some((FeedbackLevel::Err, format!("Apply failed: {e}")));
                }
            }
        }
        KeyCode::Char('d') | KeyCode::Char('z') => {
            let snooze_days = if key.code == KeyCode::Char('z') {
                Some(7)
            } else {
                None
            };
            let Some(suggestion) = app
                .health
                .as_ref()
                .and_then(|r| r.suggestions.get(app.health_cursor))
                .cloned()
            else {
                return Action::None;
            };
            let state_path = default_state_path();
            let mut state = AdvisorState::load(&state_path);
            state.dismiss(
                &suggestion.id,
                &suggestion.evidence_fingerprint,
                now_epoch_secs(),
                snooze_days,
            );
            match state.save(&state_path) {
                Ok(()) => {
                    app.health_preview = false;
                    app.health = Some(load_report());
                    let new_len = app.health.as_ref().map_or(0, |r| r.suggestions.len());
                    if new_len == 0 {
                        app.health_cursor = 0;
                    } else if app.health_cursor >= new_len {
                        app.health_cursor = new_len - 1;
                    }
                    let verb = if snooze_days.is_some() {
                        "Snoozed for 7 days"
                    } else {
                        "Dismissed"
                    };
                    app.notice = Some((FeedbackLevel::Ok, format!("{verb}: {}", suggestion.id)));
                }
                Err(e) => {
                    app.notice = Some((FeedbackLevel::Err, format!("Failed to save state: {e}")));
                }
            }
        }
        KeyCode::Char('u') => {
            let config_path = super::config_editor::tui_config_path();
            let cfg = config::load_config(config_path.as_deref()).unwrap_or_default();
            let state_path = default_state_path();
            let activity = DaemonActivity::detect(&cfg);
            match undo_last(&state_path, activity) {
                Ok(outcome) => {
                    app.health_preview = false;
                    app.health = Some(load_report());
                    app.health_cursor = 0;
                    if !outcome.restart_deferred {
                        app.restart_pending = true;
                        app.apply_saved();
                    } else if let Some(reason) = outcome.defer_reason {
                        app.notice = Some((FeedbackLevel::Warn, format!("Restored. {reason}")));
                    } else {
                        app.notice = Some((
                            FeedbackLevel::Ok,
                            format!("Undid '{}'", outcome.suggestion_id),
                        ));
                    }
                }
                Err(e) => {
                    app.notice = Some((FeedbackLevel::Warn, format!("{e}")));
                }
            }
        }
        _ => {}
    }
    Action::None
}

pub fn render(f: &mut Frame, area: Rect, app: &App) {
    app.set_page_message(None);
    let block = common::pane("Health", app.content_focused());
    let inner = block.inner(area);
    f.render_widget(block, area);

    let mut lines: Vec<Line> = Vec::new();

    let Some(report) = &app.health else {
        lines.push(Line::from("Loading configuration health..."));
        f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
        return;
    };

    lines.push(Line::from(format!(
        "Engine: {} / {} ({})   Session: {}   Verified accel: {}",
        report.configured.engine,
        report.configured.model,
        report.configured.language,
        report.detected.display_server,
        report.verified_acceleration.state
    )));
    if !report.detected.probe_failures.is_empty() {
        for note in &report.detected.probe_failures {
            lines.push(Line::from(Span::styled(
                format!("! Probe note: {note}"),
                theme::warn(),
            )));
        }
    }
    lines.push(Line::from(""));

    if report.healthy && report.suggestions.is_empty() {
        lines.push(Line::from(Span::styled(
            "✓ All good — no configuration suggestions.",
            theme::ok(),
        )));
    } else {
        for (i, s) in report.suggestions.iter().enumerate() {
            let focused = i == app.health_cursor;
            let prefix = if focused { "▸ " } else { "  " };
            let est = if s.is_estimate {
                "estimate"
            } else {
                "measured"
            };
            let style = if focused {
                theme::selected()
            } else {
                theme::text()
            };
            lines.push(Line::from(Span::styled(
                format!(
                    "{prefix}[{}] {} ({}, {})",
                    s.id,
                    s.title,
                    s.confidence.label(),
                    est
                ),
                style,
            )));
            if focused {
                lines.push(Line::from(format!("    {}", s.summary)));
                lines.push(Line::from(format!("    Benefit:  {}", s.benefit)));
                lines.push(Line::from(format!("    Downside: {}", s.downside)));
                for e in &s.evidence {
                    let kind = if e.measured { "measured" } else { "estimate" };
                    lines.push(Line::from(format!(
                        "    Evidence [{} / {}]: {}",
                        e.source, kind, e.detail
                    )));
                }
                for p in &s.prerequisites {
                    let mark = if p.met { "✓" } else { "✗" };
                    lines.push(Line::from(format!("    Prereq {mark}: {}", p.description)));
                }
                if app.health_preview {
                    if let Some(path) = super::config_editor::tui_config_path() {
                        let preview = preview_suggestion(&path, s);
                        lines.push(Line::from(Span::styled(
                            "    Preview (press Enter again to apply):",
                            theme::warn(),
                        )));
                        for c in &preview.changes {
                            lines.push(Line::from(format!(
                                "      {} : {} -> {}",
                                c.key, c.from, c.to
                            )));
                        }
                    }
                } else if !s.applicable {
                    if let Some(reason) = &s.unavailable_reason {
                        lines.push(Line::from(Span::styled(
                            format!("    Cannot apply automatically: {reason}"),
                            theme::warn(),
                        )));
                    }
                }
            }
        }
    }

    if let Some(undo) = &report.undo_available {
        lines.push(Line::from(""));
        lines.push(Line::from(format!(
            "Undo available for '{}' — press u to restore previous settings.",
            undo.suggestion_id
        )));
    }
    if report.dismissed_count > 0 {
        lines.push(Line::from(format!(
            "{} dismissed/snoozed suggestion(s) hidden.",
            report.dismissed_count
        )));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        "Keys: Enter review/apply · c guided voice calibration · d dismiss · z snooze · u undo · r refresh",
        theme::muted(),
    )));

    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}
