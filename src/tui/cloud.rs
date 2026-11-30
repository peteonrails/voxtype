//! Cloud page (Option B): grouped provider list, shared state words,
//! explicit `d` to dictate with Cloud, and masked API key input saved via
//! `voxtype keys set <id>` over stdin only.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Paragraph},
    Frame,
};

use super::app::{Action, App};
use super::common::FormRowSpec;
use super::config_editor::ConfigEditor;
use super::theme;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderGroup {
    OwnAccount,
    WhisperServices,
}

#[derive(Debug, Clone, Copy)]
pub struct CloudProvider {
    pub id: &'static str,
    pub label: &'static str,
    pub engine: &'static str,
    pub preset: Option<&'static str>,
    pub group: ProviderGroup,
    pub summary: &'static str,
    pub env_vars: &'static [&'static str],
}

pub const CLOUD_PROVIDERS: &[CloudProvider] = &[
    CloudProvider {
        id: "deepgram",
        label: "Deepgram",
        engine: "deepgram",
        preset: None,
        group: ProviderGroup::OwnAccount,
        summary: "streams as you talk",
        env_vars: &["VOXTYPE_DEEPGRAM_API_KEY", "DEEPGRAM_API_KEY"],
    },
    CloudProvider {
        id: "elevenlabs",
        label: "ElevenLabs",
        engine: "elevenlabs",
        preset: None,
        group: ProviderGroup::OwnAccount,
        summary: "streams as you talk",
        env_vars: &["VOXTYPE_ELEVENLABS_API_KEY", "ELEVENLABS_API_KEY"],
    },
    CloudProvider {
        id: "soniox",
        label: "Soniox",
        engine: "soniox",
        preset: None,
        group: ProviderGroup::OwnAccount,
        summary: "streams as you talk",
        env_vars: &["VOXTYPE_SONIOX_API_KEY", "SONIOX_API_KEY"],
    },
    CloudProvider {
        id: "assemblyai",
        label: "AssemblyAI",
        engine: "assemblyai",
        preset: None,
        group: ProviderGroup::OwnAccount,
        summary: "batch",
        env_vars: &["VOXTYPE_ASSEMBLYAI_API_KEY", "ASSEMBLYAI_API_KEY"],
    },
    CloudProvider {
        id: "xai",
        label: "xAI",
        engine: "xai",
        preset: None,
        group: ProviderGroup::OwnAccount,
        summary: "batch",
        env_vars: &["VOXTYPE_XAI_API_KEY", "XAI_API_KEY"],
    },
    CloudProvider {
        id: "groq",
        label: "Groq",
        engine: "remote",
        preset: Some("groq"),
        group: ProviderGroup::WhisperServices,
        summary: "Whisper API",
        env_vars: &["VOXTYPE_GROQ_API_KEY", "GROQ_API_KEY"],
    },
    CloudProvider {
        id: "openai",
        label: "OpenAI",
        engine: "remote",
        preset: Some("openai"),
        group: ProviderGroup::WhisperServices,
        summary: "Whisper API",
        env_vars: &["VOXTYPE_OPENAI_API_KEY", "OPENAI_API_KEY"],
    },
    CloudProvider {
        id: "together",
        label: "Together",
        engine: "remote",
        preset: Some("together"),
        group: ProviderGroup::WhisperServices,
        summary: "Whisper API",
        env_vars: &["VOXTYPE_TOGETHER_API_KEY", "TOGETHER_API_KEY"],
    },
    CloudProvider {
        id: "mistral",
        label: "Mistral",
        engine: "remote",
        preset: Some("mistral"),
        group: ProviderGroup::WhisperServices,
        summary: "Voxtral API",
        env_vars: &["VOXTYPE_MISTRAL_API_KEY", "MISTRAL_API_KEY"],
    },
    CloudProvider {
        id: "custom",
        label: "Your own server",
        engine: "remote",
        preset: None,
        group: ProviderGroup::WhisperServices,
        summary: "OpenAI-compatible endpoint",
        env_vars: &["VOXTYPE_WHISPER_API_KEY"],
    },
];

pub struct CloudState {
    pub dictation_source: String,
    pub local_engine: String,
    pub selected: usize,
    pub cursor: usize,
    /// Masked API key input buffer; never echoed or logged.
    pub editing_key: Option<String>,
    pub dirty_since_load: bool,
    pub note: Option<String>,
    editor: ConfigEditor,
}

impl CloudState {
    pub fn load() -> Result<Self, String> {
        let editor = ConfigEditor::load().map_err(|e| e.to_string())?;
        Ok(Self::from_editor(editor))
    }

    pub fn from_editor(editor: ConfigEditor) -> Self {
        let dictation_source = editor
            .get_string("dictation", "source")
            .unwrap_or_else(|| "local".to_string());
        let local_engine = editor
            .get_string("dictation", "local_engine")
            .or_else(|| editor.get_string("", "engine"))
            .unwrap_or_else(|| "whisper".to_string());
        let cloud_engine = editor
            .get_string("dictation", "cloud_engine")
            .unwrap_or_default();
        let preset = editor
            .get_string("whisper", "remote_provider")
            .unwrap_or_default();
        let selected = CLOUD_PROVIDERS
            .iter()
            .position(|p| {
                if p.engine == "remote" {
                    cloud_engine == "remote" && p.preset.unwrap_or("") == preset
                } else {
                    p.engine == cloud_engine
                }
            })
            .unwrap_or(0);
        Self {
            dictation_source,
            local_engine,
            selected,
            cursor: selected,
            editing_key: None,
            dirty_since_load: false,
            note: None,
            editor,
        }
    }

    pub fn selected_provider(&self) -> &'static CloudProvider {
        &CLOUD_PROVIDERS[self.selected.min(CLOUD_PROVIDERS.len() - 1)]
    }

    pub fn local_label(&self) -> String {
        let name = self.local_engine.trim();
        if name.is_empty() {
            "Local".to_string()
        } else {
            let mut chars = name.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => "Local".to_string(),
            }
        }
    }

    pub fn toggle_source(&mut self) {
        self.dictation_source = if self.dictation_source == "cloud" {
            "local".to_string()
        } else {
            "cloud".to_string()
        };
        self.dirty_since_load = true;
    }

    pub fn use_cloud_now(&mut self) {
        self.dictation_source = "cloud".to_string();
        self.dirty_since_load = true;
        self.note = Some(format!(
            "Switched dictation to Cloud ({}). Press s to save.",
            self.selected_provider().label
        ));
    }

    pub fn save(&mut self) -> Result<(), String> {
        let p = self.selected_provider();
        self.editor
            .set_string("dictation", "source", &self.dictation_source);
        self.editor
            .set_string("dictation", "cloud_engine", p.engine);
        if let Some(preset) = p.preset {
            self.editor.set_string("whisper", "remote_provider", preset);
        }
        self.editor.save().map_err(|e| e.to_string())?;
        self.dirty_since_load = false;
        Ok(())
    }
}

fn default_key_path(id: &str) -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| dirs::home_dir().map(|h| h.join(".config")))?;
    Some(base.join("voxtype").join("keys").join(id))
}

pub fn provider_ready(p: &CloudProvider) -> bool {
    for var in p.env_vars {
        if std::env::var(var).is_ok_and(|v| !v.trim().is_empty()) {
            return true;
        }
    }
    default_key_path(p.id).is_some_and(|path| path.is_file())
}

pub fn state_word(p: &CloudProvider) -> &'static str {
    if provider_ready(p) {
        "Ready"
    } else if p.id == "custom" {
        "Not set up"
    } else {
        "Needs a key"
    }
}

/// Save a pasted key via `voxtype keys set <id>` over stdin only.
fn save_key_via_stdin(id: &str, key: &str) -> Result<String, String> {
    let bin = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("voxtype"));
    let mut child = Command::new(bin)
        .args(["keys", "set", id])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Could not run voxtype keys set: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(key.as_bytes())
            .and_then(|_| stdin.write_all(b"\n"))
            .map_err(|e| format!("Could not write key to stdin: {e}"))?;
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("Waiting for voxtype keys set: {e}"))?;
    if out.status.success() {
        Ok(format!("Saved key for {id}."))
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if err.is_empty() {
            format!("voxtype keys set exited {}", out.status)
        } else {
            err
        })
    }
}

pub fn rows(state: &CloudState) -> Vec<FormRowSpec> {
    let p = state.selected_provider();
    let row = FormRowSpec::new(
        false,
        "Provider",
        format!("{} ({})", p.label, state_word(p)),
    );
    if crate::config::schema::find_key("dictation.cloud_engine").is_some() {
        vec![row.key("dictation.cloud_engine")]
    } else {
        vec![row]
    }
}

pub fn handle_key(app: &mut App, key: KeyEvent) -> Action {
    let Some(state) = app.cloud.as_mut() else {
        return Action::None;
    };
    if let Some(ref mut buf) = state.editing_key {
        match key.code {
            KeyCode::Esc => {
                buf.clear();
                state.editing_key = None;
            }
            KeyCode::Backspace => {
                buf.pop();
            }
            KeyCode::Enter => {
                let value = std::mem::take(buf);
                state.editing_key = None;
                let id = state.selected_provider().id;
                let trimmed = value.trim();
                if !trimmed.is_empty() {
                    match save_key_via_stdin(id, trimmed) {
                        Ok(msg) => state.note = Some(msg),
                        Err(err) => state.note = Some(err),
                    }
                }
            }
            KeyCode::Char(c) => {
                buf.push(c);
            }
            _ => {}
        }
        return Action::None;
    }

    match key.code {
        KeyCode::Up | KeyCode::Char('k') => {
            if state.cursor > 0 {
                state.cursor -= 1;
            }
        }
        KeyCode::Down | KeyCode::Char('j') => {
            if state.cursor + 1 < CLOUD_PROVIDERS.len() {
                state.cursor += 1;
            }
        }
        KeyCode::Char(' ') => {
            state.selected = state.cursor;
            state.dirty_since_load = true;
            state.note = None;
        }
        KeyCode::Char('d') => {
            state.selected = state.cursor;
            state.use_cloud_now();
        }
        KeyCode::Enter => {
            state.selected = state.cursor;
            state.editing_key = Some(String::new());
            state.note = None;
        }
        _ => {}
    }
    Action::None
}

pub fn render(f: &mut Frame, area: Rect, app: &App) {
    let block = Block::default()
        .title(" Cloud ")
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(theme::border());
    let inner = block.inner(area);
    f.render_widget(block, area);

    let Some(state) = app.cloud.as_ref() else {
        f.render_widget(Paragraph::new("Could not load config."), inner);
        return;
    };

    let mut lines: Vec<Line> = Vec::new();
    let sel = state.selected_provider();
    let status_line = if state.dictation_source == "cloud" {
        format!("  Dictating with Cloud ({}).", sel.label)
    } else {
        format!(
            "  Not in use. Dictation uses Local ({}).",
            state.local_label()
        )
    };
    lines.push(Line::from(Span::styled(status_line, theme::muted())));
    lines.push(Line::raw(""));

    let mut last_group = None;
    for (idx, p) in CLOUD_PROVIDERS.iter().enumerate() {
        if last_group != Some(p.group) {
            let header = match p.group {
                ProviderGroup::OwnAccount => "  Your own account",
                ProviderGroup::WhisperServices => "  Whisper services",
            };
            if last_group.is_some() {
                lines.push(Line::raw(""));
            }
            lines.push(Line::from(Span::styled(header, theme::heading())));
            last_group = Some(p.group);
        }
        let focused = idx == state.cursor;
        let picked = idx == state.selected;
        let caret = if focused { "›" } else { " " };
        let bullet = if picked { "●" } else { "○" };
        let word = state_word(p);
        let style = if focused {
            theme::accent().add_modifier(Modifier::BOLD)
        } else {
            Style::default()
        };
        lines.push(Line::from(vec![
            Span::styled(format!(" {caret} {bullet} {:<16}", p.label), style),
            Span::styled(
                format!(" {:<13}", word),
                if word == "Ready" {
                    theme::ok()
                } else {
                    theme::muted()
                },
            ),
            Span::styled(format!(" {}", p.summary), theme::muted()),
        ]));
        if picked {
            if let Some(ref buf) = state.editing_key {
                let stars = "*".repeat(buf.chars().count());
                lines.push(Line::from(vec![
                    Span::styled("       API key       ", theme::muted()),
                    Span::styled(
                        format!("[{stars}_]  Enter saves, Esc cancels"),
                        theme::accent(),
                    ),
                ]));
            } else {
                let key_hint = if provider_ready(p) {
                    "Saved   Enter replaces"
                } else {
                    "Enter pastes key (saved via stdin)"
                };
                lines.push(Line::from(Span::styled(
                    format!("       API key       {key_hint}"),
                    theme::muted(),
                )));
            }
        }
    }

    lines.push(Line::raw(""));
    if let Some(ref note) = state.note {
        lines.push(Line::from(Span::styled(
            format!("  {note}"),
            theme::accent(),
        )));
    } else {
        lines.push(Line::from(Span::styled(
            "  Space picks provider. d dictates with Cloud. Enter edits key.",
            theme::muted(),
        )));
    }

    f.render_widget(Paragraph::new(lines), inner);
}
