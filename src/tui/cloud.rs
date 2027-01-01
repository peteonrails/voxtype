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
    Hosted,
    OwnAccount,
    WhisperServices,
}

pub const HOSTED_PROVIDER: CloudProvider = CloudProvider {
    id: "voxtype-cloud",
    label: "Voxtype Cloud",
    engine: "voxtype-cloud",
    preset: None,
    group: ProviderGroup::Hosted,
    summary: "Free: 160 min/mo, or early-tester key",
    env_vars: &["VOXTYPE_CLOUD_LICENSE_KEY"],
};

const HOSTED_MODELS: [&str; 2] = ["whisper-large-v3-turbo", "gigaam-v4"];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HostedStatus {
    pub started: bool,
    pub device_error: Option<String>,
    pub usage_line: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostedConsent {
    pub disclosure: String,
    pub short: String,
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
        id: "aiapi_network",
        label: "AI API",
        engine: "remote",
        preset: Some("aiapi_network"),
        group: ProviderGroup::WhisperServices,
        summary: "Whisper API",
        env_vars: &["VOXTYPE_AIAPI_NETWORK_API_KEY", "AIAPI_NETWORK_API_KEY"],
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
    /// Whether the hosted Voxtype Cloud slot is available (CLI has `cloud-trial`).
    pub hosted_available: bool,
    pub hosted_status: HostedStatus,
    pub hosted_consent: Option<HostedConsent>,
    pub hosted_model: String,
    pub hosted_bridge: bool,
    pub dirty_since_load: bool,
    pub note: Option<String>,
    editor: ConfigEditor,
}

impl CloudState {
    pub fn load() -> Result<Self, String> {
        let editor = ConfigEditor::load().map_err(|e| e.to_string())?;
        let mut state = Self::from_editor(editor);
        if let Some(status) = fetch_hosted_status() {
            state.enable_hosted(status);
        }
        Ok(state)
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
        let hosted_model = editor
            .get_string("voxtype-cloud", "model")
            .unwrap_or_else(|| HOSTED_MODELS[0].to_string());
        let hosted_bridge = editor.get_bool("voxtype-cloud", "bridge").unwrap_or(false);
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
            hosted_available: false,
            hosted_status: HostedStatus::default(),
            hosted_consent: None,
            hosted_model,
            hosted_bridge,
            dirty_since_load: false,
            note: None,
            editor,
        }
    }

    pub fn enable_hosted(&mut self, status: HostedStatus) {
        if !self.hosted_available {
            self.hosted_available = true;
            let cloud_engine = self
                .editor
                .get_string("dictation", "cloud_engine")
                .unwrap_or_default();
            if cloud_engine == HOSTED_PROVIDER.engine {
                self.selected = 0;
                self.cursor = 0;
            } else {
                self.selected += 1;
                self.cursor += 1;
            }
        }
        self.hosted_status = status;
    }

    pub fn providers(&self) -> Vec<&'static CloudProvider> {
        let mut list =
            Vec::with_capacity(CLOUD_PROVIDERS.len() + usize::from(self.hosted_available));
        if self.hosted_available {
            list.push(&HOSTED_PROVIDER);
        }
        list.extend(CLOUD_PROVIDERS.iter());
        list
    }

    pub fn selected_provider(&self) -> &'static CloudProvider {
        let list = self.providers();
        list[self.selected.min(list.len() - 1)]
    }

    pub fn cursor_provider(&self) -> &'static CloudProvider {
        let list = self.providers();
        list[self.cursor.min(list.len() - 1)]
    }

    pub fn local_label(&self) -> String {
        let name = self.local_engine.trim();
        if name.is_empty() || matches!(name, "whisper" | "parakeet" | "cohere" | "gguf") {
            crate::model_catalog::LOCAL_BACKEND_LABEL.to_string()
        } else {
            super::engine::display_engine(name).to_string()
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
        if self.hosted_available {
            self.editor
                .set_string("voxtype-cloud", "model", &self.hosted_model);
            self.editor
                .set_bool("voxtype-cloud", "bridge", self.hosted_bridge);
        }
        self.editor.save().map_err(|e| e.to_string())?;
        self.dirty_since_load = false;
        Ok(())
    }
}

pub fn parse_hosted_status(doc: &serde_json::Value) -> Option<HostedStatus> {
    if !doc.is_object() {
        return None;
    }
    let started = doc
        .get("license_key_source")
        .and_then(|v| v.as_str())
        .is_some_and(|s| !s.is_empty());
    let device_error = doc
        .get("device_error")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let usage_line = doc
        .get("usage")
        .filter(|v| v.is_object())
        .map(|u| {
            let rem = u
                .get("remaining_audio_seconds")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let monthly = u
                .get("monthly_audio_seconds")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let left = ((rem as f64) / 60.0).round() as u64;
            let total = if monthly > 0 {
                ((monthly as f64) / 60.0).round() as u64
            } else {
                160
            };
            let resets = u
                .get("resets_at")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            let date = resets.get(..10).unwrap_or(resets);
            if !date.is_empty() {
                format!("Free tier: {left} of {total} min left (resets {date})")
            } else {
                format!("Free tier: {left} of {total} min left")
            }
        })
        .or_else(|| started.then(|| "Free tier: started on this computer".to_string()));
    Some(HostedStatus {
        started,
        device_error,
        usage_line,
    })
}

fn fetch_hosted_status() -> Option<HostedStatus> {
    let bin = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("voxtype"));
    let out = Command::new(bin)
        .args(["cloud", "status", "--json"])
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    parse_hosted_status(&doc)
}

fn fetch_hosted_device_id() -> Result<HostedConsent, String> {
    let bin = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("voxtype"));
    let out = Command::new(bin)
        .args(["cloud", "device-id", "--json"])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Could not run voxtype cloud device-id: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err.is_empty() {
            "Could not read this computer's device ID.".to_string()
        } else {
            err
        });
    }
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout)
        .map_err(|_| "Invalid response from voxtype cloud device-id.".to_string())?;
    let disclosure = doc
        .get("disclosure")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    let short = doc
        .get("short")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    Ok(HostedConsent { disclosure, short })
}

fn run_hosted_trial() -> Result<bool, String> {
    let bin = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("voxtype"));
    let out = Command::new(bin)
        .args(["cloud", "trial", "--yes", "--json", "--no-activate"])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Could not run voxtype cloud trial: {e}"))?;
    if let Ok(doc) = serde_json::from_slice::<serde_json::Value>(&out.stdout) {
        if doc.get("ok").and_then(|v| v.as_bool()) == Some(true) {
            let restart = doc
                .get("restart_required")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            return Ok(restart);
        }
        if let Some(err) = doc
            .get("error")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        {
            return Err(err.to_string());
        }
    }
    let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
    Err(if err.is_empty() {
        format!("voxtype cloud trial exited {}", out.status)
    } else {
        err
    })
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
    if state.hosted_consent.is_some() {
        match key.code {
            KeyCode::Char('y') | KeyCode::Char('Y') => {
                state.hosted_consent = None;
                match run_hosted_trial() {
                    Ok(restart_required) => {
                        if let Some(status) = fetch_hosted_status() {
                            state.hosted_status = status;
                        } else {
                            state.hosted_status.started = true;
                        }
                        state.note = Some(if restart_required {
                            "Voxtype Cloud free tier started. Restart voxtype to apply.".to_string()
                        } else {
                            "Voxtype Cloud free tier started.".to_string()
                        });
                    }
                    Err(err) => state.note = Some(err),
                }
            }
            KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('N') => {
                state.hosted_consent = None;
            }
            _ => {}
        }
        return Action::None;
    }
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
                        Ok(msg) => {
                            if id == HOSTED_PROVIDER.id {
                                if let Some(status) = fetch_hosted_status() {
                                    state.hosted_status = status;
                                } else {
                                    state.hosted_status.started = true;
                                }
                            }
                            state.note = Some(msg);
                        }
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

    let count = state.providers().len();
    match key.code {
        KeyCode::Up | KeyCode::Char('k') => {
            if state.cursor > 0 {
                state.cursor -= 1;
            }
        }
        KeyCode::Down | KeyCode::Char('j') => {
            if state.cursor + 1 < count {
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
        KeyCode::Char('m') if state.cursor_provider().id == HOSTED_PROVIDER.id => {
            state.hosted_model = if state.hosted_model == HOSTED_MODELS[0] {
                HOSTED_MODELS[1].to_string()
            } else {
                HOSTED_MODELS[0].to_string()
            };
            state.dirty_since_load = true;
            state.note = Some(format!(
                "Voxtype Cloud model: {}. Press s to save.",
                state.hosted_model
            ));
        }
        KeyCode::Char('b') if state.cursor_provider().id == HOSTED_PROVIDER.id => {
            state.hosted_bridge = !state.hosted_bridge;
            state.dirty_since_load = true;
            state.note = Some(format!(
                "Cloud while downloading: {}. Press s to save.",
                if state.hosted_bridge { "on" } else { "off" }
            ));
        }
        KeyCode::Char('e') if state.cursor_provider().id == HOSTED_PROVIDER.id => {
            state.selected = state.cursor;
            state.editing_key = Some(String::new());
            state.note = None;
        }
        KeyCode::Enter => {
            state.selected = state.cursor;
            let p = state.selected_provider();
            if p.id == HOSTED_PROVIDER.id {
                if state.hosted_status.started {
                    state.note = Some(
                        "Voxtype Cloud is ready. Press e to set or replace the license key."
                            .to_string(),
                    );
                } else if let Some(err) = state.hosted_status.device_error.clone() {
                    state.note = Some(err);
                } else {
                    match fetch_hosted_device_id() {
                        Ok(consent) => state.hosted_consent = Some(consent),
                        Err(err) => state.note = Some(err),
                    }
                }
            } else {
                state.editing_key = Some(String::new());
                state.note = None;
            }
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

    if let Some(ref consent) = state.hosted_consent {
        let mut lines = vec![
            Line::from(Span::styled(
                "  Start the Voxtype Cloud free tier?",
                theme::heading(),
            )),
            Line::raw(""),
            Line::from(Span::raw(format!("  {}", consent.disclosure))),
        ];
        if !consent.short.is_empty() {
            lines.push(Line::raw(""));
            lines.push(Line::from(Span::styled(
                format!("  This computer's device ID begins {}.", consent.short),
                theme::muted(),
            )));
        }
        lines.push(Line::raw(""));
        lines.push(Line::from(Span::styled(
            "  Press y to Start free tier, or Esc for Not now.",
            theme::accent(),
        )));
        f.render_widget(Paragraph::new(lines), inner);
        return;
    }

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

    let providers = state.providers();
    let mut last_group = None;
    for (idx, p) in providers.iter().enumerate() {
        if last_group != Some(p.group) {
            let header = match p.group {
                ProviderGroup::Hosted => "  HOSTED",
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
        let is_hosted = p.id == HOSTED_PROVIDER.id;
        let word = if is_hosted {
            if state.hosted_status.started {
                "Ready"
            } else {
                "Not started"
            }
        } else {
            state_word(p)
        };
        let summary = if is_hosted {
            state
                .hosted_status
                .usage_line
                .as_deref()
                .unwrap_or(p.summary)
        } else {
            p.summary
        };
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
            Span::styled(format!(" {summary}"), theme::muted()),
        ]));
        if picked {
            if is_hosted {
                let hint = if state.hosted_status.started {
                    format!(
                        "Model: {} (m)  Cloud while downloading: {} (b)",
                        state.hosted_model,
                        if state.hosted_bridge { "on" } else { "off" }
                    )
                } else {
                    "Enter starts free tier. No recordings or transcripts kept.".to_string()
                };
                lines.push(Line::from(Span::styled(
                    format!("       {hint}"),
                    theme::muted(),
                )));
                if let Some(ref buf) = state.editing_key {
                    let stars = "*".repeat(buf.chars().count());
                    lines.push(Line::from(vec![
                        Span::styled("       License key   ", theme::muted()),
                        Span::styled(
                            format!("[{stars}_]  Enter saves, Esc cancels"),
                            theme::accent(),
                        ),
                    ]));
                } else {
                    let key_hint = if state.hosted_status.started || provider_ready(p) {
                        "Saved   e replaces (or VOXTYPE_CLOUD_LICENSE_KEY)"
                    } else {
                        "e pastes early-tester key (or VOXTYPE_CLOUD_LICENSE_KEY)"
                    };
                    lines.push(Line::from(Span::styled(
                        format!("       License key   {key_hint}"),
                        theme::muted(),
                    )));
                }
                for plan in crate::cloud::CLOUD_PLANS {
                    let badge_style = match plan.availability {
                        crate::cloud::PlanAvailability::Available => theme::ok(),
                        crate::cloud::PlanAvailability::ComingSoon => theme::muted(),
                    };
                    lines.push(Line::from(vec![
                        Span::styled(format!("       {:<20} ", plan.name), theme::muted()),
                        Span::styled(plan.availability.label(), badge_style),
                    ]));
                }
            } else if let Some(ref buf) = state.editing_key {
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn hosted_group_hidden_by_default_and_never_in_own_account() {
        assert!(CLOUD_PROVIDERS.iter().all(|p| p.id != HOSTED_PROVIDER.id));
        let dir = tempfile::tempdir().unwrap();
        let ed = ConfigEditor::load_from_path(dir.path().join("config.toml")).unwrap();
        let state = CloudState::from_editor(ed);
        assert!(!state.hosted_available);
        assert_eq!(state.providers().len(), CLOUD_PROVIDERS.len());
    }

    #[test]
    fn hosted_group_appears_first_when_enabled() {
        let dir = tempfile::tempdir().unwrap();
        let ed = ConfigEditor::load_from_path(dir.path().join("config.toml")).unwrap();
        let mut state = CloudState::from_editor(ed);
        state.enable_hosted(HostedStatus::default());
        assert!(state.hosted_available);
        assert_eq!(state.providers()[0].id, "voxtype-cloud");
        assert_eq!(state.providers()[0].group, ProviderGroup::Hosted);
    }

    #[test]
    fn parse_hosted_status_handles_usage_and_offline() {
        let online = parse_hosted_status(&json!({
            "license_key_source": "key_file",
            "token_valid": true,
            "usage": {
                "remaining_audio_seconds": 9000,
                "monthly_audio_seconds": 9600,
                "resets_at": "2026-12-01T00:00:00Z"
            }
        }))
        .unwrap();
        assert!(online.started);
        assert_eq!(
            online.usage_line.as_deref(),
            Some("Free tier: 150 of 160 min left (resets 2026-12-01)")
        );

        let offline = parse_hosted_status(&json!({
            "license_key_source": "key_file",
            "token_valid": false
        }))
        .unwrap();
        assert!(offline.started);
        assert_eq!(
            offline.usage_line.as_deref(),
            Some("Free tier: started on this computer")
        );
    }

    #[test]
    fn hosted_provider_allows_pasting_license_key_with_e() {
        let dir = tempfile::tempdir().unwrap();
        let ed = ConfigEditor::load_from_path(dir.path().join("config.toml")).unwrap();
        let mut app = App::new(false);
        let mut state = CloudState::from_editor(ed);
        state.enable_hosted(HostedStatus::default());
        state.cursor = 0;
        state.selected = 0;
        app.cloud = Some(state);

        handle_key(&mut app, KeyEvent::from(KeyCode::Char('e')));
        assert_eq!(app.cloud.as_ref().unwrap().editing_key.as_deref(), Some(""));

        handle_key(&mut app, KeyEvent::from(KeyCode::Char('v')));
        handle_key(&mut app, KeyEvent::from(KeyCode::Char('x')));
        handle_key(&mut app, KeyEvent::from(KeyCode::Backspace));
        assert_eq!(
            app.cloud.as_ref().unwrap().editing_key.as_deref(),
            Some("v")
        );

        handle_key(&mut app, KeyEvent::from(KeyCode::Esc));
        assert_eq!(app.cloud.as_ref().unwrap().editing_key, None);
    }

    #[test]
    fn render_displays_cloud_plans_and_availability_labels() {
        let dir = tempfile::tempdir().unwrap();
        let ed = ConfigEditor::load_from_path(dir.path().join("config.toml")).unwrap();
        let mut app = App::new(false);
        let mut state = CloudState::from_editor(ed);
        state.enable_hosted(HostedStatus::default());
        state.cursor = 0;
        state.selected = 0;
        app.cloud = Some(state);

        let backend = ratatui::backend::TestBackend::new(100, 40);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();
        terminal
            .draw(|f| render(f, f.area(), &app))
            .expect("render cloud page");

        let rendered: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect();
        for plan in crate::cloud::CLOUD_PLANS {
            assert!(
                rendered.contains(plan.name),
                "Cloud page should render plan {:?}",
                plan.name
            );
            assert!(
                rendered.contains(plan.availability.label()),
                "Cloud page should render availability {:?}",
                plan.availability.label()
            );
        }
    }
}
