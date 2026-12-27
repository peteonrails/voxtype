//! Basics: the handful of settings most people change, on the first page.
//!
//! Every row is a setting that lives on another page (Engine, Hotkey,
//! Output, On-screen display). Basics doesn't keep its own copy: it finds
//! that page's row by config key, shows it, and passes keys to that page
//! with its cursor on the same setting, so a change made here is the change
//! on that page. Labels can change; keys can't.
//!
//! Below them, problems that stop dictation from working appear as rows
//! too, each fixed with Enter.

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    layout::Rect,
    text::{Line, Span},
    Frame,
};

use super::app::{Action, App};
use super::common::{self, FormRowSpec};
use super::section::Section;
use super::theme;
use super::{engine, hotkey, osd_section, output_section};

/// Which setting a Basics row shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Want {
    /// The row for this config key.
    Key(&'static str),
    /// The configured engine's model, whose key depends on the engine.
    EngineModel,
}

/// One row on Basics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Row {
    /// Option B Dictation switch: Local (<engine>) / Cloud (<provider>).
    Dictation,
    /// A setting owned by another page, found there by config key.
    Setting(Section, Want),
    /// Leftover 1.x binaries, shims, or systemd overrides detected.
    LegacyCleanup,
    /// Configured 1.x non-GGUF model or deprecated quantization needs migration.
    MigrateModels,
    /// The configured model isn't downloaded.
    Download,
}

const SETTINGS: &[(Section, Want)] = &[
    (Section::Hotkey, Want::Key("hotkey.key")),
    (Section::Hotkey, Want::Key("hotkey.mode")),
    (Section::Output, Want::Key("output.mode")),
    (Section::Osd, Want::Key("osd.enabled")),
];

fn has_model_migration(app: &App) -> bool {
    app.upgrade_status.as_ref().is_some_and(|status| {
        status.offers.iter().any(|o| !o.declined)
            || status.removal_notice.is_some()
            || !status.profile_offers.is_empty()
    })
}

fn row_list(app: &App) -> Vec<Row> {
    let mut list = vec![Row::Dictation];
    let cloud_selected = app
        .cloud
        .as_ref()
        .is_some_and(|c| c.dictation_source == "cloud");
    if cloud_selected {
        list.push(Row::Setting(
            Section::Cloud,
            Want::Key("dictation.cloud_engine"),
        ));
    } else {
        list.push(Row::Setting(Section::Engine, Want::EngineModel));
    }
    list.extend(
        SETTINGS
            .iter()
            .map(|(section, want)| Row::Setting(*section, *want)),
    );
    if !app.legacy_report.is_empty() {
        list.push(Row::LegacyCleanup);
    }
    if has_model_migration(app) {
        list.push(Row::MigrateModels);
    }
    if app.missing_model.is_some() {
        list.push(Row::Download);
    }
    list
}

fn current(app: &App) -> Row {
    let list = row_list(app);
    list[app.basics_cursor.min(list.len() - 1)]
}

/// The page that owns the setting under the cursor, so keys and the
/// "typing a value" state go to it.
pub fn target_section(app: &App) -> Section {
    match current(app) {
        Row::Dictation => Section::Cloud,
        Row::Setting(section, _) => section,
        Row::LegacyCleanup | Row::MigrateModels | Row::Download => Section::Basics,
    }
}

/// True when the cursor is on a problem row, where Enter fixes it.
pub fn on_problem_row(app: &App) -> bool {
    matches!(
        current(app),
        Row::LegacyCleanup | Row::MigrateModels | Row::Download
    )
}

/// The config key `want` names now: the engine's model key follows the
/// engine on the Engine page, saved or not.
fn want_key(app: &App, want: Want) -> Option<&'static str> {
    match want {
        Want::Key(key) => Some(key),
        Want::EngineModel => app.engine.as_ref().and_then(engine::model_key),
    }
}

/// The owning page's row for `want`, if that page loaded.
fn setting_row(app: &App, section: Section, want: Want) -> Option<FormRowSpec> {
    let key = want_key(app, want)?;
    app.section_rows(section)?
        .into_iter()
        .find(|r| r.key == Some(key))
}

/// What a row reads as when its page couldn't load.
fn fallback_label(want: Want) -> &'static str {
    match want {
        Want::Key(key) => crate::config::schema::label(key),
        Want::EngineModel => "Model",
    }
}

pub fn rows(app: &App) -> Vec<FormRowSpec> {
    let cursor = app.basics_cursor;
    row_list(app)
        .into_iter()
        .enumerate()
        .map(|(i, row)| {
            let focused = i == cursor;
            match row {
                Row::Dictation => {
                    let (local_lbl, cloud_lbl, is_cloud) = if let Some(c) = app.cloud.as_ref() {
                        (
                            c.local_label(),
                            c.selected_provider().label.to_string(),
                            c.dictation_source == "cloud",
                        )
                    } else {
                        ("Local".to_string(), "Cloud".to_string(), false)
                    };
                    let val = if is_cloud {
                        format!("○ Local ({local_lbl})  ● Cloud ({cloud_lbl})")
                    } else {
                        format!("● Local ({local_lbl})  ○ Cloud ({cloud_lbl})")
                    };
                    let row = FormRowSpec::new(focused, "Dictation", val);
                    if crate::config::schema::find_key("dictation.source").is_some() {
                        row.key("dictation.source")
                    } else {
                        row
                    }
                }
                Row::Setting(section, want) => {
                    let missing = if app.engine.is_some() && want == Want::EngineModel {
                        // A cloud engine has no model to pick here.
                        "Set by the engine"
                    } else {
                        "Can't read"
                    };
                    let mut spec = setting_row(app, section, want).unwrap_or_else(|| {
                        FormRowSpec::new(false, fallback_label(want), missing).dimmed(true)
                    });
                    spec.focused = focused;
                    // With the listener off the key does nothing; say what
                    // starts dictation instead.
                    if want == Want::Key("hotkey.key")
                        && app.hotkey.as_ref().is_some_and(|h| !h.enabled)
                    {
                        spec.value = "Your desktop's shortcut".to_string();
                    }
                    spec
                }
                Row::LegacyCleanup => {
                    let count = app.legacy_report.artifacts.len();
                    FormRowSpec::new(focused, "1.x cleanup", format!("{count} stale artifact(s)"))
                        .attention()
                }
                Row::MigrateModels => {
                    let label = if app
                        .upgrade_status
                        .as_ref()
                        .is_some_and(|s| s.removal_notice.is_some())
                    {
                        "1.x model needs migration"
                    } else {
                        "Model upgrade available"
                    };
                    FormRowSpec::new(focused, "Model migration", label).attention()
                }
                Row::Download => {
                    FormRowSpec::new(focused, "Model file", "Not downloaded").attention()
                }
            }
        })
        .collect()
}

/// Unsaved markers: a setting row is changed when its own page says so.
pub fn modified(app: &App, rows: &[FormRowSpec]) -> Vec<bool> {
    row_list(app)
        .into_iter()
        .take(rows.len())
        .map(|row| match row {
            Row::Setting(section, want) => setting_row(app, section, want)
                .is_some_and(|own| app.row_modified(section, &own.label, &own.value)),
            _ => false,
        })
        .collect()
}

fn description(app: &App) -> Vec<Line<'static>> {
    let text = |s: &str| Line::from(s.to_string());
    match current(app) {
        Row::Dictation => vec![
            text("Where speech becomes text. Local runs on this computer; Cloud sends audio to your provider."),
            text("A profile can use the other one from its own shortcut."),
        ],
        Row::Setting(_, Want::Key("engine")) => {
            let mut lines = vec![text("The engine turns your speech into text.")];
            if let Some(state) = &app.engine {
                lines.push(text(engine::engine_summary(&state.engine)));
                if let Some((blocked, note)) = engine::engine_switch_note(state) {
                    lines.push(Line::from(Span::styled(
                        note,
                        if blocked {
                            theme::error()
                        } else {
                            theme::warn()
                        },
                    )));
                }
            }
            lines
        }
        Row::Setting(_, Want::EngineModel) => {
            let mut lines = vec![text("Larger models are more accurate and slower.")];
            if let Some(state) = &app.engine {
                if let Some(model) = setting_row(app, Section::Engine, Want::EngineModel) {
                    let family = crate::model_catalog::model_family(&state.engine, &model.value);
                    lines.push(text(&format!(
                        "Backend: {} ({}) · Family: {}",
                        crate::model_catalog::LOCAL_BACKEND_LABEL,
                        crate::model_catalog::LOCAL_BACKEND_DESCRIPTION,
                        family.label
                    )));
                    lines.push(text(&engine::model_note(&state.engine, &model.value)));
                }
            }
            lines
        }
        Row::Setting(_, Want::Key("hotkey.key")) => {
            if app.hotkey.as_ref().is_some_and(|h| !h.enabled) {
                vec![text(
                    "Your desktop's own shortcut runs voxtype, because the built-in \
                     listener is off. Turn it on in Hotkey to use a key here.",
                )]
            } else {
                vec![text(
                    "The key that starts dictation. ←→ goes through common choices; \
                     Enter types any key name, such as F9 or RIGHTALT.",
                )]
            }
        }
        Row::Setting(_, Want::Key("hotkey.mode")) => vec![text(
            "Hold to talk records while the key is down. Toggle starts on one \
             press and stops on the next.",
        )],
        Row::Setting(_, Want::Key("output.mode")) => vec![text(
            "Type sends keystrokes to the focused window. Clipboard only copies \
             the text. Paste copies it and presses the paste keys. File writes \
             it to a file, set on the Output page.",
        )],
        Row::Setting(_, _) => vec![text(
            "A small overlay that shows voxtype is listening. Its look and \
             position are on the On-screen display page.",
        )],
        Row::LegacyCleanup => legacy_cleanup_lines(app),
        Row::MigrateModels => migrate_model_lines(app),
        Row::Download => {
            let model = app
                .missing_model
                .as_ref()
                .map(|m| m.model.clone())
                .unwrap_or_default();
            vec![text(&format!(
                "voxtype can't transcribe until {} is downloaded. Enter downloads \
                 it now, then restarts voxtype.",
                model
            ))]
        }
    }
}

fn legacy_cleanup_lines(app: &App) -> Vec<Line<'static>> {
    let count = app.legacy_report.artifacts.len();
    let fixable = app.legacy_report.user_fixable_count();
    let mut lines = vec![Line::from(format!(
        "Detected {count} leftover 1.x multi-binary, shim, or systemd artifact(s) \
         ({fixable} user-fixable)."
    ))];
    if fixable > 0 {
        lines.push(Line::from(
            "Enter runs `voxtype setup migrate --cleanup-binaries` for user-writable paths."
                .to_string(),
        ));
    } else {
        lines.push(Line::from(
            "Enter opens the Build & Runtime page with exact cleanup commands.".to_string(),
        ));
    }
    if let Some(first) = app.legacy_report.artifacts.first() {
        lines.push(Line::from(Span::styled(
            format!("Example: {}", first.detail),
            theme::muted(),
        )));
    }
    lines
}

fn migrate_model_lines(app: &App) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    if let Some(status) = &app.upgrade_status {
        if let Some(notice) = &status.removal_notice {
            lines.push(Line::from(Span::styled(
                notice.message.clone(),
                theme::warn(),
            )));
        }
        if let Some(offer) = status.offers.iter().find(|o| !o.declined) {
            lines.push(Line::from(format!(
                "Recommended: {} -> {}/{}",
                offer.title, offer.engine, offer.model
            )));
        }
        if !status.profile_offers.is_empty() {
            lines.push(Line::from(format!(
                "{} profile(s) also reference 1.x models.",
                status.profile_offers.len()
            )));
        }
    }
    lines.push(Line::from(
        "Enter runs `voxtype setup migrate` in the terminal (existing model files stay untouched)."
            .to_string(),
    ));
    lines
}

pub fn render(f: &mut Frame, area: Rect, app: &App) {
    common::render_form_with_guidance(f, area, app, None, &rows(app), description(app));
}

/// Put the owning page's cursor on the setting under Basics' cursor, so
/// the keys passed to it act on that setting.
fn focus_owner(app: &mut App) {
    let Row::Setting(section, want) = current(app) else {
        return;
    };
    let Some(key) = want_key(app, want) else {
        return;
    };
    match section {
        Section::Engine => {
            if let Some(s) = app.engine.as_mut() {
                engine::focus_key(s, key);
            }
        }
        Section::Hotkey => {
            if let Some(s) = app.hotkey.as_mut() {
                hotkey::focus_key(s, key);
            }
        }
        Section::Output => {
            if let Some(s) = app.output.as_mut() {
                output_section::focus_key(s, key);
            }
        }
        Section::Osd => {
            if let Some(s) = app.osd.as_mut() {
                osd_section::focus_key(s, key);
            }
        }
        _ => {}
    }
}

pub fn handle_key(app: &mut App, key: KeyEvent) -> Action {
    if !app.is_editing() {
        let len = row_list(app).len();
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => {
                app.basics_cursor = app.basics_cursor.saturating_sub(1);
                return Action::None;
            }
            KeyCode::Down | KeyCode::Char('j') => {
                app.basics_cursor = (app.basics_cursor + 1).min(len - 1);
                return Action::None;
            }
            // Reverting Basics reverts the pages it shows.
            KeyCode::Char('r') => {
                for_basics_pages(app);
                return Action::None;
            }
            _ => {}
        }
    }
    match current(app) {
        Row::Dictation => {
            if matches!(
                key.code,
                KeyCode::Left | KeyCode::Right | KeyCode::Char(' ') | KeyCode::Enter
            ) {
                if let Some(c) = app.cloud.as_mut() {
                    c.toggle_source();
                }
            }
            Action::None
        }
        Row::Setting(section, _) => {
            focus_owner(app);
            match section {
                Section::Engine => engine::handle_key(app, key),
                Section::Cloud => super::cloud::handle_key(app, key),
                Section::Hotkey => hotkey::handle_key(app, key),
                Section::Output => output_section::handle_key(app, key),
                Section::Osd => osd_section::handle_key(app, key),
                _ => Action::None,
            }
        }
        Row::LegacyCleanup if key.code == KeyCode::Enter => legacy_cleanup_action(app),
        Row::MigrateModels if key.code == KeyCode::Enter => Action::RunMigrate,
        Row::Download if key.code == KeyCode::Enter => match &app.missing_model {
            Some(m) => Action::DownloadModel {
                engine: m.engine.clone(),
                model: m.model.clone(),
            },
            None => Action::None,
        },
        _ => Action::None,
    }
}

fn legacy_cleanup_action(app: &mut App) -> Action {
    if app.legacy_report.user_fixable_count() > 0 {
        Action::CleanupLegacyBinaries
    } else {
        app.build_cursor = super::build::Row::ALL
            .iter()
            .position(|r| *r == super::build::Row::LegacyArtifacts)
            .unwrap_or(0);
        app.jump_to_section(Section::Build);
        Action::None
    }
}

fn for_basics_pages(app: &mut App) {
    if let Some(s) = app.engine.as_mut().filter(|s| s.dirty_since_load) {
        s.reset();
    }
    if let Some(s) = app.hotkey.as_mut().filter(|s| s.dirty_since_load) {
        s.reset();
    }
    if let Some(s) = app.output.as_mut().filter(|s| s.dirty_since_load) {
        s.reset();
    }
    if let Some(s) = app.osd.as_mut().filter(|s| s.dirty_since_load) {
        s.reset();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basics_lists_the_six_settings_first() {
        let keys: Vec<Want> = SETTINGS.iter().map(|(_, w)| *w).collect();
        assert_eq!(
            keys,
            [
                Want::Key("hotkey.key"),
                Want::Key("hotkey.mode"),
                Want::Key("output.mode"),
                Want::Key("osd.enabled"),
            ]
        );
    }
}
