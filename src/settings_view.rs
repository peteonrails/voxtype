//! What the GTK settings window shows, worked out from
//! `voxtype config schema --json` with no GTK in sight.
//!
//! The window (`voxtype-meetings-gtk4 --settings`) is the third renderer of
//! the config schema, after `voxtype configure` and the Omarchy panel. It
//! reads the schema from the `voxtype` CLI it ships beside, because that CLI
//! (not the window's own build) knows which engines and features are
//! compiled, and it writes every change back through `voxtype config
//! set|unset`. Everything here is the pure part of that: which control a key
//! gets, which keys a page shows, when a restart is owed, the local and
//! cloud setups, profiles and the first-run choice. The wording matches the
//! Omarchy panel's, so the two surfaces read the same.

use std::collections::BTreeMap;

use serde_json::Value as Json;

/// Option B pages: Basics first, then Local and Cloud, then Profiles.
pub const BASICS_SECTION: &str = "Basics";
pub const LOCAL_SECTION: &str = "Local";
pub const CLOUD_SECTION: &str = "Cloud";
/// The section the window adds after Cloud for `[profiles.<name>]`.
pub const PROFILES_SECTION: &str = "Profiles";

/// Map legacy `"Engine"` to `"Local"` so callers asking for `"Engine"` still
/// open a page.
pub fn canonical_section(name: &str) -> &str {
    if name.eq_ignore_ascii_case("Engine") {
        LOCAL_SECTION
    } else {
        name
    }
}

/// Core settings shown on the Basics page below Dictation and Model/Provider.
pub const BASICS_KEYS: [&str; 4] = ["hotkey.key", "hotkey.mode", "output.mode", "output.osd"];

/// Keys the Engine page draws in its own cards rather than as form rows,
/// once the CLI knows the local and cloud setups.
pub const SETUP_KEYS: [&str; 4] = [
    "engine",
    "dictation.source",
    "dictation.local_engine",
    "dictation.cloud_engine",
];

/// One entry of the schema's `keys` array.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyEntry {
    pub key: String,
    /// The schema's `type` tag: bool, int, float, string, enum,
    /// dynamic_enum or map_string.
    pub ty: String,
    pub label: String,
    pub description: String,
    pub section: String,
    /// The value in effect.
    pub value: Json,
    /// What config.toml literally says, or null when the file leaves it out.
    pub file_value: Json,
    pub engine: Option<String>,
    pub compiled: bool,
    pub restart_required: bool,
    pub onnx_model_only: bool,
    pub notice: Option<String>,
    pub choices: Vec<String>,
    pub open: bool,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub source: Option<String>,
}

/// A `[profiles.<name>]` table, as far as the window edits it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Profile {
    pub engine: Option<String>,
    pub model: Option<String>,
    pub language: Option<String>,
    pub streaming: Option<bool>,
    /// Every field the table has, as the schema reports it (null when
    /// unset), for the fields drawn from `profile_keys`.
    pub values: BTreeMap<String, Json>,
}

/// One of the schema's `remote_presets`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PresetInfo {
    pub id: String,
    pub display_name: String,
    pub model: String,
    pub credentials: String,
    pub ready: Option<bool>,
    pub key_file: String,
    pub env_var: String,
}

/// The parsed schema document.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Schema {
    pub keys: Vec<KeyEntry>,
    pub profiles: BTreeMap<String, Profile>,
    /// The per-profile fields, `key` holding the field name. Empty for a
    /// CLI that cannot edit profiles.
    pub profile_keys: Vec<KeyEntry>,
    /// `profiles` as the schema sent it, for the restart comparison.
    pub raw_profiles: Json,
    /// `cli_features`: options this CLI accepts that older ones reject,
    /// such as `config-set-json`. Empty for a CLI from before the list.
    pub cli_features: Vec<String>,
    /// The schema's `remote_presets` (Whisper remote presets with their
    /// names, models and key status), when the CLI sends them.
    pub remote_presets: Vec<PresetInfo>,
    pub config_path: String,
    /// The engine in effect.
    pub engine: String,
    pub daemon_version_differs: bool,
    pub daemon_version_label: String,
}

fn str_of(v: &Json, key: &str) -> String {
    v.get(key)
        .and_then(Json::as_str)
        .unwrap_or_default()
        .to_string()
}

fn opt_str(v: &Json, key: &str) -> Option<String> {
    v.get(key)
        .and_then(Json::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// One entry of a schema key list.
fn key_entry(k: &Json) -> KeyEntry {
    KeyEntry {
        key: str_of(k, "key"),
        ty: str_of(k, "type"),
        label: str_of(k, "label"),
        description: str_of(k, "description"),
        section: opt_str(k, "section").unwrap_or_else(|| "Advanced".into()),
        value: k.get("value").cloned().unwrap_or(Json::Null),
        file_value: k.get("file_value").cloned().unwrap_or(Json::Null),
        engine: opt_str(k, "engine"),
        compiled: k.get("compiled").and_then(Json::as_bool).unwrap_or(true),
        restart_required: k
            .get("restart_required")
            .and_then(Json::as_bool)
            .unwrap_or(true),
        onnx_model_only: k
            .get("onnx_model_only")
            .and_then(Json::as_bool)
            .unwrap_or(false),
        notice: opt_str(k, "notice"),
        choices: k
            .get("choices")
            .and_then(Json::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|c| c.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default(),
        open: k.get("open").and_then(Json::as_bool).unwrap_or(false),
        min: k.get("min").and_then(Json::as_f64),
        max: k.get("max").and_then(Json::as_f64),
        source: opt_str(k, "source"),
    }
}

impl Schema {
    /// Parse `voxtype config schema --json`. Entries that are not objects
    /// or have no key are skipped; a field a newer CLI adds is ignored.
    pub fn parse(doc: &Json) -> Result<Self, String> {
        let keys = doc
            .get("keys")
            .and_then(Json::as_array)
            .ok_or("The schema has no keys. Is this voxtype too old for the settings window?")?;
        let keys = keys
            .iter()
            .filter(|k| k.get("key").and_then(Json::as_str).is_some())
            .map(key_entry)
            .collect();
        // Per-profile fields, from a CLI that can edit profiles (1.4.0).
        // `key` is `profiles.<name>.<field>`; `field` names the field.
        let profile_keys = doc
            .get("profile_keys")
            .and_then(Json::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|k| {
                        let field = k.get("field")?.as_str()?.to_string();
                        let mut entry = key_entry(k);
                        entry.key = field;
                        Some(entry)
                    })
                    .collect()
            })
            .unwrap_or_default();
        let profiles = doc
            .get("profiles")
            .and_then(Json::as_object)
            .map(|m| {
                m.iter()
                    .map(|(name, p)| {
                        (
                            name.clone(),
                            Profile {
                                engine: opt_str(p, "engine"),
                                model: opt_str(p, "model"),
                                language: opt_str(p, "language"),
                                streaming: p.get("streaming").and_then(Json::as_bool),
                                values: p
                                    .as_object()
                                    .map(|o| {
                                        o.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
                                    })
                                    .unwrap_or_default(),
                            },
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(Schema {
            keys,
            profiles,
            profile_keys,
            raw_profiles: doc.get("profiles").cloned().unwrap_or(Json::Null),
            remote_presets: doc
                .get("remote_presets")
                .and_then(Json::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|p| {
                            Some(PresetInfo {
                                id: p.get("id")?.as_str()?.to_string(),
                                display_name: str_of(p, "display_name"),
                                model: str_of(p, "model"),
                                credentials: str_of(p, "credentials"),
                                ready: p.get("ready").and_then(Json::as_bool),
                                key_file: str_of(p, "key_file"),
                                env_var: p
                                    .get("env_vars")
                                    .and_then(Json::as_array)
                                    .and_then(|v| v.first())
                                    .and_then(Json::as_str)
                                    .unwrap_or_default()
                                    .to_string(),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default(),
            cli_features: doc
                .get("cli_features")
                .and_then(Json::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|f| f.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default(),
            config_path: str_of(doc, "config_path"),
            engine: str_of(doc, "engine"),
            daemon_version_differs: doc
                .get("daemon_version_differs")
                .and_then(Json::as_bool)
                .unwrap_or(false),
            daemon_version_label: str_of(doc, "daemon_version_label"),
        })
    }

    /// Whether the CLI lists `feature` in `cli_features`.
    pub fn cli_has(&self, feature: &str) -> bool {
        self.cli_features.iter().any(|f| f == feature)
    }

    pub fn key(&self, key: &str) -> Option<&KeyEntry> {
        self.keys.iter().find(|k| k.key == key)
    }

    /// A key's value in effect as text, "" when unset.
    pub fn value_text(&self, key: &str) -> String {
        self.key(key)
            .map(|k| json_text(&k.value))
            .unwrap_or_default()
    }

    /// The model key for `engine`: its `models` picker.
    pub fn model_key_for(&self, engine: &str) -> Option<&KeyEntry> {
        self.keys.iter().find(|k| {
            k.ty == "dynamic_enum"
                && k.source.as_deref() == Some("models")
                && k.engine.as_deref() == Some(engine)
        })
    }

    /// Whether this CLI knows the local and cloud setups.
    pub fn setup_mode(&self) -> bool {
        self.key("dictation.source").is_some()
    }

    /// The window's pages. In Option B setup mode: Basics, Local, Cloud,
    /// Profiles, then the rest of the schema sections (with `"Engine"` folded
    /// into Local/Cloud). Older CLIs without `[dictation]` keep their original
    /// section list.
    pub fn sections(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        if self.setup_mode() {
            out.push(BASICS_SECTION.into());
            out.push(LOCAL_SECTION.into());
            out.push(CLOUD_SECTION.into());
            out.push(PROFILES_SECTION.into());
        }
        for k in &self.keys {
            if k.compiled && k.ty != "map_string" {
                let sec = if self.setup_mode() && k.section == "Engine" {
                    LOCAL_SECTION
                } else {
                    k.section.as_str()
                };
                if !out.iter().any(|s| s == sec) {
                    out.push(sec.to_string());
                }
            }
        }
        let rank = |s: &String| {
            if self.setup_mode() {
                match s.as_str() {
                    BASICS_SECTION => return 0,
                    LOCAL_SECTION => return 1,
                    CLOUD_SECTION => return 2,
                    PROFILES_SECTION => return 3,
                    _ => {}
                }
            }
            let name = if s == "Engine" { LOCAL_SECTION } else { s };
            crate::config::schema::SECTIONS
                .iter()
                .position(|known| *known == name)
                .map_or(usize::MAX, |pos| pos + 10)
        };
        out.sort_by_key(rank);
        out
    }
}

/// A JSON scalar (or string list) as text: "" for null, `true`/`false`,
/// numbers as written, and comma-separated items for string arrays.
pub fn json_text(v: &Json) -> String {
    match v {
        Json::Null => String::new(),
        Json::String(s) => s.clone(),
        Json::Bool(b) => b.to_string(),
        Json::Number(n) => n.to_string(),
        Json::Array(items) => {
            let strs: Vec<&str> = items.iter().filter_map(Json::as_str).collect();
            if strs.len() == items.len() {
                strs.join(", ")
            } else {
                v.to_string()
            }
        }
        other => other.to_string(),
    }
}

// ------------------------------------------------------------ controls

/// The widget a key gets.
#[derive(Debug, Clone, PartialEq)]
pub enum Control {
    Switch,
    Int {
        min: i64,
        max: i64,
    },
    Float {
        min: f64,
        max: f64,
        digits: u32,
    },
    /// Free text; `secret` hides what is typed (API keys).
    Text {
        secret: bool,
    },
    /// A list to pick from; `open` also takes a typed value.
    Choice {
        choices: Vec<String>,
        open: bool,
    },
    /// Options found at runtime through `voxtype info <source> --json`
    /// (models, devices, styles), always also taking a typed value.
    Dynamic {
        source: String,
    },
    /// Not a row: a map such as the replacements table.
    None,
}

/// Digits a float spin button shows for a range.
pub fn float_digits(min: f64, max: f64) -> u32 {
    let span = max - min;
    if span <= 1.0 {
        2
    } else if span <= 100.0 {
        1
    } else {
        0
    }
}

/// The control for a key, from its schema type.
pub fn control_for(entry: &KeyEntry) -> Control {
    match entry.ty.as_str() {
        "bool" => Control::Switch,
        "int" => Control::Int {
            min: entry.min.unwrap_or(i64::MIN as f64) as i64,
            max: entry.max.unwrap_or(i64::MAX as f64) as i64,
        },
        "float" => {
            let (min, max) = (entry.min.unwrap_or(0.0), entry.max.unwrap_or(1.0));
            Control::Float {
                min,
                max,
                digits: float_digits(min, max),
            }
        }
        "enum" => Control::Choice {
            choices: entry.choices.clone(),
            open: entry.open,
        },
        // The engine lists come with their choices and are closed.
        "dynamic_enum" if !entry.choices.is_empty() => Control::Choice {
            choices: entry.choices.clone(),
            open: entry.open,
        },
        "dynamic_enum" => Control::Dynamic {
            source: entry.source.clone().unwrap_or_default(),
        },
        "map_string" => Control::None,
        _ => Control::Text {
            secret: is_secret(&entry.key),
        },
    }
}

/// Keys whose value is a credential: shown as dots, never echoed.
pub fn is_secret(key: &str) -> bool {
    let field = key.rsplit('.').next().unwrap_or(key);
    field.ends_with("api_key") || field.ends_with("token") || field.ends_with("secret")
}

/// What a row's edit sends to the CLI.
#[derive(Debug, Clone, PartialEq)]
pub enum Write {
    /// `voxtype config set <key> <value>`
    Set(String),
    /// `voxtype config unset <key>`: back to the default.
    Unset,
}

/// Turn what was typed or picked into a write, or say why it can't be.
/// Empty text unsets: an empty value is never a useful setting, and the
/// CLI rejects one for most keys.
pub fn write_for(control: &Control, raw: &str) -> Result<Write, String> {
    let raw = raw.trim();
    match control {
        Control::Switch => match raw {
            "true" | "false" => Ok(Write::Set(raw.into())),
            _ => Err("Choose on or off.".into()),
        },
        Control::Int { min, max } => {
            if raw.is_empty() {
                return Ok(Write::Unset);
            }
            let n: i64 = raw
                .parse()
                .map_err(|_| "Enter a whole number.".to_string())?;
            if n < *min || n > *max {
                return Err(format!("Enter a number from {min} to {max}."));
            }
            Ok(Write::Set(n.to_string()))
        }
        Control::Float { min, max, digits } => {
            if raw.is_empty() {
                return Ok(Write::Unset);
            }
            let n: f64 = raw.parse().map_err(|_| "Enter a number.".to_string())?;
            if !n.is_finite() || n < *min || n > *max {
                return Err(format!("Enter a number from {min} to {max}."));
            }
            Ok(Write::Set(format_float(n, *digits)))
        }
        Control::Choice { choices, open } => {
            if raw.is_empty() {
                return Ok(Write::Unset);
            }
            if !open && !choices.iter().any(|c| c == raw) {
                return Err(format!("Choose one of: {}.", choices.join(", ")));
            }
            Ok(Write::Set(raw.into()))
        }
        Control::Dynamic { .. } | Control::Text { .. } => {
            if raw.is_empty() {
                Ok(Write::Unset)
            } else {
                Ok(Write::Set(raw.into()))
            }
        }
        Control::None => Err("This setting is edited elsewhere.".into()),
    }
}

/// A float as the CLI expects it, without spin-button noise such as
/// `0.30000000000000004`.
pub fn format_float(n: f64, digits: u32) -> String {
    let s = format!("{:.*}", digits as usize, n);
    if s.contains('.') {
        let s = s.trim_end_matches('0').trim_end_matches('.');
        s.to_string()
    } else {
        s
    }
}

// ------------------------------------------------------------ the setups

/// Which setup the Engine page is editing. Editing never switches to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupView {
    Local,
    Cloud,
}

impl SetupView {
    pub fn name(self) -> &'static str {
        match self {
            SetupView::Local => "local",
            SetupView::Cloud => "cloud",
        }
    }
}

/// The local and cloud setups as the schema reports them.
#[derive(Debug, Clone, PartialEq)]
pub struct Dictation {
    pub setup_mode: bool,
    /// "local" or "cloud".
    pub source: String,
    pub local_engine: String,
    pub cloud_engine: String,
    /// The engine in effect (the legacy key's meaning without setups).
    pub engine: String,
    /// Whether config.toml has a `[dictation]` table yet.
    pub table_written: bool,
}

impl Dictation {
    pub fn from_schema(schema: &Schema) -> Self {
        let setup_mode = schema.setup_mode();
        let file = |k: &str| schema.key(k).is_some_and(|e| !e.file_value.is_null());
        Dictation {
            setup_mode,
            source: if setup_mode && schema.value_text("dictation.source") == "cloud" {
                "cloud".into()
            } else {
                "local".into()
            },
            local_engine: schema.value_text("dictation.local_engine"),
            cloud_engine: schema.value_text("dictation.cloud_engine"),
            engine: schema.engine.clone(),
            table_written: file("dictation.source")
                || file("dictation.local_engine")
                || file("dictation.cloud_engine"),
        }
    }

    /// The engine the local setup edits. With no local engine set, Local
    /// runs Whisper (it never borrows the cloud engine).
    pub fn local_setup_engine(&self) -> String {
        if !self.setup_mode {
            self.engine.clone()
        } else if self.local_engine.is_empty() {
            "whisper".into()
        } else {
            self.local_engine.clone()
        }
    }

    /// The engine whose settings the cloud setup shows: Whisper for remote.
    pub fn cloud_key_engine(&self) -> String {
        if self.cloud_engine == "remote" {
            "whisper".into()
        } else {
            self.cloud_engine.clone()
        }
    }

    /// Cloud is chosen but nothing is set up, so dictation stays local.
    pub fn cloud_falls_back(&self) -> bool {
        self.source == "cloud" && self.cloud_engine.is_empty()
    }

    /// Whether a setup's tile carries the IN USE badge.
    pub fn in_use(&self, view: SetupView) -> bool {
        match view {
            SetupView::Local => self.source == "local" || self.cloud_falls_back(),
            SetupView::Cloud => self.source == "cloud" && !self.cloud_engine.is_empty(),
        }
    }

    /// The line under DICTATION SOURCE.
    pub fn status_text(&self, local_title: &str, cloud_title: &str, live: bool) -> String {
        if self.cloud_falls_back() {
            return "Cloud is selected, but no cloud provider is set up, so dictation stays \
                    local. Pick one under Cloud setup."
                .into();
        }
        // The live line above already says which setup is in use.
        if live {
            return "A profile can use the other setup from its own shortcut.".into();
        }
        let (using, what) = if self.source == "cloud" {
            ("Cloud", cloud_title)
        } else {
            ("Local", local_title)
        };
        let what = if what.is_empty() {
            String::new()
        } else {
            format!(" ({what})")
        };
        format!(
            "Dictation uses {using}{what}. A profile can use the other setup from its own shortcut."
        )
    }

    /// The setup a new profile starts on: the one plain dictation is not
    /// using, since a second shortcut for the other setup is the common case.
    pub fn new_profile_engine(&self) -> &'static str {
        if self.source == "cloud" && !self.cloud_engine.is_empty() {
            "local"
        } else {
            "cloud"
        }
    }
}

/// Engine names for people as the CLI reports them (`info engines --json`
/// `display_name`). The window runs beside a CLI that may know engines its
/// own build does not, so the CLI's names win; they are set once per read
/// and every label below consults them.
static CLI_ENGINE_NAMES: std::sync::RwLock<BTreeMap<String, String>> =
    std::sync::RwLock::new(BTreeMap::new());

/// Record the CLI's engine display names.
pub fn set_engine_display_names(names: BTreeMap<String, String>) {
    if let Ok(mut map) = CLI_ENGINE_NAMES.write() {
        *map = names;
    }
}

/// Hosted cloud engine id and copy (gated on CLI feature `"cloud-trial"`).
pub const HOSTED_ENGINE: &str = "voxtype-cloud";
pub const HOSTED_LABEL: &str = "Voxtype Cloud";
pub const HOSTED_SUBTITLE: &str =
    "Free: 160 minutes of audio a month, meetings included. No account or key.";
pub const HOSTED_PRIVACY: &str =
    "Audio is transcribed and discarded. Voxtype Cloud keeps no recordings or transcripts.";
pub const HOSTED_CONSENT_TITLE: &str = "Start the Voxtype Cloud free tier?";
pub const HOSTED_MODELS: [(&str, &str); 2] = [
    (
        "whisper-large-v3-turbo",
        "Whisper large-v3-turbo, about 100 languages",
    ),
    ("gigaam-v4", "GigaAM-v4, English and Russian"),
];

/// Whether the CLI supports the hosted Voxtype Cloud free tier.
pub fn has_hosted_cloud(schema: &Schema) -> bool {
    schema.cli_has("cloud-trial")
}

/// Usage fields from `voxtype cloud status --online --json`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HostedCloudUsage {
    pub month: String,
    pub audio_seconds_used: u64,
    pub monthly_audio_seconds: u64,
    pub remaining_audio_seconds: u64,
    pub resets_at: String,
}

/// Parsed `voxtype cloud status --json` (and `--online --json`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HostedCloudStatus {
    pub license_key_source: Option<String>,
    pub token_valid: bool,
    pub device_error: Option<String>,
    pub usage: Option<HostedCloudUsage>,
}

impl HostedCloudStatus {
    pub fn parse(doc: &Json) -> Option<Self> {
        if !doc.is_object() {
            return None;
        }
        let license_key_source = opt_str(doc, "license_key_source").filter(|s| !s.is_empty());
        let token_valid = doc
            .get("token_valid")
            .and_then(Json::as_bool)
            .unwrap_or(false);
        let device_error = opt_str(doc, "device_error").filter(|s| !s.is_empty());
        let usage = doc
            .get("usage")
            .filter(|v| v.is_object())
            .map(|u| HostedCloudUsage {
                month: str_of(u, "month"),
                audio_seconds_used: u
                    .get("audio_seconds_used")
                    .and_then(Json::as_u64)
                    .unwrap_or(0),
                monthly_audio_seconds: u
                    .get("monthly_audio_seconds")
                    .and_then(Json::as_u64)
                    .unwrap_or(0),
                remaining_audio_seconds: u
                    .get("remaining_audio_seconds")
                    .and_then(Json::as_u64)
                    .unwrap_or(0),
                resets_at: str_of(u, "resets_at"),
            });
        Some(HostedCloudStatus {
            license_key_source,
            token_valid,
            device_error,
            usage,
        })
    }

    pub fn started(&self) -> bool {
        self.license_key_source.is_some()
    }

    pub fn usage_line(&self) -> String {
        if let Some(u) = &self.usage {
            let left = ((u.remaining_audio_seconds as f64) / 60.0).round() as u64;
            let total = if u.monthly_audio_seconds > 0 {
                ((u.monthly_audio_seconds as f64) / 60.0).round() as u64
            } else {
                160
            };
            let date = u.resets_at.get(..10).unwrap_or(&u.resets_at);
            if !date.is_empty() {
                return format!(
                    "Free tier: {left} of {total} minutes left this month (resets {date})"
                );
            }
            return format!("Free tier: {left} of {total} minutes left this month");
        }
        "Free tier: started on this computer".into()
    }
}

/// Parsed `voxtype cloud device-id --json`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HostedDeviceInfo {
    pub device_id: String,
    pub short: String,
    pub disclosure: String,
}

impl HostedDeviceInfo {
    pub fn parse(doc: &Json) -> Option<Self> {
        let disclosure = opt_str(doc, "disclosure")?;
        Some(HostedDeviceInfo {
            device_id: str_of(doc, "device_id"),
            short: str_of(doc, "short"),
            disclosure,
        })
    }

    pub fn consent_body(&self) -> String {
        if self.short.is_empty() {
            self.disclosure.clone()
        } else {
            format!(
                "{}\n\nThis computer's device ID begins {}.",
                self.disclosure, self.short
            )
        }
    }
}

/// Parsed `voxtype cloud trial --yes --json`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HostedTrialResult {
    pub ok: bool,
    pub error: Option<String>,
    pub restart_required: bool,
}

impl HostedTrialResult {
    pub fn parse(doc: &Json) -> Option<Self> {
        if !doc.is_object() {
            return None;
        }
        let ok = doc.get("ok").and_then(Json::as_bool).unwrap_or(false);
        let error = opt_str(doc, "error").filter(|s| !s.is_empty());
        let restart_required = doc
            .get("restart_required")
            .and_then(Json::as_bool)
            .unwrap_or(false);
        Some(HostedTrialResult {
            ok,
            error,
            restart_required,
        })
    }
}

/// An engine's name for people.
pub fn engine_label(name: &str) -> String {
    if let Some(label) = CLI_ENGINE_NAMES
        .read()
        .ok()
        .and_then(|m| m.get(name).filter(|l| !l.is_empty()).cloned())
    {
        return label;
    }
    match name {
        "" => String::new(),
        "remote" => "OpenAI-compatible server".into(),
        "gguf" => "GGUF".into(),
        HOSTED_ENGINE => HOSTED_LABEL.into(),
        _ => name
            .parse::<crate::config::TranscriptionEngine>()
            .map(|e| e.info().display_name.to_string())
            .unwrap_or_else(|_| {
                let mut c = name.chars();
                c.next()
                    .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                    .unwrap_or_default()
            }),
    }
}

/// Whether a key shows on a page.
///
/// `view` is the setup being edited on the Engine page (setup mode only);
/// elsewhere per-engine keys follow the engine in effect.
pub fn key_visible(
    schema: &Schema,
    dictation: &Dictation,
    entry: &KeyEntry,
    view: Option<SetupView>,
) -> bool {
    if !entry.compiled || entry.ty == "map_string" {
        return false;
    }
    let engine_page = view.is_some() && dictation.setup_mode;
    if engine_page && SETUP_KEYS.contains(&entry.key.as_str()) {
        return false;
    }
    if let Some(engine) = &entry.engine {
        let key_engine = match view {
            Some(SetupView::Local) if dictation.setup_mode => dictation.local_setup_engine(),
            Some(SetupView::Cloud) if dictation.setup_mode => dictation.cloud_key_engine(),
            _ => schema.engine.clone(),
        };
        if *engine != key_engine {
            return false;
        }
        // Whisper's table holds both setups when the cloud one is remote:
        // the cloud setup shows the remote_* keys, the local setup the rest.
        if engine == "whisper" && engine_page {
            let remote_key = entry.key.starts_with("whisper.remote_");
            if (view == Some(SetupView::Cloud)) != remote_key {
                return false;
            }
        }
        // A GGUF model carries its own architecture, so ONNX-only keys do
        // nothing for it.
        if entry.onnx_model_only {
            let model = schema
                .model_key_for(engine)
                .map(|k| json_text(&k.value))
                .unwrap_or_default();
            if model.to_ascii_lowercase().ends_with(".gguf") {
                return false;
            }
        }
    } else if engine_page && view == Some(SetupView::Cloud) {
        // Engine-wide keys (GPU isolation, loading) belong to the local setup.
        return false;
    }
    true
}

/// Shared Option B state word for a cloud provider row.
pub fn provider_state_word(p: &Provider) -> &'static str {
    if p.key_ok {
        "Ready"
    } else if p.kind == ProviderKind::Custom {
        "Not set up"
    } else {
        "Needs a key"
    }
}

/// Option B Dictation switch labels: `"Local · Parakeet"` and
/// `"Cloud · ElevenLabs"` (or bare `"Local"` / `"Cloud"` when unset).
pub fn switch_labels(d: &Dictation, providers: &[Provider]) -> (String, String) {
    let local_name = engine_label(&d.local_setup_engine());
    let local = if local_name.is_empty() {
        "Local".to_string()
    } else {
        format!("Local · {local_name}")
    };
    let cloud_name = if d.cloud_engine == HOSTED_ENGINE {
        HOSTED_LABEL.to_string()
    } else {
        providers
            .iter()
            .find(|p| p.configured)
            .map(|p| p.label.clone())
            .unwrap_or_default()
    };
    let cloud = if cloud_name.is_empty() {
        "Cloud".to_string()
    } else {
        format!("Cloud · {cloud_name}")
    };
    (local, cloud)
}

/// The rows of a page, or of a search across every page.
pub fn visible_keys<'a>(
    schema: &'a Schema,
    dictation: &Dictation,
    section: &str,
    view: Option<SetupView>,
    query: &str,
) -> Vec<&'a KeyEntry> {
    let query = query.trim().to_lowercase();
    schema
        .keys
        .iter()
        .filter(|k| {
            if query.is_empty() {
                let section_matches = if section == BASICS_SECTION {
                    BASICS_KEYS.contains(&k.key.as_str())
                } else if section == LOCAL_SECTION {
                    k.section == LOCAL_SECTION || k.section == "Engine"
                } else {
                    k.section == section
                };
                section_matches && key_visible(schema, dictation, k, view)
            } else {
                key_visible(schema, dictation, k, None)
                    && [&k.key, &k.label, &k.description, &k.section]
                        .iter()
                        .any(|s| s.to_lowercase().contains(&query))
            }
        })
        .collect()
}

// ------------------------------------------------------------ restart

/// What config.toml said, for every key that needs a restart, when the
/// running voxtype last read it (the window opening, or the window
/// restarting voxtype).
pub fn restart_baseline(schema: &Schema) -> BTreeMap<String, Json> {
    let mut out: BTreeMap<String, Json> = schema
        .keys
        .iter()
        .filter(|k| k.restart_required)
        .map(|k| (k.key.clone(), k.file_value.clone()))
        .collect();
    out.insert(PROFILES_RESTART_KEY.into(), restart_profiles(schema));
    out
}

/// The baseline entry for the part of `[profiles]` a running daemon read
/// at startup.
const PROFILES_RESTART_KEY: &str = "profiles";

/// The part of `profiles` that needs a restart: each profile without the
/// fields the daemon reads per recording (`profile_keys` entries with
/// `restart_required` false), without null fields and without an empty
/// vocabulary. A profile left with nothing is dropped, so creating,
/// renaming or deleting one that sets only live fields needs no restart.
/// A CLI without `profile_keys` has no live fields, so every profile change
/// needs one, as the panel does.
pub fn restart_profiles(schema: &Schema) -> Json {
    let live: Vec<&str> = schema
        .profile_keys
        .iter()
        .filter(|k| !k.restart_required)
        .map(|k| k.key.as_str())
        .collect();
    let Some(profiles) = schema.raw_profiles.as_object() else {
        return Json::Object(Default::default());
    };
    let mut out = serde_json::Map::new();
    for (name, entry) in profiles {
        let Some(fields) = entry.as_object() else {
            continue;
        };
        let kept: serde_json::Map<String, Json> = fields
            .iter()
            .filter(|(field, value)| {
                !live.contains(&field.as_str())
                    && !value.is_null()
                    && !empty_vocabulary(field, value)
            })
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        if !kept.is_empty() {
            out.insert(name.clone(), Json::Object(kept));
        }
    }
    Json::Object(out)
}

fn empty_vocabulary(field: &str, value: &Json) -> bool {
    field == "vocabulary"
        && value
            .get("terms")
            .and_then(Json::as_array)
            .is_none_or(|t| t.is_empty())
        && value.get("terms_file").is_none_or(Json::is_null)
}

/// Labels of the settings changed since `baseline` that need a restart.
///
/// The legacy `engine` key counts on its own only while config.toml has no
/// `[dictation]` table: with one, writes to the setups keep `engine` in step
/// with the active engine, and the daemon reads the setups before each
/// recording. That includes the write that creates the table.
pub fn restart_changes(baseline: &BTreeMap<String, Json>, schema: &Schema) -> Vec<String> {
    let dictation = Dictation::from_schema(schema);
    schema
        .keys
        .iter()
        .filter(|k| k.restart_required)
        .filter(|k| !(k.key == "engine" && dictation.table_written))
        .filter(|k| baseline.get(&k.key).unwrap_or(&Json::Null) != &k.file_value)
        .map(|k| {
            if k.label.is_empty() {
                k.key.clone()
            } else {
                k.label.clone()
            }
        })
        .chain(
            baseline
                .get(PROFILES_RESTART_KEY)
                .filter(|before| **before != restart_profiles(schema))
                .map(|_| PROFILES_SECTION.to_string()),
        )
        .collect()
}

/// The banner line for pending restart changes.
pub fn restart_banner(changes: &[String]) -> String {
    match changes {
        [] => String::new(),
        [one] => format!("{one} changes when voxtype restarts."),
        many => format!(
            "{} and {} change when voxtype restarts.",
            many[..many.len() - 1].join(", "),
            many[many.len() - 1]
        ),
    }
}

// ------------------------------------------------------------ local models (VoxASR)

/// Passive local backend identity from `voxtype info models --json`
/// (`local_backend`), defaulting to VoxASR when an older CLI omits it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalBackendInfo {
    pub id: String,
    pub label: String,
    pub description: String,
}

impl Default for LocalBackendInfo {
    fn default() -> Self {
        Self {
            id: crate::model_catalog::LOCAL_BACKEND_ID.into(),
            label: crate::model_catalog::LOCAL_BACKEND_LABEL.into(),
            description: crate::model_catalog::LOCAL_BACKEND_DESCRIPTION.into(),
        }
    }
}

impl LocalBackendInfo {
    /// Informational line shown in the Local Models header (never a picker).
    pub fn display_line(&self) -> String {
        if self.description.is_empty() {
            self.label.clone()
        } else {
            format!("{} ({})", self.label, self.description)
        }
    }
}

/// One model family entry for the Local Models family filter selector.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelFamilyOption {
    pub id: String,
    pub label: String,
}

/// One local model flattened across `whisper`, `parakeet`, `cohere`, and `gguf`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalModelEntry {
    pub name: String,
    /// Underlying config engine (`whisper`, `parakeet`, `cohere`, `gguf`, ...).
    pub engine: String,
    pub family: String,
    pub family_label: String,
    pub installed: bool,
    pub legacy: bool,
    pub download_arg: Option<String>,
    pub languages: Vec<String>,
    pub license: Option<String>,
    pub license_url: Option<String>,
    pub supports_streaming: bool,
    pub streaming_capability: Option<String>,
}

impl LocalModelEntry {
    /// Compact metadata line for graphical model rows: install status,
    /// streaming/offline capability, and license.
    pub fn meta_line(&self) -> String {
        let mut parts = vec![if self.installed {
            "installed".to_string()
        } else {
            "not downloaded".to_string()
        }];
        if let Some(cap) = &self.streaming_capability {
            if !cap.is_empty() {
                parts.push(cap.clone());
            }
        }
        if let Some(lic) = &self.license {
            parts.push(format!("License: {lic}"));
        }
        parts.join("  \u{b7}  ")
    }
}

/// Parsed `voxtype info models --json`, unifying all local models under VoxASR
/// with model family metadata and clean fallback for older CLI payloads.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LocalModelCatalog {
    pub backend: LocalBackendInfo,
    pub families: Vec<ModelFamilyOption>,
    pub models: Vec<LocalModelEntry>,
    /// Per-engine view kept for profile pickers and dynamic model rows.
    pub by_engine: BTreeMap<String, Vec<LocalModelEntry>>,
}

/// Whether `engine` is a retired 1.x ONNX engine (either by name or per `info engines`).
pub fn is_retired_local_engine(engine: &str, engines: &[EngineDetails]) -> bool {
    crate::model_catalog::is_retired_onnx_engine(engine)
        || engines.iter().any(|e| e.name == engine && e.retired_onnx)
}

impl LocalModelCatalog {
    /// Parse `voxtype info models --json`, falling back cleanly when older CLIs
    /// omit `local_backend`, `families`, or per-model `engine`/`family` fields.
    pub fn parse(doc: &Json) -> Self {
        let backend = doc
            .get("local_backend")
            .and_then(Json::as_object)
            .map(|b| LocalBackendInfo {
                id: opt_str(&Json::Object(b.clone()), "id")
                    .unwrap_or_else(|| crate::model_catalog::LOCAL_BACKEND_ID.into()),
                label: opt_str(&Json::Object(b.clone()), "label")
                    .unwrap_or_else(|| crate::model_catalog::LOCAL_BACKEND_LABEL.into()),
                description: opt_str(&Json::Object(b.clone()), "description")
                    .unwrap_or_else(|| crate::model_catalog::LOCAL_BACKEND_DESCRIPTION.into()),
            })
            .unwrap_or_default();

        let mut models = Vec::new();
        let mut by_engine: BTreeMap<String, Vec<LocalModelEntry>> = BTreeMap::new();
        if let Some(engines_obj) = doc.get("engines").and_then(Json::as_object) {
            let mut order: Vec<&str> = Vec::new();
            for &eng in crate::model_catalog::CATALOG_ENGINES {
                if engines_obj.contains_key(eng) {
                    order.push(eng);
                }
            }
            for key in engines_obj.keys() {
                if !order.contains(&key.as_str()) {
                    order.push(key.as_str());
                }
            }
            for eng in order {
                let Some(list) = engines_obj
                    .get(eng)
                    .and_then(|v| v.get("models"))
                    .and_then(Json::as_array)
                else {
                    continue;
                };
                let mut per_engine = Vec::new();
                for m in list {
                    let Some(name) = m.get("name").and_then(Json::as_str) else {
                        continue;
                    };
                    let engine = opt_str(m, "engine").unwrap_or_else(|| eng.to_string());
                    let inferred = crate::model_catalog::model_family(&engine, name);
                    let family = opt_str(m, "family").unwrap_or_else(|| inferred.id.to_string());
                    let family_label =
                        opt_str(m, "family_label").unwrap_or_else(|| inferred.label.to_string());
                    let legacy = m.get("legacy").and_then(Json::as_bool).unwrap_or(false)
                        || crate::model_catalog::is_retired_onnx_engine(&engine);
                    let languages = m
                        .get("languages")
                        .and_then(Json::as_array)
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|v| v.as_str().map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default();
                    let supports_streaming = m
                        .get("supports_streaming")
                        .and_then(Json::as_bool)
                        .unwrap_or_else(|| {
                            crate::model_catalog::model_supports_streaming(&engine, name)
                        });
                    let streaming_capability = opt_str(m, "streaming_capability").or_else(|| {
                        (engine == "gguf").then(|| {
                            crate::model_catalog::model_streaming_capability_label(&engine, name)
                                .to_string()
                        })
                    });
                    let entry = LocalModelEntry {
                        name: name.to_string(),
                        engine,
                        family,
                        family_label,
                        installed: m.get("installed").and_then(Json::as_bool).unwrap_or(false),
                        legacy,
                        download_arg: opt_str(m, "download_arg"),
                        languages,
                        license: opt_str(m, "license"),
                        license_url: opt_str(m, "license_url"),
                        supports_streaming,
                        streaming_capability,
                    };
                    per_engine.push(entry.clone());
                    models.push(entry);
                }
                by_engine.insert(eng.to_string(), per_engine);
            }
        }

        let mut families: Vec<ModelFamilyOption> = doc
            .get("families")
            .and_then(Json::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|f| {
                        Some(ModelFamilyOption {
                            id: opt_str(f, "id")?,
                            label: opt_str(f, "label")?,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();

        if families.is_empty() && !models.is_empty() {
            let mut present: BTreeMap<String, String> = BTreeMap::new();
            for m in &models {
                if !m.legacy {
                    present
                        .entry(m.family.clone())
                        .or_insert_with(|| m.family_label.clone());
                }
            }
            if present.is_empty() {
                for m in &models {
                    present
                        .entry(m.family.clone())
                        .or_insert_with(|| m.family_label.clone());
                }
            }
            for curated in crate::model_catalog::MODEL_FAMILIES {
                if let Some(label) = present.remove(curated.id) {
                    families.push(ModelFamilyOption {
                        id: curated.id.to_string(),
                        label,
                    });
                }
            }
            for (id, label) in present {
                families.push(ModelFamilyOption { id, label });
            }
        }

        Self {
            backend,
            families,
            models,
            by_engine,
        }
    }

    /// Filter options for the Model Family dropdown: `All families` first,
    /// followed by every family present in the catalog.
    pub fn family_filter_options(&self) -> Vec<ModelFamilyOption> {
        let mut out = Vec::with_capacity(self.families.len() + 1);
        out.push(ModelFamilyOption {
            id: "all".into(),
            label: "All families".into(),
        });
        out.extend(self.families.iter().cloned());
        out
    }

    /// Default family filter when opening Local settings: the currently
    /// configured model's family, or `"all"` if none/retired.
    pub fn default_family(
        &self,
        active_engine: &str,
        active_model: &str,
        engines: &[EngineDetails],
    ) -> String {
        if is_retired_local_engine(active_engine, engines) {
            return "all".into();
        }
        if let Some(found) = self
            .models
            .iter()
            .find(|m| m.engine == active_engine && m.name == active_model)
        {
            if self.families.iter().any(|f| f.id == found.family) {
                return found.family.clone();
            }
        }
        if !active_model.is_empty() {
            let inferred = crate::model_catalog::model_family(active_engine, active_model);
            if self.families.iter().any(|f| f.id == inferred.id) {
                return inferred.id.into();
            }
        }
        if !active_engine.is_empty() {
            let inferred = crate::model_catalog::model_family(active_engine, "");
            if self.families.iter().any(|f| f.id == inferred.id) {
                return inferred.id.into();
            }
        }
        "all".into()
    }

    /// Models matching `family` (`"all"` for every family), hiding legacy ONNX
    /// entries unless currently configured.
    pub fn filtered_models(
        &self,
        family: &str,
        active_engine: &str,
        active_model: &str,
    ) -> Vec<&LocalModelEntry> {
        self.models
            .iter()
            .filter(|m| {
                let is_configured = m.engine == active_engine && m.name == active_model;
                if m.legacy && !is_configured {
                    return false;
                }
                family.is_empty() || family == "all" || m.family == family
            })
            .collect()
    }

    /// Language argument to pass to `select-model` for a GGUF checkpoint when
    /// it advertises supported languages.
    pub fn selection_language(entry: &LocalModelEntry, saved_language: &str) -> Option<String> {
        if entry.languages.is_empty() {
            return None;
        }
        if !saved_language.is_empty() && entry.languages.iter().any(|l| l == saved_language) {
            return Some(saved_language.to_string());
        }
        Some(entry.languages[0].clone())
    }

    /// CLI arguments to activate `entry` transparently while keeping `config.toml`
    /// backwards compatible across `whisper`, `parakeet`, `cohere`, and `gguf`.
    pub fn select_model_args(
        entry: &LocalModelEntry,
        active_engine: &str,
        model_key: Option<&str>,
        setup_mode: bool,
        keep_source_supported: bool,
        saved_language: &str,
    ) -> Vec<String> {
        if entry.engine == "gguf" {
            let mut args = vec![
                "config".into(),
                "select-model".into(),
                "gguf".into(),
                entry.name.clone(),
            ];
            if let Some(lang) = Self::selection_language(entry, saved_language) {
                args.push("--language".into());
                args.push(lang);
            }
            if setup_mode && keep_source_supported {
                args.push("--keep-source".into());
            }
            return args;
        }
        if entry.engine == active_engine {
            if let Some(key) = model_key {
                return vec![
                    "config".into(),
                    "set".into(),
                    key.into(),
                    entry.name.clone(),
                ];
            }
        }
        let mut args = vec![
            "config".into(),
            "select-model".into(),
            entry.engine.clone(),
            entry.name.clone(),
        ];
        if setup_mode && keep_source_supported {
            args.push("--keep-source".into());
        }
        args
    }
}

// ------------------------------------------------------------ cloud providers

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderKind {
    /// A cloud engine (Soniox, ...).
    Engine,
    /// A Whisper remote preset (Groq, OpenAI, ...).
    Preset,
    /// Any other OpenAI-compatible server.
    Custom,
}

/// One row of the cloud setup's provider list.
#[derive(Debug, Clone, PartialEq)]
pub struct Provider {
    pub id: String,
    pub kind: ProviderKind,
    /// The `dictation.cloud_engine` value it writes.
    pub engine: String,
    /// The `whisper.remote_provider` value it writes, for a preset.
    pub preset: String,
    pub label: String,
    pub compiled: bool,
    /// The model it dictates with, or "" when nothing says.
    pub model: String,
    /// Whether it streams, or `None` when nothing says.
    pub streaming: Option<bool>,
    pub key_text: String,
    pub key_missing: bool,
    /// The key status is known to be usable (no Add key button).
    pub key_ok: bool,
    pub configured: bool,
    /// Where `keys set` saves its key, when the CLI says; else the default.
    pub key_file: String,
    /// The variable the key can come from, when the CLI says.
    pub env_var: String,
}

impl Provider {
    /// The row's facts line: the model, and whether text streams.
    pub fn facts(&self) -> String {
        let mut parts = Vec::new();
        if !self.model.is_empty() {
            parts.push(self.model.clone());
        }
        match self.streaming {
            Some(true) => parts.push("streaming: text appears while you speak".into()),
            Some(false) => parts.push("batch: text arrives when you stop".into()),
            None => {}
        }
        parts.join("  \u{b7}  ")
    }
}

/// One entry of `voxtype info engines --json`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EngineDetails {
    pub name: String,
    pub location: Option<String>,
    pub compiled: Option<bool>,
    pub retired_onnx: bool,
    pub credentials: Option<String>,
    pub model: Option<String>,
    pub streaming: Option<bool>,
}

/// Parse `voxtype info engines --json`, in the CLI's order.
pub fn parse_engines(doc: &Json) -> Vec<EngineDetails> {
    doc.as_array()
        .map(|list| {
            list.iter()
                .filter_map(|e| {
                    Some(EngineDetails {
                        name: e.get("name")?.as_str()?.to_string(),
                        location: opt_str(e, "location"),
                        compiled: e.get("compiled").and_then(Json::as_bool),
                        retired_onnx: e
                            .get("retired_onnx")
                            .and_then(Json::as_bool)
                            .unwrap_or(false),
                        credentials: opt_str(e, "credentials"),
                        model: opt_str(e, "model"),
                        streaming: e.get("streaming").and_then(Json::as_bool),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn preset_label(id: &str) -> String {
    match id {
        "groq" => "Groq".into(),
        "openai" => "OpenAI".into(),
        "together" => "Together AI".into(),
        "mistral" => "Mistral".into(),
        "aiapi_network" => "AI API".into(),
        other => engine_label(other),
    }
}

/// The schema keys a provider's own settings show: its engine's table, or
/// the Whisper remote keys for a preset or another server.
pub fn provider_settings<'a>(schema: &'a Schema, p: &Provider) -> Vec<&'a KeyEntry> {
    schema
        .keys
        .iter()
        .filter(|k| k.compiled)
        .filter(|k| {
            if p.engine == "remote" {
                k.key.starts_with("whisper.remote_") && k.key != "whisper.remote_provider"
            } else {
                k.engine.as_deref() == Some(p.engine.as_str())
            }
        })
        .collect()
}

/// The providers, as the panel lists them: every `info engines` entry
/// whose location is cloud (leaving out any this build lacks), then the
/// Whisper remote presets and any other OpenAI-compatible server. A CLI
/// whose `info engines` reports no locations falls back to the schema's
/// cloud engine list.
pub fn cloud_providers(schema: &Schema, engines: &[EngineDetails]) -> Vec<Provider> {
    if !schema.setup_mode() {
        return Vec::new();
    }
    let cloud = schema.value_text("dictation.cloud_engine");
    let detail = |name: &str| engines.iter().find(|e| e.name == name);
    let reported = engines.iter().any(|e| e.location.is_some());
    let names: Vec<String> = if reported {
        engines
            .iter()
            // Remote Whisper is already represented by the presets and custom server.
            .filter(|e| {
                e.name != "whisper"
                    && e.name != HOSTED_ENGINE
                    && e.location.as_deref() == Some("cloud")
                    && e.compiled != Some(false)
            })
            .map(|e| e.name.clone())
            .collect()
    } else {
        schema
            .key("dictation.cloud_engine")
            .map(|k| k.choices.clone())
            .unwrap_or_default()
            .into_iter()
            .filter(|n| {
                n != "remote"
                    && n != HOSTED_ENGINE
                    && detail(n).and_then(|d| d.compiled) != Some(false)
            })
            .collect()
    };
    let mut out = Vec::new();
    for name in names {
        let text = detail(&name)
            .and_then(|d| d.credentials.clone())
            .unwrap_or_default();
        let (key_text, key_missing, key_ok) = if text.is_empty() {
            (
                "voxtype doctor checks the API key".to_string(),
                false,
                false,
            )
        } else {
            let missing = starts_with_no(&text);
            (text, missing, !missing)
        };
        out.push(Provider {
            id: name.clone(),
            kind: ProviderKind::Engine,
            engine: name.clone(),
            preset: String::new(),
            label: engine_label(&name),
            compiled: true,
            model: provider_model(schema, detail(&name), &name),
            streaming: provider_streaming(schema, detail(&name), &name),
            key_text,
            key_missing,
            key_ok,
            configured: cloud == name,
            key_file: String::new(),
            env_var: String::new(),
        });
    }
    let remote = schema
        .key("dictation.cloud_engine")
        .is_some_and(|k| k.choices.iter().any(|c| c == "remote"));
    if !remote {
        return out;
    }
    let presets = schema
        .key("whisper.remote_provider")
        .map(|k| k.choices.clone())
        .unwrap_or_default();
    let preset = schema.value_text("whisper.remote_provider");
    let remote_model = schema.value_text("whisper.remote_model");
    for id in &presets {
        let configured = cloud == "remote" && preset == *id;
        let mut row = Provider {
            id: format!("remote:{id}"),
            kind: ProviderKind::Preset,
            engine: "remote".into(),
            preset: id.clone(),
            label: format!("{} (Whisper API)", preset_label(id)),
            compiled: true,
            model: if configured {
                remote_model.clone()
            } else {
                String::new()
            },
            streaming: None,
            key_text: format!(
                "Key from VOXTYPE_{}_API_KEY or ~/.config/voxtype/keys/{id}",
                id.to_uppercase()
            ),
            key_missing: false,
            key_ok: false,
            configured,
            key_file: String::new(),
            env_var: String::new(),
        };
        // With the schema's preset data the row says what the CLI says;
        // `ready` decides the key state, the sentence is only shown.
        if let Some(info) = schema.remote_presets.iter().find(|p| p.id == *id) {
            if !info.display_name.is_empty() {
                row.label = info.display_name.clone();
            }
            row.model = if configured && !remote_model.is_empty() {
                remote_model.clone()
            } else {
                info.model.clone()
            };
            if !info.credentials.is_empty() {
                row.key_text = info.credentials.clone();
            }
            let missing = match info.ready {
                Some(ready) => Some(!ready),
                None if !info.credentials.is_empty() => Some(starts_with_no(&info.credentials)),
                None => None,
            };
            if let Some(missing) = missing {
                row.key_missing = missing;
                row.key_ok = !missing;
            }
            row.key_file = info.key_file.clone();
            row.env_var = info.env_var.clone();
        }
        out.push(row);
    }
    let custom = cloud == "remote" && (preset.is_empty() || !presets.contains(&preset));
    out.push(Provider {
        id: "remote".into(),
        kind: ProviderKind::Custom,
        engine: "remote".into(),
        preset: String::new(),
        label: if presets.is_empty() {
            "OpenAI-compatible server".into()
        } else {
            "Another OpenAI-compatible server".into()
        },
        compiled: true,
        model: if custom {
            remote_model.clone()
        } else {
            String::new()
        },
        streaming: None,
        key_text: "Your own server: its address and key go in its settings".into(),
        key_missing: false,
        key_ok: false,
        configured: custom,
        key_file: String::new(),
        env_var: String::new(),
    });
    out
}

/// A credentials sentence that says there is no key ("no usable API key: ...").
fn starts_with_no(text: &str) -> bool {
    text.split(|c: char| !c.is_alphanumeric())
        .next()
        .is_some_and(|w| w.eq_ignore_ascii_case("no"))
}

/// What `info engines` reports, else the engine's own `<engine>.model`.
fn provider_model(schema: &Schema, detail: Option<&EngineDetails>, engine: &str) -> String {
    if let Some(model) = detail.and_then(|d| d.model.clone()) {
        return model;
    }
    schema.value_text(&format!("{engine}.model"))
}

/// What `info engines` reports, else `<engine>.streaming`, else a `mode`
/// of batch, realtime, partials or streaming; else nothing, not a guess.
fn provider_streaming(
    schema: &Schema,
    detail: Option<&EngineDetails>,
    engine: &str,
) -> Option<bool> {
    if let Some(s) = detail.and_then(|d| d.streaming) {
        return Some(s);
    }
    if let Some(k) = schema.key(&format!("{engine}.streaming")) {
        return Some(k.value == Json::Bool(true));
    }
    match schema.value_text(&format!("{engine}.mode")).as_str() {
        "batch" => Some(false),
        "realtime" | "partials" | "streaming" => Some(true),
        _ => None,
    }
}

/// How to add a key for the provider in use. The window never handles a
/// key: it says where voxtype looks, and offers a command to copy.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyHelp {
    pub heading: String,
    pub text: String,
    pub command: Option<String>,
}

/// The id voxtype names a provider's key after: the engine, or the preset.
pub fn key_id(p: &Provider) -> &str {
    if p.kind == ProviderKind::Preset {
        &p.preset
    } else {
        &p.engine
    }
}

fn key_env(p: &Provider) -> String {
    if !p.env_var.is_empty() {
        return p.env_var.clone();
    }
    match p.kind {
        ProviderKind::Custom => "VOXTYPE_WHISPER_API_KEY".into(),
        _ if p.engine == "soniox" => "SONIOX_API_KEY".into(),
        _ => format!(
            "VOXTYPE_{}_API_KEY",
            key_id(p)
                .to_uppercase()
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                .collect::<String>()
        ),
    }
}

/// `settable`: the window can save the key with `voxtype keys set`.
pub fn key_help(p: &Provider, settable: bool) -> KeyHelp {
    let heading = format!("API key for {}", p.label);
    let file = if p.key_file.is_empty() {
        format!("~/.config/voxtype/keys/{}", key_id(p))
    } else {
        p.key_file.clone()
    };
    if p.engine == "soniox" {
        return KeyHelp {
            heading,
            text: "Set the API key in the Soniox settings, or set SONIOX_API_KEY in the voxtype \
                   service's environment. voxtype doctor checks it."
                .into(),
            command: None,
        };
    }
    if p.kind == ProviderKind::Custom {
        return KeyHelp {
            heading,
            text: format!(
                "Point remote_api_key_file in this server's settings at a file holding the key, \
                 or set {} in the voxtype service's environment. voxtype doctor checks it.",
                key_env(p)
            ),
            command: None,
        };
    }
    if settable {
        return KeyHelp {
            heading,
            text: format!(
                "Paste the key below to save it in {file}, readable only by you (mode 0600). Or \
                 set {} in the voxtype service's environment. voxtype doctor checks it.",
                key_env(p)
            ),
            command: None,
        };
    }
    let dir = file.rsplit_once('/').map_or(".", |(d, _)| d).to_string();
    KeyHelp {
        heading,
        text: format!(
            "Save the key in {file}, readable only by you (mode 0600), or set {} in the voxtype \
             service's environment. To save it, run this in a terminal, paste the key, then press Ctrl+D. \
             voxtype doctor checks it.",
            key_env(p)
        ),
        command: Some(format!("mkdir -p {dir} && (umask 077; cat > {file})")),
    }
}

// ------------------------------------------------------------ profiles

/// Why a profile name can't be used, or `None`. Bare TOML keys only, so the
/// name needs no quoting on the command line or in config.toml.
pub fn profile_name_problem(
    name: &str,
    profiles: &BTreeMap<String, Profile>,
    except: &str,
) -> Option<String> {
    let n = name.trim();
    if n.is_empty() {
        return Some("Give the profile a name.".into());
    }
    if !n
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Some("Use letters, digits, - and _ only.".into());
    }
    if n != except && profiles.contains_key(n) {
        return Some(format!("A profile named {n} already exists."));
    }
    None
}

/// The profile engine picker: follow the flipper, the two setups, then
/// every engine this build has. `(value, label)`, "" meaning unset.
pub fn profile_engine_options(
    schema: &Schema,
    dictation: &Dictation,
    cloud_label: Option<&str>,
    compiled: &dyn Fn(&str) -> Option<bool>,
) -> Vec<(String, String)> {
    let flipper = if dictation.source == "cloud" {
        "Cloud"
    } else {
        "Local"
    };
    let mut out = vec![
        (String::new(), format!("Follow the flipper ({flipper})")),
        (
            "local".into(),
            format!("Local ({})", engine_label(&dictation.local_setup_engine())),
        ),
        (
            "cloud".into(),
            format!("Cloud ({})", cloud_label.unwrap_or("not set up")),
        ),
    ];
    let names = ["dictation.local_engine", "dictation.cloud_engine"]
        .iter()
        .filter_map(|k| schema.key(k))
        .flat_map(|k| k.choices.clone());
    for name in names {
        if name == "remote" || compiled(&name) != Some(false) {
            let label = engine_label(&name);
            out.push((name, label));
        }
    }
    out
}

/// The engine whose models a profile's Model picker lists.
pub fn profile_model_engine(dictation: &Dictation, value: &str) -> String {
    match value {
        "local" => dictation.local_setup_engine(),
        "cloud" => dictation.cloud_key_engine(),
        "" if dictation.source == "cloud" && !dictation.cloud_engine.is_empty() => {
            dictation.cloud_key_engine()
        }
        "" => dictation.local_setup_engine(),
        "remote" => String::new(),
        other => other.to_string(),
    }
}

/// A profile field as a row: its `profile_keys` entry with this profile's
/// key and value. Set means written, so the value is also the file value.
pub fn profile_field(spec: &KeyEntry, name: &str, profile: &Profile) -> KeyEntry {
    let value = profile.values.get(&spec.key).cloned().unwrap_or(Json::Null);
    KeyEntry {
        key: profile_key(name, &spec.key),
        value: value.clone(),
        file_value: value,
        restart_required: false,
        ..spec.clone()
    }
}

/// Profile fields the Profiles page draws itself, with the panel's wording.
pub const PROFILE_CARD_FIELDS: [&str; 4] = ["engine", "model", "language", "streaming"];

/// The config key of one profile field.
pub fn profile_key(name: &str, field: &str) -> String {
    format!("profiles.{name}.{field}")
}

/// A Hyprland binding that already starts a profile.
#[derive(Debug, Clone, PartialEq)]
pub struct Binding {
    /// "SUPER CTRL + V"
    pub keys: String,
    /// "bindings.conf:12", relative to the Hyprland config directory.
    pub place: String,
}

/// Profile bindings in `grep -rsHn -- --profile <hypr dir>` output
/// (`path:line:text`). Commented lines are skipped. Both the hyprlang
/// (`bind = MODS, KEY, exec, ...`) and Lua (`o.bind("MODS + KEY", ...)`)
/// forms are read.
pub fn profile_bindings(lines: &str, hypr_dir: &str) -> BTreeMap<String, Vec<Binding>> {
    let dir = format!("{}/", hypr_dir.trim_end_matches('/'));
    let mut found: BTreeMap<String, Vec<Binding>> = BTreeMap::new();
    for line in lines.lines() {
        let mut parts = line.splitn(3, ':');
        let (Some(path), Some(num), Some(text)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        if num.parse::<u32>().is_err() {
            continue;
        }
        let text = text.trim();
        if text.starts_with('#') || text.starts_with("--") {
            continue;
        }
        let Some(name) = profile_in(text) else {
            continue;
        };
        let keys = hyprlang_keys(text)
            .or_else(|| lua_keys(text))
            .unwrap_or_else(|| "a binding".into());
        let place = format!("{}:{num}", path.strip_prefix(&dir).unwrap_or(path));
        found.entry(name).or_default().push(Binding { keys, place });
    }
    found
}

fn profile_in(text: &str) -> Option<String> {
    let at = text.find("--profile")? + "--profile".len();
    let rest = text[at..].trim_start_matches(['=', ' ', '"', '\'']);
    let name: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    (!name.is_empty()).then_some(name)
}

fn hyprlang_keys(text: &str) -> Option<String> {
    let (head, rest) = text.split_once('=')?;
    if !head.trim().starts_with("bind") {
        return None;
    }
    let mut fields = rest.split(',');
    let mods = fields.next()?.trim();
    let key = fields.next()?.trim();
    Some(if mods.is_empty() {
        key.to_string()
    } else {
        format!("{mods} + {key}")
    })
}

fn lua_keys(text: &str) -> Option<String> {
    let at = text.find("bind(")? + "bind(".len();
    let rest = &text[at..];
    let quote = rest.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let end = rest[1..].find(quote)?;
    Some(rest[1..1 + end].to_string())
}

/// The desktop the window runs on, for shortcut advice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Desktop {
    Hyprland,
    Gnome,
    Kde,
    Other,
}

/// `XDG_CURRENT_DESKTOP` (a colon list) and whether
/// `HYPRLAND_INSTANCE_SIGNATURE` is set.
pub fn desktop_from(current_desktop: &str, hyprland: bool) -> Desktop {
    let names: Vec<String> = current_desktop
        .split(':')
        .map(|s| s.trim().to_ascii_lowercase())
        .collect();
    if hyprland || names.iter().any(|n| n == "hyprland") {
        Desktop::Hyprland
    } else if names
        .iter()
        .any(|n| n == "gnome" || n == "ubuntu" || n == "unity")
    {
        Desktop::Gnome
    } else if names.iter().any(|n| n == "kde") {
        Desktop::Kde
    } else {
        Desktop::Other
    }
}

/// How to give a profile its own shortcut on this desktop.
#[derive(Debug, Clone, PartialEq)]
pub struct ShortcutHelp {
    pub text: String,
    /// Text to copy: a binding, or the command to bind.
    pub example: String,
    /// The desktop's shortcut settings, to open with a button.
    pub open_settings: Option<(String, Vec<String>)>,
}

pub fn start_command(name: &str) -> String {
    format!("voxtype record start --profile {name}")
}

pub fn toggle_command(name: &str) -> String {
    format!("voxtype record toggle --profile {name}")
}

/// Hyprland's push-to-talk binding for a profile, in the config language
/// the user's Hyprland reads: Lua (`hyprland.lua`, with Omarchy's `o.bind`
/// helper) or hyprlang.
pub fn hyprland_example(name: &str, lua: bool) -> String {
    if lua {
        format!(
            "o.bind(\"SUPER + CTRL + V\", \"Voxtype {name} (start)\", \"{}\")\n\
             o.bind(\"SUPER + CTRL + V\", \"Voxtype {name} (stop)\", \"voxtype record stop\", {{ release = true }})",
            start_command(name)
        )
    } else {
        format!(
            "bind = SUPER CTRL, V, exec, {}\nbindr = SUPER CTRL, V, exec, voxtype record stop",
            start_command(name)
        )
    }
}

pub fn shortcut_help(desktop: Desktop, name: &str, hypr_lua: bool) -> ShortcutHelp {
    match desktop {
        Desktop::Hyprland => ShortcutHelp {
            text: format!(
                "Add a push-to-talk binding like this to {}:",
                if hypr_lua {
                    "~/.config/hypr/bindings.lua"
                } else {
                    "your Hyprland config"
                }
            ),
            example: hyprland_example(name, hypr_lua),
            open_settings: None,
        },
        Desktop::Gnome => ShortcutHelp {
            text: "In Settings, open Keyboard, then View and Customize Shortcuts, then Custom \
                   Shortcuts, and add one that runs this command. GNOME shortcuts fire once per \
                   press, so the command toggles: press once to start, again to stop."
                .into(),
            example: toggle_command(name),
            open_settings: Some((
                "Open Keyboard Settings".into(),
                vec!["gnome-control-center".into(), "keyboard".into()],
            )),
        },
        Desktop::Kde => ShortcutHelp {
            text: "In System Settings, open Keyboard, then Shortcuts, choose Add New, then \
                   Command or Script, and give it this command. Press the shortcut once to \
                   start and again to stop."
                .into(),
            example: toggle_command(name),
            open_settings: Some((
                "Open Shortcut Settings".into(),
                vec!["systemsettings".into(), "kcm_keys".into()],
            )),
        },
        Desktop::Other => ShortcutHelp {
            text: "Bind a key in your desktop's shortcut settings to this command. It toggles: \
                   press once to start, again to stop."
                .into(),
            example: toggle_command(name),
            open_settings: None,
        },
    }
}

// ------------------------------------------------------------ in use now

/// What a running voxtype dictates with right now, from
/// `voxtype status --format json --extended`.
#[derive(Debug, Clone, PartialEq)]
pub struct ActiveSetup {
    /// Whether plain dictation runs the cloud setup. False for Cloud
    /// picked with no provider set up, which dictates locally.
    pub cloud: bool,
    /// The engine plain dictation runs (`remote` for Whisper remote).
    pub engine: String,
    /// That engine's model.
    pub model: String,
    /// `false` with `problem` when the daemon cannot run its setup (no
    /// API key, model not downloaded). `None` from a CLI without it.
    pub ready: Option<bool>,
    pub problem: String,
}

impl ActiveSetup {
    /// `None` when no daemon is running (status says stopped, or the
    /// `dictation` object was worked out from the file, `live: false`) or
    /// the CLI reports no `dictation` object or no engine. Never a guess.
    pub fn parse(doc: &Json) -> Option<Self> {
        let stopped = |k: &str| doc.get(k).and_then(Json::as_str) == Some("stopped");
        if stopped("class") || stopped("alt") {
            return None;
        }
        let d = doc.get("dictation")?;
        if d.get("live").and_then(Json::as_bool) == Some(false) {
            return None;
        }
        let engine = d.get("engine")?.as_str().filter(|e| !e.is_empty())?;
        // The daemon's own report wins over the file. A CLI from before
        // `fell_back` is judged by whether a cloud engine is set.
        let cloud = str_of(d, "source") == "cloud"
            && match d.get("fell_back").and_then(Json::as_bool) {
                Some(fell_back) => !fell_back,
                None => !str_of(d, "cloud_engine").is_empty(),
            };
        let model = match d.get("model") {
            Some(m) => m.as_str().unwrap_or_default().to_string(),
            None => str_of(doc, "model"),
        };
        Some(ActiveSetup {
            cloud,
            engine: engine.to_string(),
            model,
            ready: d.get("ready").and_then(Json::as_bool),
            problem: str_of(d, "problem"),
        })
    }

    /// The daemon reports it cannot dictate, and says why.
    pub fn not_ready(&self) -> bool {
        self.ready == Some(false) && !self.problem.is_empty()
    }
}

/// Whisper remote's name: its preset's (from the schema's
/// `remote_presets` when sent), else "OpenAI-compatible server".
pub fn remote_label(schema: &Schema) -> String {
    let preset = schema.value_text("whisper.remote_provider");
    if preset.is_empty() {
        return engine_label("remote");
    }
    schema
        .remote_presets
        .iter()
        .find(|p| p.id == preset && !p.display_name.is_empty())
        .map(|p| p.display_name.clone())
        .unwrap_or_else(|| preset_label(&preset))
}

/// The line saying which setup dictation uses now, worded as the panel
/// words it: "Dictating: Cloud (ElevenLabs)" or "Dictating: Local (Whisper
/// small)". It describes plain dictation, never a profile's recording.
/// `remote_name` is what Whisper remote is called here ([`remote_label`]).
pub fn in_use_text(active: &ActiveSetup, remote_name: &str) -> String {
    let name = if active.engine == "remote" && !remote_name.is_empty() {
        remote_name.to_string()
    } else {
        engine_label(&active.engine)
    };
    // A daemon that cannot dictate says why, in the tray's words.
    if active.not_ready() {
        let cloud = if active.cloud {
            format!("{name} Cloud: ")
        } else {
            String::new()
        };
        return format!("Not ready ({cloud}{})", active.problem);
    }
    if active.cloud {
        return format!("Dictating: Cloud ({name})");
    }
    let model = active.model.rsplit('/').next().unwrap_or_default();
    let model = if model.is_empty() {
        String::new()
    } else {
        format!(" {model}")
    };
    format!("Dictating: Local ({}{model})", engine_label(&active.engine))
}

// ------------------------------------------------------------ first run

/// The recommended model in `voxtype setup first-run --json`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Recommended {
    pub engine: String,
    pub model: String,
    pub download_bytes: u64,
    pub reason: String,
}

/// `voxtype setup first-run --json`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FirstRun {
    pub needs_choice: bool,
    pub local_model_ready: bool,
    pub cloud_configured: bool,
    pub recommended: Option<Recommended>,
}

impl FirstRun {
    pub fn parse(doc: &Json) -> Option<Self> {
        let needs_choice = doc.get("needs_choice")?.as_bool()?;
        Some(FirstRun {
            needs_choice,
            local_model_ready: doc
                .get("local_model_ready")
                .and_then(Json::as_bool)
                .unwrap_or(false),
            cloud_configured: doc
                .get("cloud_configured")
                .and_then(Json::as_bool)
                .unwrap_or(false),
            recommended: doc
                .get("recommended")
                .filter(|r| r.is_object())
                .map(|r| Recommended {
                    engine: str_of(r, "engine"),
                    model: str_of(r, "model"),
                    download_bytes: r.get("download_bytes").and_then(Json::as_u64).unwrap_or(0),
                    reason: str_of(r, "reason"),
                }),
        })
    }

    /// The download card's title.
    pub fn download_title(&self) -> String {
        match &self.recommended {
            Some(r) if !r.model.is_empty() => r.model.clone(),
            _ => "The recommended model".into(),
        }
    }

    /// The download card's detail line.
    pub fn download_detail(&self) -> String {
        let mut parts = Vec::new();
        let mut why = String::new();
        if let Some(r) = &self.recommended {
            if !r.engine.is_empty() {
                parts.push(engine_label(&r.engine));
            }
            if r.download_bytes > 0 {
                parts.push(format_bytes(r.download_bytes));
            }
            if !r.reason.is_empty() {
                why = format!("{} ", r.reason);
            }
        }
        let head = if parts.is_empty() {
            String::new()
        } else {
            format!("{}. ", parts.join(", "))
        };
        format!("{head}{why}Dictation runs on this computer, and your audio never leaves it.")
    }
}

/// Bytes for people: 1.6 GB, 640 MB, 12 KB.
pub fn format_bytes(n: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if n < 1000 {
        return format!("{n} B");
    }
    let mut v = n as f64;
    let mut unit = "B";
    for u in UNITS {
        if v < 1000.0 {
            break;
        }
        v /= 1000.0;
        unit = u;
    }
    if v < 10.0 {
        format!("{v:.1} {unit}")
    } else {
        format!("{v:.0} {unit}")
    }
}

/// One line of `--progress-format json` output.
#[derive(Debug, Clone, PartialEq)]
pub enum Progress {
    Bytes { file: String, pct: Option<f64> },
    Done,
    Error(String),
}

pub fn parse_progress(line: &str) -> Option<Progress> {
    let v: Json = serde_json::from_str(line.trim()).ok()?;
    match v.get("event")?.as_str()? {
        "progress" => Some(Progress::Bytes {
            file: str_of(&v, "file"),
            pct: v.get("pct").and_then(Json::as_f64),
        }),
        "done" => Some(Progress::Done),
        "error" => Some(Progress::Error(str_of(&v, "message"))),
        _ => None,
    }
}

/// Language choice from `voxtype info recommend --json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanguageChoice {
    pub code: String,
    pub name: String,
    pub native_name: String,
}

impl LanguageChoice {
    pub fn display_label(&self) -> String {
        if self.native_name.is_empty() || self.native_name == self.name {
            format!("{} ({})", self.name, self.code)
        } else {
            format!("{} — {} ({})", self.name, self.native_name, self.code)
        }
    }
}

/// Parsed `voxtype info recommend [--language <lang>] --json`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RecommendInfo {
    pub requested_language: String,
    pub device_tier: String,
    pub primary_engine: String,
    pub primary_model: String,
    pub primary_display_name: String,
    pub primary_backend: String,
    pub primary_device: String,
    pub primary_download_bytes: u64,
    pub primary_reason: String,
    pub fallback_engine: String,
    pub fallback_model: String,
    pub fallback_display_name: String,
    pub explanation: String,
    pub languages: Vec<LanguageChoice>,
}

impl RecommendInfo {
    pub fn parse(doc: &Json) -> Option<Self> {
        let rec = doc.get("recommendation")?;
        let primary = rec.get("primary")?;
        let fallback = rec.get("fallback");
        let languages = doc
            .get("languages")
            .and_then(Json::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|l| {
                        Some(LanguageChoice {
                            code: l.get("code")?.as_str()?.to_string(),
                            name: str_of(l, "name"),
                            native_name: str_of(l, "native_name"),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Some(RecommendInfo {
            requested_language: str_of(rec, "requested_language"),
            device_tier: str_of(rec, "device_tier"),
            primary_engine: str_of(primary, "engine"),
            primary_model: str_of(primary, "model"),
            primary_display_name: str_of(primary, "display_name"),
            primary_backend: str_of(primary, "backend"),
            primary_device: str_of(primary, "device"),
            primary_download_bytes: primary
                .get("download_bytes")
                .and_then(Json::as_u64)
                .unwrap_or(0),
            primary_reason: str_of(primary, "reason"),
            fallback_engine: fallback.map(|f| str_of(f, "engine")).unwrap_or_default(),
            fallback_model: fallback.map(|f| str_of(f, "model")).unwrap_or_default(),
            fallback_display_name: fallback
                .map(|f| str_of(f, "display_name"))
                .unwrap_or_default(),
            explanation: str_of(rec, "explanation"),
            languages,
        })
    }
}

/// Output driver order presets for `output.driver_order` pickers, ordered with
/// the most appropriate choice for `desktop` first.
pub fn driver_order_presets(desktop: Desktop) -> Vec<(&'static str, &'static str)> {
    match desktop {
        Desktop::Kde => vec![
            (
                "kwin-type, dotool, ydotool, clipboard",
                "kwin-type, dotool, ydotool, clipboard (KDE Wayland)",
            ),
            (
                "kwtype, portal, dotool, clipboard",
                "kwtype, portal, dotool, clipboard (KDE fallback)",
            ),
            (
                "wtype, dotool, ydotool, clipboard",
                "wtype, dotool, ydotool, clipboard (wlroots)",
            ),
            (
                "dotool, ydotool, clipboard",
                "dotool, ydotool, clipboard (uinput)",
            ),
        ],
        _ => vec![
            (
                "wtype, dotool, ydotool, clipboard",
                "wtype, dotool, ydotool, clipboard (Wayland)",
            ),
            (
                "kwin-type, dotool, ydotool, clipboard",
                "kwin-type, dotool, ydotool, clipboard (KDE Wayland)",
            ),
            (
                "dotool, ydotool, clipboard",
                "dotool, ydotool, clipboard (uinput)",
            ),
            (
                "xdotool, ydotool, dotool, clipboard",
                "xdotool, ydotool, dotool, clipboard (X11)",
            ),
        ],
    }
}

/// Configuration Health section name shared by the GTK settings window,
/// terminal settings, and external panels (#1016).
pub const HEALTH_SECTION: &str = "Health";

/// Pure view model for the Configuration Health page in graphical settings,
/// parsed directly from `voxtype advise --json` so CLI, TUI, and GUI never
/// disagree.
#[derive(Debug, Clone, PartialEq)]
pub struct HealthView {
    pub report: crate::advisor::AdvisorReport,
}

impl HealthView {
    /// Parse the JSON document printed by `voxtype advise --json`.
    pub fn parse(doc: &Json) -> Result<Self, String> {
        let report: crate::advisor::AdvisorReport = serde_json::from_value(doc.clone())
            .map_err(|e| format!("invalid advisor report JSON: {e}"))?;
        Ok(Self { report })
    }

    /// Build directly from an in-process [`crate::advisor::AdvisorReport`].
    pub fn from_report(report: crate::advisor::AdvisorReport) -> Self {
        Self { report }
    }

    /// CLI arguments to invoke for each user action on a suggestion, so the
    /// graphical settings app delegates writes/dismiss/undo to the same CLI
    /// path without duplicating config mutation logic.
    pub fn review_args(id: &str) -> Vec<String> {
        vec!["advise".into(), "review".into(), id.into(), "--json".into()]
    }

    pub fn apply_args(id: &str) -> Vec<String> {
        vec![
            "advise".into(),
            "apply".into(),
            id.into(),
            "--yes".into(),
            "--json".into(),
        ]
    }

    pub fn dismiss_args(id: &str, snooze_days: Option<u64>) -> Vec<String> {
        let mut args = vec!["advise".into(), "dismiss".into(), id.into()];
        if let Some(days) = snooze_days {
            args.push("--snooze-days".into());
            args.push(days.to_string());
        }
        args.push("--json".into());
        args
    }

    pub fn undo_args() -> Vec<String> {
        vec!["advise".into(), "undo".into(), "--json".into()]
    }

    pub fn cleanup_binaries_args() -> Vec<String> {
        vec![
            "setup".into(),
            "migrate".into(),
            "--cleanup-binaries".into(),
            "--yes".into(),
            "--elevate".into(),
            "--json".into(),
        ]
    }

    pub fn benchmark_args() -> Vec<String> {
        vec![
            "advise".into(),
            "benchmark".into(),
            "--consent".into(),
            "--json".into(),
        ]
    }

    pub fn calibrate_args() -> Vec<String> {
        vec!["setup".into(), "calibrate".into()]
    }

    /// One-line summary for a sidebar badge or status banner.
    pub fn summary_banner(&self) -> String {
        if self.report.healthy {
            "All good — no configuration suggestions".into()
        } else {
            let n = self.report.suggestions.len();
            if n == 1 {
                "1 configuration suggestion available".into()
            } else {
                format!("{n} configuration suggestions available")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn entry(key: &str, ty: &str) -> Json {
        json!({"key": key, "type": ty, "section": "Engine", "label": key,
               "description": "", "value": null, "file_value": null,
               "compiled": true, "restart_required": true})
    }

    fn schema_with(keys: Vec<Json>, extra: Json) -> Schema {
        let mut doc = json!({"keys": keys, "engine": "whisper", "config_path": "/c.toml"});
        if let (Some(d), Some(e)) = (doc.as_object_mut(), extra.as_object()) {
            for (k, v) in e {
                d.insert(k.clone(), v.clone());
            }
        }
        Schema::parse(&doc).unwrap()
    }

    fn setup_schema(source: &str, local: Json, cloud: Json, written: bool) -> Schema {
        let file = |v: &Json| if written { v.clone() } else { Json::Null };
        let mut keys = vec![
            json!({"key": "engine", "type": "enum", "section": "Engine", "label": "Engine",
                   "choices": ["whisper", "parakeet", "soniox"], "value": "whisper",
                   "file_value": "whisper", "restart_required": true}),
            json!({"key": "dictation.source", "type": "enum", "section": "Engine",
                   "choices": ["local", "cloud"], "value": source,
                   "file_value": file(&json!(source)), "restart_required": false}),
            json!({"key": "dictation.local_engine", "type": "dynamic_enum",
                   "source": "local_engines", "section": "Engine",
                   "choices": ["whisper", "parakeet"], "value": local,
                   "file_value": file(&local), "restart_required": false}),
            json!({"key": "dictation.cloud_engine", "type": "dynamic_enum",
                   "source": "cloud_engines", "section": "Engine",
                   "choices": ["soniox", "remote"], "value": cloud,
                   "file_value": file(&cloud), "restart_required": false}),
            json!({"key": "whisper.remote_provider", "type": "enum", "section": "Engine",
                   "choices": ["groq", "openai"], "value": null, "engine": "whisper"}),
        ];
        keys.push(entry("audio.device", "string"));
        Schema::parse(&json!({"keys": keys, "engine": "whisper"})).unwrap()
    }

    #[test]
    fn every_schema_type_gets_its_control() {
        let mut keys = vec![
            entry("a.flag", "bool"),
            json!({"key": "a.count", "type": "int", "min": 1, "max": 256}),
            json!({"key": "a.volume", "type": "float", "min": 0.0, "max": 1.0}),
            json!({"key": "a.delay", "type": "float", "min": 0.0, "max": 30.0}),
            json!({"key": "a.mode", "type": "enum", "choices": ["x", "y"]}),
            json!({"key": "a.key", "type": "enum", "choices": ["F9"], "open": true}),
            json!({"key": "a.model", "type": "dynamic_enum", "source": "models"}),
            json!({"key": "dictation.local_engine", "type": "dynamic_enum",
                   "source": "local_engines", "choices": ["whisper"]}),
            entry("a.prompt", "string"),
            entry("whisper.remote_api_key", "string"),
            entry("text.replacements", "map_string"),
        ];
        keys.push(entry("a.future", "something_new"));
        let s = schema_with(keys, json!({}));
        let c = |k: &str| control_for(s.key(k).unwrap());
        assert_eq!(c("a.flag"), Control::Switch);
        assert_eq!(c("a.count"), Control::Int { min: 1, max: 256 });
        assert_eq!(
            c("a.volume"),
            Control::Float {
                min: 0.0,
                max: 1.0,
                digits: 2
            }
        );
        assert_eq!(
            c("a.delay"),
            Control::Float {
                min: 0.0,
                max: 30.0,
                digits: 1
            }
        );
        assert_eq!(
            c("a.mode"),
            Control::Choice {
                choices: vec!["x".into(), "y".into()],
                open: false
            }
        );
        assert!(matches!(c("a.key"), Control::Choice { open: true, .. }));
        assert_eq!(
            c("a.model"),
            Control::Dynamic {
                source: "models".into()
            }
        );
        assert!(matches!(
            c("dictation.local_engine"),
            Control::Choice { open: false, .. }
        ));
        assert_eq!(c("a.prompt"), Control::Text { secret: false });
        assert_eq!(c("whisper.remote_api_key"), Control::Text { secret: true });
        assert_eq!(c("text.replacements"), Control::None);
        // A type a newer CLI adds still gets a usable row.
        assert_eq!(c("a.future"), Control::Text { secret: false });
    }

    #[test]
    fn edits_become_set_or_unset() {
        let int = Control::Int { min: 1, max: 10 };
        assert_eq!(write_for(&int, " 4 "), Ok(Write::Set("4".into())));
        assert_eq!(write_for(&int, ""), Ok(Write::Unset));
        assert!(write_for(&int, "11").is_err());
        assert!(write_for(&int, "four").is_err());
        let float = Control::Float {
            min: 0.0,
            max: 1.0,
            digits: 2,
        };
        assert_eq!(
            write_for(&float, "0.30000000000000004"),
            Ok(Write::Set("0.3".into()))
        );
        assert_eq!(write_for(&float, "1"), Ok(Write::Set("1".into())));
        assert!(write_for(&float, "NaN").is_err());
        let closed = Control::Choice {
            choices: vec!["a".into()],
            open: false,
        };
        assert!(write_for(&closed, "b").is_err());
        let open = Control::Choice {
            choices: vec!["a".into()],
            open: true,
        };
        assert_eq!(write_for(&open, "b"), Ok(Write::Set("b".into())));
        assert_eq!(
            write_for(&Control::Text { secret: false }, "  "),
            Ok(Write::Unset)
        );
        assert_eq!(
            write_for(&Control::Switch, "true"),
            Ok(Write::Set("true".into()))
        );
    }

    #[test]
    fn sections_follow_the_schema_with_profiles_after_engine() {
        let mut audio = entry("audio.device", "string");
        audio["section"] = json!("Audio");
        let mut gone = entry("parakeet.model", "string");
        gone["section"] = json!("Uncompiled");
        gone["compiled"] = json!(false);
        let s = setup_schema("local", json!("whisper"), json!(null), false);
        assert_eq!(
            s.sections(),
            vec![
                BASICS_SECTION,
                LOCAL_SECTION,
                CLOUD_SECTION,
                PROFILES_SECTION
            ]
        );
        assert_eq!(canonical_section("Engine"), LOCAL_SECTION);
        let mut history = entry("history.enabled", "bool");
        history["section"] = json!("History");
        let mut later = entry("future.key", "bool");
        later["section"] = json!("Future");
        let legacy = schema_with(
            vec![later, history, entry("engine", "enum"), audio, gone],
            json!({}),
        );
        assert_eq!(
            legacy.sections(),
            vec!["Engine", "Audio", "History", "Future"]
        );
    }

    #[test]
    fn per_engine_keys_follow_the_setup_being_edited() {
        let mut keys: Vec<Json> = vec![
            json!({"key": "dictation.source", "type": "enum", "section": "Engine",
                   "value": "local"}),
            json!({"key": "dictation.local_engine", "type": "dynamic_enum",
                   "section": "Engine", "value": "parakeet"}),
            json!({"key": "dictation.cloud_engine", "type": "dynamic_enum",
                   "section": "Engine", "value": "remote"}),
            json!({"key": "engine", "type": "enum", "section": "Engine", "value": "parakeet"}),
            json!({"key": "parakeet.model", "type": "dynamic_enum", "source": "models",
                   "section": "Engine", "engine": "parakeet", "value": "nemo.gguf"}),
            json!({"key": "parakeet.decoder", "type": "enum", "section": "Engine",
                   "engine": "parakeet", "onnx_model_only": true}),
            json!({"key": "whisper.model", "type": "dynamic_enum", "source": "models",
                   "section": "Engine", "engine": "whisper"}),
            json!({"key": "whisper.remote_endpoint", "type": "string", "section": "Engine",
                   "engine": "whisper"}),
            json!({"key": "soniox.model", "type": "string", "section": "Engine",
                   "engine": "soniox"}),
            json!({"key": "gpu_isolation", "type": "bool", "section": "Engine"}),
        ];
        keys.push(
            json!({"key": "uncompiled", "type": "bool", "section": "Engine",
                         "compiled": false}),
        );
        let s = Schema::parse(&json!({"keys": keys, "engine": "parakeet"})).unwrap();
        let d = Dictation::from_schema(&s);
        let names = |view| -> Vec<String> {
            visible_keys(&s, &d, "Engine", view, "")
                .iter()
                .map(|k| k.key.clone())
                .collect()
        };
        // The GGUF model hides the ONNX-only decoder.
        assert_eq!(
            names(Some(SetupView::Local)),
            ["parakeet.model", "gpu_isolation"]
        );
        // Remote is Whisper's remote keys, and nothing engine-wide.
        assert_eq!(names(Some(SetupView::Cloud)), ["whisper.remote_endpoint"]);
        // A search crosses sections and follows the engine in effect.
        let found: Vec<_> = visible_keys(&s, &d, "Audio", None, "MODEL")
            .iter()
            .map(|k| k.key.clone())
            .collect();
        assert_eq!(found, ["parakeet.model"]);
    }

    #[test]
    fn without_setups_the_engine_key_is_a_plain_row() {
        let keys = vec![
            json!({"key": "engine", "type": "enum", "section": "Engine", "value": "whisper"}),
            json!({"key": "whisper.remote_endpoint", "type": "string", "section": "Engine",
                   "engine": "whisper"}),
        ];
        let s = Schema::parse(&json!({"keys": keys, "engine": "whisper"})).unwrap();
        let d = Dictation::from_schema(&s);
        assert!(!d.setup_mode);
        let names: Vec<_> = visible_keys(&s, &d, "Engine", None, "")
            .iter()
            .map(|k| k.key.clone())
            .collect();
        assert_eq!(names, ["engine", "whisper.remote_endpoint"]);
    }

    #[test]
    fn restart_banner_counts_only_keys_that_need_one() {
        let mut keys = vec![
            json!({"key": "audio.device", "type": "string", "label": "Microphone",
                   "file_value": null, "restart_required": true}),
            json!({"key": "history.enabled", "type": "bool", "label": "History",
                   "file_value": null, "restart_required": false}),
            json!({"key": "engine", "type": "enum", "label": "Engine",
                   "file_value": "whisper", "restart_required": true}),
        ];
        let before = Schema::parse(&json!({"keys": keys.clone()})).unwrap();
        let baseline = restart_baseline(&before);
        keys[1]["file_value"] = json!(true);
        let live_only = Schema::parse(&json!({"keys": keys.clone()})).unwrap();
        assert!(restart_changes(&baseline, &live_only).is_empty());
        keys[0]["file_value"] = json!("USB");
        keys[2]["file_value"] = json!("parakeet");
        let both = Schema::parse(&json!({"keys": keys.clone()})).unwrap();
        assert_eq!(restart_changes(&baseline, &both), ["Microphone", "Engine"]);
        assert_eq!(
            restart_banner(&restart_changes(&baseline, &both)),
            "Microphone and Engine change when voxtype restarts."
        );
        // Once [dictation] exists, the legacy engine key follows the setups,
        // which the daemon reads live.
        keys.push(json!({"key": "dictation.source", "type": "enum",
                         "file_value": "cloud", "restart_required": false}));
        let with_table = Schema::parse(&json!({"keys": keys})).unwrap();
        assert_eq!(restart_changes(&baseline, &with_table), ["Microphone"]);
        assert_eq!(
            restart_banner(&["A".into(), "B".into(), "C".into()]),
            "A, B and C change when voxtype restarts."
        );
    }

    #[test]
    fn live_profile_fields_need_no_restart() {
        let doc = |profiles: Json, keys: bool| {
            let mut d = json!({"keys": [], "profiles": profiles});
            if keys {
                d["profile_keys"] = json!([
                    {"key": "profiles.<name>.engine", "field": "engine", "type": "dynamic_enum",
                     "restart_required": false},
                    {"key": "profiles.<name>.language", "field": "language", "type": "string",
                     "restart_required": false},
                ]);
            }
            Schema::parse(&d).unwrap()
        };
        let empty_vocab = json!({"terms": [], "terms_file": null});
        let before = doc(
            json!({"code": {"engine": "local", "vocabulary": empty_vocab}}),
            true,
        );
        let baseline = restart_baseline(&before);
        // A live field, a new profile with live fields only, a rename.
        let after = doc(
            json!({"code2": {"engine": "cloud", "language": "en", "vocabulary": empty_vocab},
                   "meeting": {"engine": "cloud", "model": null}}),
            true,
        );
        assert!(restart_changes(&baseline, &after).is_empty());
        // Vocabulary is read at startup.
        let vocab = doc(
            json!({"code": {"engine": "local", "vocabulary": {"terms": ["Kubernetes"]}}}),
            true,
        );
        assert_eq!(restart_changes(&baseline, &vocab), [PROFILES_SECTION]);
        // An older CLI lists no live fields, so any profile change counts.
        let old_before = doc(json!({"code": {"engine": "local"}}), false);
        let old_after = doc(json!({"code": {"engine": "cloud"}}), false);
        assert_eq!(
            restart_changes(&restart_baseline(&old_before), &old_after),
            [PROFILES_SECTION]
        );
    }

    #[test]
    fn profile_fields_become_rows_for_their_profile() {
        let s = Schema::parse(&json!({
            "keys": [],
            "profile_keys": [{"key": "profiles.<name>.output_mode", "field": "output_mode",
                              "type": "enum", "choices": ["type", "paste"],
                              "label": "Output", "restart_required": false}],
            "profiles": {"code": {"output_mode": "paste", "engine": null}},
            "cli_features": ["config-set-json", "profile-keys"]
        }))
        .unwrap();
        assert!(s.cli_has("config-set-json"));
        assert!(!s.cli_has("select-model-keep-source"));
        assert!(!Schema::parse(&json!({"keys": []}))
            .unwrap()
            .cli_has("profile-keys"));
        let row = profile_field(&s.profile_keys[0], "code", &s.profiles["code"]);
        assert_eq!(row.key, "profiles.code.output_mode");
        assert_eq!(row.value, json!("paste"));
        assert_eq!(row.file_value, json!("paste"));
        assert!(!row.restart_required);
        assert!(matches!(
            control_for(&row),
            Control::Choice { open: false, .. }
        ));
    }

    #[test]
    fn flipper_text_and_badges_match_the_panel() {
        let s = setup_schema("cloud", json!("whisper"), json!(null), true);
        let d = Dictation::from_schema(&s);
        assert!(d.cloud_falls_back());
        assert!(d.in_use(SetupView::Local));
        assert!(!d.in_use(SetupView::Cloud));
        assert!(d
            .status_text("", "", false)
            .starts_with("Cloud is selected, but no cloud"));
        assert_eq!(d.new_profile_engine(), "cloud");

        let s = setup_schema("cloud", json!("whisper"), json!("soniox"), true);
        let d = Dictation::from_schema(&s);
        assert!(d.table_written);
        assert!(d.in_use(SetupView::Cloud));
        assert_eq!(
            d.status_text("Whisper", "Soniox", false),
            "Dictation uses Cloud (Soniox). A profile can use the other setup from its own shortcut."
        );
        assert_eq!(d.new_profile_engine(), "local");
        assert_eq!(
            d.status_text("Whisper", "Soniox", true),
            "A profile can use the other setup from its own shortcut."
        );

        let s = setup_schema("local", json!(null), json!(null), false);
        let d = Dictation::from_schema(&s);
        assert!(!d.table_written);
        assert_eq!(d.local_setup_engine(), "whisper");
    }

    #[test]
    fn providers_list_engines_presets_and_a_custom_server() {
        let s = setup_schema("cloud", json!("whisper"), json!("remote"), true);
        let mut doc = json!({"keys": []});
        doc["keys"] = Json::Array(
            s.keys
                .iter()
                .map(|k| {
                    let mut v = json!({"key": k.key, "type": k.ty, "choices": k.choices,
                                       "value": k.value, "file_value": k.file_value});
                    if k.key == "whisper.remote_provider" {
                        v["value"] = json!("groq");
                    }
                    v
                })
                .collect(),
        );
        let s = Schema::parse(&doc).unwrap();
        // info engines: a cloud engine this build lacks gets no row; the
        // reported model and streaming are the row's facts.
        let engines = parse_engines(&json!([
            {"name": "whisper", "location": "cloud", "compiled": true},
            {"name": "soniox", "location": "cloud", "compiled": true,
             "credentials": "no usable API key: set SONIOX_API_KEY", "model": "stt-rt-v3",
             "streaming": true},
            {"name": "elevenlabs", "location": "cloud", "compiled": false},
        ]));
        let providers = cloud_providers(&s, &engines);
        let ids: Vec<_> = providers.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, ["soniox", "remote:groq", "remote:openai", "remote"]);
        assert!(providers[0].key_missing && !providers[0].key_ok);
        assert_eq!(
            providers[0].facts(),
            "stt-rt-v3  \u{b7}  streaming: text appears while you speak"
        );
        assert_eq!(providers[1].label, "Groq (Whisper API)");
        assert!(providers[1].configured);
        assert!(!providers[3].configured);
        assert_eq!(providers[3].label, "Another OpenAI-compatible server");
        assert_eq!(
            providers[3].key_text,
            "Your own server: its address and key go in its settings"
        );
        // keys set saves it: no command to copy, the entry instead.
        let settable = key_help(&providers[1], true);
        assert!(settable.command.is_none());
        assert!(settable
            .text
            .starts_with("Paste the key below to save it in ~/.config/voxtype/keys/groq"));
        // Without locations, the schema's list stands in.
        let old = cloud_providers(&s, &[]);
        assert_eq!(old[0].id, "soniox");

        let groq = key_help(&providers[1], false);
        assert_eq!(
            groq.command.as_deref(),
            Some(
                "mkdir -p ~/.config/voxtype/keys && (umask 077; cat > ~/.config/voxtype/keys/groq)"
            )
        );
        assert!(groq.text.contains("VOXTYPE_GROQ_API_KEY"));
        assert!(key_help(&providers[0], false).command.is_none());
        assert!(key_help(&providers[3], false)
            .text
            .contains("VOXTYPE_WHISPER_API_KEY"));
    }

    #[test]
    fn remote_presets_from_the_schema_name_and_key_the_rows() {
        let s = Schema::parse(&json!({
            "keys": [
                {"key": "dictation.source", "type": "enum", "value": "cloud"},
                {"key": "dictation.cloud_engine", "type": "dynamic_enum",
                 "choices": ["remote"], "value": "remote"},
                {"key": "whisper.remote_provider", "type": "enum",
                 "choices": ["groq", "openai"], "value": "groq", "engine": "whisper"},
                {"key": "whisper.remote_model", "type": "string", "value": null,
                 "engine": "whisper"},
            ],
            "remote_presets": [
                {"id": "groq", "display_name": "Groq", "model": "whisper-large-v3-turbo",
                 "credentials": "not checked yet", "ready": false,
                 "key_file": "~/.config/voxtype/keys/groq", "env_vars": ["GROQ_API_KEY"]},
                {"id": "openai", "display_name": "OpenAI", "credentials": "no key", "ready": true},
            ]
        }))
        .unwrap();
        let p = cloud_providers(&s, &[]);
        assert_eq!(p[0].label, "Groq");
        assert_eq!(p[0].model, "whisper-large-v3-turbo");
        // `ready` decides, not the sentence.
        assert!(p[0].key_missing && !p[0].key_ok);
        assert!(p[1].key_ok, "ready wins over a sentence starting with no");
        let help = key_help(&p[0], false);
        assert!(help.text.contains("GROQ_API_KEY"), "{}", help.text);
        assert_eq!(remote_label(&s), "Groq");
    }

    #[test]
    fn a_daemon_that_cannot_dictate_says_why() {
        let parse =
            |d: Json| ActiveSetup::parse(&json!({"class": "idle", "dictation": d})).unwrap();
        set_engine_display_names(BTreeMap::from([(
            "elevenlabs".to_string(),
            "ElevenLabs".to_string(),
        )]));
        let cloud = parse(
            json!({"source": "cloud", "engine": "elevenlabs", "cloud_engine":
            "elevenlabs", "live": true, "fell_back": false, "ready": false,
            "problem": "no API key"}),
        );
        assert!(cloud.not_ready());
        assert_eq!(
            in_use_text(&cloud, ""),
            "Not ready (ElevenLabs Cloud: no API key)"
        );
        let local = parse(
            json!({"source": "local", "engine": "whisper", "model": "small",
            "live": true, "ready": false, "problem": "model not downloaded"}),
        );
        assert_eq!(in_use_text(&local, ""), "Not ready (model not downloaded)");
        // Ready, or a CLI without the field: the Dictating line.
        let ready = parse(
            json!({"source": "local", "engine": "whisper", "model": "small",
            "live": true, "ready": true}),
        );
        assert!(!ready.not_ready());
        assert_eq!(in_use_text(&ready, ""), "Dictating: Local (Whisper small)");
    }

    #[test]
    fn profile_names_are_bare_toml_keys() {
        let mut existing = BTreeMap::new();
        existing.insert("code".to_string(), Profile::default());
        assert!(profile_name_problem("", &existing, "").is_some());
        assert!(profile_name_problem("two words", &existing, "").is_some());
        assert!(profile_name_problem("ünï", &existing, "").is_some());
        assert_eq!(
            profile_name_problem("code", &existing, ""),
            Some("A profile named code already exists.".into())
        );
        assert_eq!(profile_name_problem("code", &existing, "code"), None);
        assert_eq!(profile_name_problem("meet_2-b", &existing, ""), None);
    }

    #[test]
    fn profile_engine_options_lead_with_the_setups() {
        let s = setup_schema("local", json!("parakeet"), json!("soniox"), true);
        let d = Dictation::from_schema(&s);
        let opts = profile_engine_options(&s, &d, Some("Soniox"), &|n| {
            (n == "parakeet").then_some(false)
        });
        let values: Vec<_> = opts.iter().map(|(v, _)| v.as_str()).collect();
        assert_eq!(
            values,
            ["", "local", "cloud", "whisper", "soniox", "remote"]
        );
        assert_eq!(opts[0].1, "Follow the flipper (Local)");
        assert_eq!(opts[2].1, "Cloud (Soniox)");
        assert_eq!(profile_model_engine(&d, ""), "parakeet");
        assert_eq!(profile_model_engine(&d, "cloud"), "soniox");
        assert_eq!(profile_model_engine(&d, "remote"), "");
    }

    #[test]
    fn hyprland_bindings_are_found_in_both_config_languages() {
        let grep = "\
/home/u/.config/hypr/bindings.conf:12:bind = SUPER CTRL, V, exec, voxtype record start --profile code
/home/u/.config/hypr/bindings.conf:13:# bind = SUPER, X, exec, voxtype record start --profile old
/home/u/.config/hypr/bindings.lua:40:o.bind(\"SUPER + M\", \"Meeting (start)\", \"voxtype record start --profile=meeting\")
/home/u/.config/hypr/bindings.lua:41:-- o.bind(\"SUPER + N\", \"Gone\", \"voxtype record start --profile gone\")
/elsewhere/x.conf:3:bindd = , F8, Dictate, exec, voxtype record toggle --profile 'code'
not a grep line";
        let found = profile_bindings(grep, "/home/u/.config/hypr");
        assert_eq!(found.len(), 2, "{found:?}");
        assert_eq!(
            found["code"],
            vec![
                Binding {
                    keys: "SUPER CTRL + V".into(),
                    place: "bindings.conf:12".into()
                },
                Binding {
                    keys: "F8".into(),
                    place: "/elsewhere/x.conf:3".into()
                },
            ]
        );
        assert_eq!(found["meeting"][0].keys, "SUPER + M");
    }

    #[test]
    fn shortcut_advice_fits_the_desktop() {
        assert_eq!(desktop_from("Hyprland", false), Desktop::Hyprland);
        assert_eq!(desktop_from("", true), Desktop::Hyprland);
        assert_eq!(desktop_from("ubuntu:GNOME", false), Desktop::Gnome);
        assert_eq!(desktop_from("KDE", false), Desktop::Kde);
        assert_eq!(desktop_from("sway", false), Desktop::Other);
        let gnome = shortcut_help(Desktop::Gnome, "code", false);
        assert_eq!(gnome.example, "voxtype record toggle --profile code");
        assert_eq!(
            gnome.open_settings.unwrap().1,
            ["gnome-control-center", "keyboard"]
        );
        let kde = shortcut_help(Desktop::Kde, "code", false);
        assert_eq!(kde.open_settings.unwrap().1, ["systemsettings", "kcm_keys"]);
        let hypr = shortcut_help(Desktop::Hyprland, "code", false);
        assert!(hypr
            .example
            .starts_with("bind = SUPER CTRL, V, exec, voxtype record start --profile code"));
        let lua = shortcut_help(Desktop::Hyprland, "code", true);
        assert_eq!(
            lua.example,
            "o.bind(\"SUPER + CTRL + V\", \"Voxtype code (start)\", \"voxtype record start --profile code\")\n\
             o.bind(\"SUPER + CTRL + V\", \"Voxtype code (stop)\", \"voxtype record stop\", { release = true })"
        );
    }

    #[test]
    fn first_run_reads_the_cli_and_words_the_cards() {
        assert_eq!(FirstRun::parse(&json!({"error": "unknown"})), None);
        let fr = FirstRun::parse(&json!({
            "needs_choice": true, "local_model_ready": false, "cloud_configured": false,
            "recommended": {"engine": "parakeet", "model": "parakeet-tdt-0.6b-v3",
                            "download_bytes": 640_000_000u64,
                            "reason": "Fast on this CPU."}
        }))
        .unwrap();
        assert!(fr.needs_choice);
        assert_eq!(fr.download_title(), "parakeet-tdt-0.6b-v3");
        assert_eq!(
            fr.download_detail(),
            "Parakeet, 640 MB. Fast on this CPU. Dictation runs on this computer, and your \
             audio never leaves it."
        );
        let bare = FirstRun::parse(&json!({"needs_choice": false})).unwrap();
        assert_eq!(bare.download_title(), "The recommended model");
        assert_eq!(format_bytes(1_600_000_000), "1.6 GB");
        assert_eq!(format_bytes(999), "999 B");
    }

    #[test]
    fn the_setup_in_use_comes_from_a_running_daemon() {
        let line = |doc: Json| ActiveSetup::parse(&doc).map(|a| in_use_text(&a, ""));
        // The daemon's own report: its model, and Cloud unless it fell back.
        assert_eq!(
            line(json!({"class": "idle", "model": "ignored",
                        "dictation": {"source": "local", "engine": "whisper",
                                      "model": "/m/small", "live": true, "fell_back": false}})),
            Some("Dictating: Local (Whisper small)".into())
        );
        set_engine_display_names(BTreeMap::from([(
            "elevenlabs".to_string(),
            "ElevenLabs".to_string(),
        )]));
        assert_eq!(
            line(json!({"class": "idle",
                        "dictation": {"source": "cloud", "engine": "elevenlabs",
                                      "model": "scribe_v2", "cloud_engine": "elevenlabs",
                                      "live": true, "fell_back": false}})),
            Some("Dictating: Cloud (ElevenLabs)".into())
        );
        // Cloud with nothing set up dictates locally: fell_back wins, even
        // over a cloud engine in the file.
        assert_eq!(
            line(json!({"class": "idle",
                        "dictation": {"source": "cloud", "engine": "whisper", "model": "base.en",
                                      "cloud_engine": "soniox", "live": true, "fell_back": true}})),
            Some("Dictating: Local (Whisper base.en)".into())
        );
        // Whisper remote is named by its preset.
        let remote = ActiveSetup::parse(&json!({"class": "idle",
            "dictation": {"source": "cloud", "engine": "remote", "model": "whisper-large-v3",
                          "cloud_engine": "remote", "live": true, "fell_back": false}}))
        .unwrap();
        assert_eq!(in_use_text(&remote, "Groq"), "Dictating: Cloud (Groq)");
        assert_eq!(
            in_use_text(&remote, ""),
            "Dictating: Cloud (OpenAI-compatible server)"
        );
        // A CLI from before `live`/`fell_back`/`model`: the cloud engine
        // decides, and the top-level model is used.
        assert_eq!(
            line(json!({"alt": "idle", "model": "base.en",
                        "dictation": {"source": "cloud", "engine": "whisper",
                                      "cloud_engine": null}})),
            Some("Dictating: Local (Whisper base.en)".into())
        );
        // Hidden: stopped, worked out from the file, no object, no engine.
        assert_eq!(
            line(
                json!({"class": "stopped", "dictation": {"source": "local", "engine": "whisper"}})
            ),
            None
        );
        assert_eq!(
            line(json!({"class": "idle",
                        "dictation": {"source": "local", "engine": "whisper", "live": false}})),
            None
        );
        assert_eq!(line(json!({"class": "idle"})), None);
        assert_eq!(
            line(json!({"class": "idle", "dictation": {"source": "local", "engine": ""}})),
            None
        );
    }

    #[test]
    fn progress_lines_parse() {
        assert_eq!(
            parse_progress(
                r#"{"event":"progress","model":"m","file":"a.onnx","bytes":1,"total":4,"pct":25.0}"#
            ),
            Some(Progress::Bytes {
                file: "a.onnx".into(),
                pct: Some(25.0)
            })
        );
        assert_eq!(
            parse_progress(r#"{"event":"done","model":"m"}"#),
            Some(Progress::Done)
        );
        assert_eq!(
            parse_progress(r#"{"event":"error","model":"m","message":"disk full"}"#),
            Some(Progress::Error("disk full".into()))
        );
        assert_eq!(parse_progress("Downloading..."), None);
    }

    #[test]
    fn hosted_cloud_gated_and_excluded_from_own_account() {
        let s_without = schema_with(vec![], json!({"cli_features": ["keys-set"]}));
        assert!(!has_hosted_cloud(&s_without));

        let s_with = schema_with(
            vec![
                json!({"key": "dictation.source", "type": "enum", "section": "Engine",
                       "choices": ["local", "cloud"], "value": "cloud", "file_value": "cloud"}),
                json!({"key": "dictation.local_engine", "type": "dynamic_enum", "section": "Engine",
                       "choices": ["parakeet"], "value": "parakeet", "file_value": "parakeet"}),
                json!({"key": "dictation.cloud_engine", "type": "dynamic_enum", "section": "Engine",
                       "choices": ["voxtype-cloud", "soniox", "remote"], "value": "voxtype-cloud",
                       "file_value": "voxtype-cloud"}),
            ],
            json!({"cli_features": ["cloud-trial"]}),
        );
        assert!(has_hosted_cloud(&s_with));

        let engines = parse_engines(&json!([
            {"name": "voxtype-cloud", "location": "cloud", "compiled": true},
            {"name": "soniox", "location": "cloud", "compiled": true}
        ]));
        let providers = cloud_providers(&s_with, &engines);
        assert!(
            providers.iter().all(|p| p.engine != HOSTED_ENGINE),
            "voxtype-cloud must not appear in Your own account providers"
        );
        assert!(providers.iter().any(|p| p.engine == "soniox"));

        // Fallback branch (no `location` in info engines) also excludes voxtype-cloud.
        let fallback_providers = cloud_providers(&s_with, &[]);
        assert!(fallback_providers.iter().all(|p| p.engine != HOSTED_ENGINE));

        let d = Dictation::from_schema(&s_with);
        let (local, cloud) = switch_labels(&d, &providers);
        assert_eq!(local, "Local · Parakeet");
        assert_eq!(cloud, "Cloud · Voxtype Cloud");
    }

    #[test]
    fn hosted_cloud_status_and_consent_parse() {
        let not_started = HostedCloudStatus::parse(&json!({
            "license_key_source": null,
            "token_valid": false,
            "device_error": null
        }))
        .unwrap();
        assert!(!not_started.started());
        assert_eq!(not_started.device_error, None);

        let offline = HostedCloudStatus::parse(&json!({
            "license_key_source": "key_file",
            "token_valid": false
        }))
        .unwrap();
        assert!(offline.started());
        assert_eq!(offline.usage_line(), "Free tier: started on this computer");

        let online = HostedCloudStatus::parse(&json!({
            "license_key_source": "key_file",
            "token_valid": true,
            "usage": {
                "month": "2026-11",
                "audio_seconds_used": 600,
                "monthly_audio_seconds": 9600,
                "remaining_audio_seconds": 9000,
                "resets_at": "2026-12-01T00:00:00Z"
            }
        }))
        .unwrap();
        assert_eq!(
            online.usage_line(),
            "Free tier: 150 of 160 minutes left this month (resets 2026-12-01)"
        );

        let dev = HostedDeviceInfo::parse(&json!({
            "device_id": "abcdef0123456789",
            "short": "abcdef01",
            "disclosure": "Your device ID is sent to start the free tier."
        }))
        .unwrap();
        assert_eq!(
            dev.consent_body(),
            "Your device ID is sent to start the free tier.\n\nThis computer's device ID begins abcdef01."
        );

        let err = HostedTrialResult::parse(&json!({
            "ok": false,
            "error": "Free tier already used on this computer."
        }))
        .unwrap();
        assert!(!err.ok);
        assert_eq!(
            err.error.as_deref(),
            Some("Free tier already used on this computer.")
        );
    }

    #[test]
    fn string_list_and_cohere_transcript_mode_round_trip() {
        let s = Schema::parse(&json!({
            "keys": [
                {"key": "output.driver_order", "type": "string_list", "section": "Output",
                 "value": ["kwin-type", "dotool"], "file_value": ["kwin-type", "dotool"]},
                {"key": "vocabulary.terms", "type": "string_list", "section": "Text cleanup",
                 "value": ["Voxtype", "PipeWire"], "file_value": ["Voxtype", "PipeWire"]},
                {"key": "cohere.transcript_mode", "type": "enum", "section": "Local",
                 "engine": "cohere", "choices": ["verbatim", "clean"],
                 "value": "verbatim", "file_value": null},
            ]
        }))
        .unwrap();
        assert_eq!(s.value_text("output.driver_order"), "kwin-type, dotool");
        assert_eq!(s.value_text("vocabulary.terms"), "Voxtype, PipeWire");
        assert_eq!(
            control_for(s.key("output.driver_order").unwrap()),
            Control::Text { secret: false }
        );
        assert_eq!(
            write_for(
                &control_for(s.key("output.driver_order").unwrap()),
                "kwin-type, wtype"
            ),
            Ok(Write::Set("kwin-type, wtype".into()))
        );
        assert_eq!(
            write_for(&control_for(s.key("output.driver_order").unwrap()), " "),
            Ok(Write::Unset)
        );
        let cohere = control_for(s.key("cohere.transcript_mode").unwrap());
        assert_eq!(
            cohere,
            Control::Choice {
                choices: vec!["verbatim".into(), "clean".into()],
                open: false,
            }
        );
        assert_eq!(write_for(&cohere, "clean"), Ok(Write::Set("clean".into())));
        assert!(write_for(&cohere, "invalid").is_err());
    }

    #[test]
    fn health_view_and_recommend_info_parse() {
        let report_json = json!({
            "schema": 1,
            "healthy": false,
            "config_path": "/home/u/.config/voxtype/config.toml",
            "effective_settings": [],
            "configured": {
                "engine": "whisper",
                "model": "base.en",
                "language": "en",
                "output_mode": "type",
                "driver_order": null,
                "gpu_isolation": false,
                "on_demand_loading": false,
                "gguf_backend": null,
                "inference_device": null,
                "gpu_release": null,
                "is_cloud": false
            },
            "detected": {
                "display_server": "wayland",
                "desktop": "KDE",
                "cpu_avx2": true,
                "cpu_avx512": false,
                "gpu_nvidia": false,
                "gpu_amd": true,
                "gpu_intel": false,
                "vulkan_runtime_available": true,
                "vulkan_blocker": null,
                "intel_npu_detected": false,
                "hexagon_npu_detected": false,
                "hexagon_npu_issue": null,
                "total_memory_mb": 16384,
                "available_memory_mb": 8192,
                "available_drivers": ["kwin-type"],
                "installed_drivers": ["kwin-type"],
                "probe_failures": []
            },
            "verified_acceleration": {
                "state": "gpu",
                "backend": "vulkan",
                "device": "AMD Radeon",
                "explanation": "Running on Vulkan",
                "evidence": []
            },
            "benchmark": null,
            "suggestions": [],
            "dismissed_count": 0,
            "undo_available": null
        });
        let hv = HealthView::parse(&report_json).unwrap();
        assert!(!hv.report.healthy);
        assert_eq!(
            HealthView::cleanup_binaries_args(),
            [
                "setup",
                "migrate",
                "--cleanup-binaries",
                "--yes",
                "--elevate",
                "--json"
            ]
        );
        assert_eq!(
            HealthView::apply_args("output.kde-wayland-driver"),
            [
                "advise",
                "apply",
                "output.kde-wayland-driver",
                "--yes",
                "--json"
            ]
        );

        let rec = RecommendInfo::parse(&json!({
            "recommendation": {
                "requested_language": "fr",
                "device_tier": "discrete_gpu",
                "primary": {
                    "engine": "parakeet",
                    "model": "parakeet-ultra-Q8_0.gguf",
                    "display_name": "Parakeet Ultra",
                    "backend": "voxasr-vulkan",
                    "device": "vulkan:0",
                    "download_bytes": 740363168u64,
                    "reason": "~3.1% WER for French"
                },
                "fallback": {
                    "engine": "whisper",
                    "model": "small",
                    "display_name": "Whisper small"
                },
                "explanation": "Recommended Parakeet Ultra"
            },
            "languages": [
                {"code": "auto", "name": "Automatic", "native_name": "Auto"},
                {"code": "fr", "name": "French", "native_name": "Français"}
            ]
        }))
        .unwrap();
        assert_eq!(rec.requested_language, "fr");
        assert_eq!(rec.primary_model, "parakeet-ultra-Q8_0.gguf");
        assert_eq!(rec.languages.len(), 2);
        assert_eq!(rec.languages[1].display_label(), "French — Français (fr)");

        assert_eq!(
            driver_order_presets(Desktop::Kde)[0].0,
            "kwin-type, dotool, ydotool, clipboard"
        );
    }

    #[test]
    fn local_model_catalog_flattens_filters_and_routes_use() {
        let doc = json!({
            "local_backend": {
                "id": "voxasr",
                "label": "VoxASR",
                "description": "Native GGUF speech runtime"
            },
            "families": [
                {"id": "whisper", "label": "Whisper"},
                {"id": "parakeet", "label": "Parakeet"},
                {"id": "moonshine", "label": "Moonshine"},
                {"id": "paraformer", "label": "Paraformer"}
            ],
            "engines": {
                "whisper": {
                    "models": [
                        {"name": "small.en", "engine": "whisper", "family": "whisper", "family_label": "Whisper", "installed": true}
                    ]
                },
                "parakeet": {
                    "models": [
                        {"name": "parakeet-tdt-0.6b-v3", "engine": "parakeet", "family": "parakeet", "family_label": "Parakeet", "installed": true, "legacy": true},
                        {"name": "parakeet-ultra-Q8_0.gguf", "engine": "parakeet", "family": "parakeet", "family_label": "Parakeet", "installed": true}
                    ]
                },
                "gguf": {
                    "models": [
                        {"name": "moonshine-tiny-en.gguf", "engine": "gguf", "family": "moonshine", "family_label": "Moonshine", "installed": true, "languages": ["en"]},
                        {"name": "paraformer-zh.gguf", "engine": "gguf", "family": "paraformer", "family_label": "Paraformer", "installed": false, "download_arg": "paraformer-zh.gguf", "languages": ["zh"]}
                    ]
                }
            }
        });
        let catalog = LocalModelCatalog::parse(&doc);
        assert_eq!(
            catalog.backend.display_line(),
            "VoxASR (Native GGUF speech runtime)"
        );
        let filter_ids: Vec<String> = catalog
            .family_filter_options()
            .into_iter()
            .map(|f| f.id)
            .collect();
        assert_eq!(
            filter_ids,
            ["all", "whisper", "parakeet", "moonshine", "paraformer"]
        );

        // Default family follows active configured model, or "all" for retired 1.x engines.
        assert_eq!(
            catalog.default_family("gguf", "moonshine-tiny-en.gguf", &[]),
            "moonshine"
        );
        assert_eq!(
            catalog.default_family("parakeet", "parakeet-ultra-Q8_0.gguf", &[]),
            "parakeet"
        );
        assert_eq!(catalog.default_family("moonshine", "tiny", &[]), "all");

        // Legacy ONNX entry is hidden unless currently configured.
        let all_names: Vec<&str> = catalog
            .filtered_models("all", "parakeet", "parakeet-ultra-Q8_0.gguf")
            .iter()
            .map(|m| m.name.as_str())
            .collect();
        assert_eq!(
            all_names,
            [
                "small.en",
                "parakeet-ultra-Q8_0.gguf",
                "moonshine-tiny-en.gguf",
                "paraformer-zh.gguf"
            ]
        );
        let moonshine_names: Vec<&str> = catalog
            .filtered_models("moonshine", "parakeet", "parakeet-ultra-Q8_0.gguf")
            .iter()
            .map(|m| m.name.as_str())
            .collect();
        assert_eq!(moonshine_names, ["moonshine-tiny-en.gguf"]);

        // One-click Use routes to the right underlying engine transparently.
        let moonshine = catalog
            .models
            .iter()
            .find(|m| m.name == "moonshine-tiny-en.gguf")
            .unwrap();
        assert_eq!(
            LocalModelCatalog::select_model_args(
                moonshine,
                "parakeet",
                Some("parakeet.model"),
                true,
                true,
                "",
            ),
            [
                "config",
                "select-model",
                "gguf",
                "moonshine-tiny-en.gguf",
                "--language",
                "en",
                "--keep-source"
            ]
        );
        let whisper = catalog
            .models
            .iter()
            .find(|m| m.name == "small.en")
            .unwrap();
        assert_eq!(
            LocalModelCatalog::select_model_args(
                whisper,
                "parakeet",
                Some("parakeet.model"),
                true,
                true,
                "",
            ),
            [
                "config",
                "select-model",
                "whisper",
                "small.en",
                "--keep-source"
            ]
        );
        let ultra = catalog
            .models
            .iter()
            .find(|m| m.name == "parakeet-ultra-Q8_0.gguf")
            .unwrap();
        assert_eq!(
            LocalModelCatalog::select_model_args(
                ultra,
                "parakeet",
                Some("parakeet.model"),
                true,
                true,
                "",
            ),
            [
                "config",
                "set",
                "parakeet.model",
                "parakeet-ultra-Q8_0.gguf"
            ]
        );
    }

    #[test]
    fn local_model_catalog_falls_back_when_families_absent() {
        let legacy_doc = json!({
            "engines": {
                "whisper": {"models": [{"name": "base.en", "installed": true}]},
                "gguf": {"models": [{"name": "moonshine-base-en.gguf", "installed": false}]}
            }
        });
        let catalog = LocalModelCatalog::parse(&legacy_doc);
        assert_eq!(catalog.backend.label, "VoxASR");
        let filter_ids: Vec<String> = catalog
            .family_filter_options()
            .into_iter()
            .map(|f| f.id)
            .collect();
        assert_eq!(filter_ids, ["all", "whisper", "moonshine"]);
    }

    #[test]
    fn local_model_catalog_surfaces_consistent_gguf_streaming_capabilities() {
        let doc = json!({
            "engines": {
                "gguf": {
                    "models": [
                        {
                            "name": "moonshine-streaming-small-Q8_0.gguf",
                            "engine": "gguf",
                            "family": "moonshine",
                            "family_label": "Moonshine",
                            "installed": true,
                            "license": "MIT",
                            "supports_streaming": true,
                            "streaming_capability": "streaming + offline"
                        },
                        {
                            "name": "moonshine-base-Q8_0.gguf",
                            "engine": "gguf",
                            "family": "moonshine",
                            "family_label": "Moonshine",
                            "installed": false,
                            "license": "MIT",
                            "supports_streaming": false,
                            "streaming_capability": "offline only"
                        }
                    ]
                }
            }
        });
        let catalog = LocalModelCatalog::parse(&doc);
        let streaming = catalog
            .models
            .iter()
            .find(|m| m.name == "moonshine-streaming-small-Q8_0.gguf")
            .unwrap();
        assert!(streaming.supports_streaming);
        assert_eq!(
            streaming.streaming_capability.as_deref(),
            Some("streaming + offline")
        );
        assert_eq!(
            streaming.meta_line(),
            "installed  \u{b7}  streaming + offline  \u{b7}  License: MIT"
        );

        let offline = catalog
            .models
            .iter()
            .find(|m| m.name == "moonshine-base-Q8_0.gguf")
            .unwrap();
        assert!(!offline.supports_streaming);
        assert_eq!(
            offline.streaming_capability.as_deref(),
            Some("offline only")
        );
        assert_eq!(
            offline.meta_line(),
            "not downloaded  \u{b7}  offline only  \u{b7}  License: MIT"
        );
    }
}
