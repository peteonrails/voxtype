//! Linux StatusNotifierItem and dbusmenu integration, adapted from PR #438.
//! The daemon owns one state channel. ksni owns registration and watcher recovery.
//! Nothing here opens an audio device or installs files at daemon startup.

use ksni::{menu::*, Status, ToolTip, Tray, TrayMethods};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::Duration,
};
use tokio::{
    process::Command,
    sync::{mpsc, watch},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayState {
    Idle,
    Recording,
    Transcribing,
    Error,
    Stopped,
}

impl TrayState {
    pub fn from_state_name(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "idle" => Self::Idle,
            "recording" | "streaming" => Self::Recording,
            "transcribing" | "outputting" | "loading" => Self::Transcribing,
            "error" => Self::Error,
            "stopped" => Self::Stopped,
            other => {
                tracing::debug!(state = other, "Unknown tray state; showing ready");
                Self::Idle
            }
        }
    }
    fn sni_status(self) -> Status {
        match self {
            Self::Recording | Self::Error => Status::NeedsAttention,
            Self::Stopped => Status::Passive,
            _ => Status::Active,
        }
    }
    fn tooltip_body(self) -> &'static str {
        match self {
            Self::Idle => "Ready",
            Self::Recording => "Recording...",
            Self::Transcribing => "Transcribing...",
            Self::Error => "Dictation failed. Check the Voxtype logs; you can try recording again.",
            Self::Stopped => "Daemon not running",
        }
    }
}

/// The tray's name for a cloud source, "Soniox Cloud": the same label
/// Waybar shows. See [`crate::status_json::DictationStatus::cloud_label`].
pub fn cloud_source_label(
    status: &crate::status_json::DictationStatus,
    remote_preset: Option<&str>,
) -> Option<String> {
    status.cloud_label(remote_preset)
}

/// Where a meeting is, as the daemon's `meeting_state` reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MeetingTrayState {
    #[default]
    Idle,
    /// Start Meeting was clicked and the daemon has not reported recording
    /// yet. Tray-local: the daemon never writes it.
    Starting,
    Recording,
    Paused,
    /// Stopped and writing out the last chunks; nothing can be done until
    /// it is idle again.
    Finalizing,
}

impl MeetingTrayState {
    pub fn from_state_name(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "recording" => Self::Recording,
            "paused" => Self::Paused,
            "finalizing" => Self::Finalizing,
            _ => Self::Idle,
        }
    }
}

/// How long the tray shows "Starting meeting..." before it gives up waiting
/// for the daemon to report the meeting, so a start that failed in the
/// daemon cannot leave the entry stuck.
const MEETING_START_TIMEOUT: Duration = Duration::from_secs(30);

/// Raised when `voxtype meeting start` from the tray exits with an error,
/// so the tray drops "Starting meeting..." at once instead of waiting out
/// the timeout.
static MEETING_START_FAILED: tokio::sync::Notify = tokio::sync::Notify::const_new();

/// What the meeting entries need: whether meeting mode is on at all, and
/// where the current meeting is, as the daemon reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MeetingMenu {
    pub enabled: bool,
    pub state: MeetingTrayState,
    /// Meeting mode is off and the user may be offered to turn it on.
    pub offer: bool,
    /// Meeting mode was turned on but the daemon has to restart first.
    pub restart_pending: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct HistoryMenu {
    enabled: bool,
    paused: bool,
}

impl From<&crate::config::HistoryConfig> for HistoryMenu {
    fn from(config: &crate::config::HistoryConfig) -> Self {
        Self {
            enabled: config.enabled,
            paused: config.paused,
        }
    }
}

/// Closed set of actions. No user-controlled command strings or shell evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    OpenSettings,
    /// Open Settings on the Health / Configuration Advisor section
    /// (Omarchy panel `Health` section, GTK4 settings window on `Health`, or
    /// `voxtype advise` in a terminal).
    OpenHealth,
    /// Launch Guided Voice Calibration (`voxtype setup calibrate` in a
    /// terminal, or Settings → Audio fallback).
    OpenCalibration,
    /// Explicitly dismiss the currently shown tray guidance item in
    /// `advisor.json`.
    DismissGuidance,
    /// Explicitly dismiss the post-migration "Remove old model files" prompt
    /// in `advisor.json`.
    DismissCleanup,
    OpenHistory,
    EnableHistory,
    CopyLastTranscript,
    PauseHistory,
    ResumeHistory,
    /// The meeting view: the Omarchy panel's `meetings` verb when it
    /// answers, otherwise `voxtype meeting view` (the standalone shell).
    OpenMeetings,
    SelectLanguage(&'static str),
    ToggleRecording,
    Cancel,
    /// Open the model upgrade offers: Omarchy Settings on its Engine section
    /// when that plugin answers, otherwise `voxtype setup migrate` in a terminal.
    OpenModelUpgrade,
    /// `voxtype setup migrate --cleanup`: delete the files of the model an
    /// accepted upgrade replaced.
    CleanupOldModels,
    /// `voxtype meeting start`, with the daemon's default title.
    StartMeeting,
    /// `voxtype meeting stop`.
    StopMeeting,
    /// `voxtype meeting pause`.
    PauseMeeting,
    /// `voxtype meeting resume`.
    ResumeMeeting,
    /// Switch plain dictation between `"local"` and `"cloud"` (`voxtype config set dictation.source ...`).
    SelectDictationSource(&'static str),
    /// Turn meeting mode on: `voxtype config set meeting.enabled true`,
    /// then restart the daemon.
    EnableMeetings,
    /// Stop the voxtype daemon cleanly (#1209).
    Quit,
}

impl TrayAction {
    /// The `voxtype` arguments an action runs, for the actions that are
    /// plain CLI commands.
    pub fn cli_args(self) -> Option<&'static [&'static str]> {
        Some(match self {
            Self::ToggleRecording => &["record", "toggle"],
            Self::Cancel => &["record", "cancel"],
            Self::StartMeeting => &["meeting", "start"],
            Self::StopMeeting => &["meeting", "stop"],
            Self::PauseMeeting => &["meeting", "pause"],
            Self::ResumeMeeting => &["meeting", "resume"],
            Self::OpenMeetings => &["meeting", "view"],
            Self::OpenHistory => &["history", "view"],
            Self::EnableHistory => &["history", "enable", "--json"],
            Self::CopyLastTranscript => &["history", "copy", "--json"],
            Self::PauseHistory => &["history", "pause", "--json"],
            Self::ResumeHistory => &["history", "resume", "--json"],
            Self::SelectDictationSource("local") => &["config", "set", "dictation.source", "local"],
            Self::SelectDictationSource("cloud") => &["config", "set", "dictation.source", "cloud"],
            _ => return None,
        })
    }
}

/// The tray's reading of the model upgrade status object, the one
/// `voxtype setup migrate --json` prints and `voxtype status --format json
/// --extended` carries as `model_upgrade`. The tray only shows what that
/// object says; it never decides which model is better.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UpgradeMenu {
    /// Open (non-declined) offer titles, recommended first. Declined offers
    /// are excluded from the tray prompt/badge/tooltip (users can still switch
    /// models manually in Settings anytime).
    pub offers: Vec<String>,
    /// Old model files are waiting to be removed.
    pub cleanup: bool,
}

impl UpgradeMenu {
    /// Reads the contract object. Anything unexpected, including `null`,
    /// reads as "nothing to offer" rather than an error.
    ///
    /// Declined offers (`declined == true`) are filtered out so declining an
    /// offer clears the tray prompt, tooltip suffix, and corner badge dot.
    pub fn from_status_value(value: &serde_json::Value) -> Self {
        let mut recommended = Vec::new();
        let mut rest = Vec::new();
        let top_offers = value
            .get("offers")
            .and_then(|o| o.as_array())
            .into_iter()
            .flatten();
        let profile_offers = value
            .get("profile_offers")
            .and_then(|p| p.as_array())
            .into_iter()
            .flatten()
            .filter_map(|p| p.get("offers").and_then(|o| o.as_array()))
            .flatten();

        for offer in top_offers.chain(profile_offers) {
            if offer.get("declined").and_then(|v| v.as_bool()) == Some(true) {
                continue;
            }
            let Some(id) = offer.get("id").and_then(|v| v.as_str()) else {
                continue;
            };
            let title = ["title", "model"]
                .iter()
                .find_map(|k| offer.get(*k).and_then(|v| v.as_str()))
                .unwrap_or(id)
                .to_string();
            if offer.get("recommended").and_then(|v| v.as_bool()) == Some(true) {
                recommended.push(title);
            } else {
                rest.push(title);
            }
        }
        recommended.extend(rest);
        Self {
            offers: recommended,
            cleanup: value.get("cleanup").is_some_and(|c| c.is_object()),
        }
    }

    pub fn has_offers(&self) -> bool {
        !self.offers.is_empty()
    }

    /// Build a standalone [`crate::advisor::TrayGuidance`] from open offers in
    /// this [`UpgradeMenu`], when no full Advisor report is available.
    pub fn to_guidance(&self) -> Option<crate::advisor::TrayGuidance> {
        if self.offers.is_empty() {
            return None;
        }
        let fingerprint = self.offers.join("|");
        Some(crate::advisor::TrayGuidance {
            label: "Model update available...".to_string(),
            tooltip_summary: "model update available".to_string(),
            badge: true,
            target: crate::advisor::TrayGuidanceTarget::ModelUpgrade,
            fingerprint,
            nudge_id: crate::advisor::TRAY_NUDGE_MODEL_UPDATE.to_string(),
            urgent: false,
            details: self.offers.clone(),
        })
    }
}

type Actions = Arc<dyn Fn(TrayAction) + Send + Sync>;
struct VoxtypeTray {
    state: TrayState,
    actions: Actions,
    language: Option<Arc<Mutex<crate::language_selection::LanguageMenu>>>,
    upgrade: UpgradeMenu,
    /// Consolidated, low-nag tray guidance (at most one active item).
    guidance: Option<crate::advisor::TrayGuidance>,
    meeting: MeetingMenu,
    history: HistoryMenu,
    /// When Start Meeting was clicked, while waiting for the daemon.
    starting: Option<std::time::Instant>,
    /// Tells the tray task to arm the start timeout.
    start_clicked: Option<mpsc::UnboundedSender<()>>,
    /// The idle line when it says more than "Ready": "Ready (Soniox
    /// Cloud)", or "Not ready (Soniox Cloud: no API key)". See
    /// [`crate::status_json::IdleNote`].
    source: Option<crate::status_json::IdleNote>,
    /// Full dictation status for the Option B "Dictate with" radio group.
    dictation: Option<crate::status_json::DictationStatus>,
}

impl VoxtypeTray {
    /// The meeting state the tray shows: the daemon's, or Starting while a
    /// click from this menu is still on its way.
    fn meeting_state(&self) -> MeetingTrayState {
        match (self.meeting.state, self.starting) {
            (MeetingTrayState::Idle, Some(_)) => MeetingTrayState::Starting,
            (state, _) => state,
        }
    }

    /// The status line, tooltip title and tooltip body. Dictation wins while
    /// it is doing something; only its idle "Ready" gives way to a meeting.
    /// Idle names a cloud source, "Ready (Soniox Cloud)", so audio going to
    /// a provider is never a surprise; the local setup stays plain "Ready".
    fn status_text(&self) -> String {
        // A setup that cannot run (a cloud engine with no key) also leaves
        // the error state behind; its reason says more than "Dictation
        // failed".
        if let (TrayState::Error, Some(note @ crate::status_json::IdleNote::NotReady { .. })) =
            (self.state, &self.source)
        {
            return note.tray_text();
        }
        if self.state != TrayState::Idle {
            return self.state.tooltip_body().to_string();
        }
        match self.meeting_state() {
            MeetingTrayState::Idle => self
                .source
                .as_ref()
                .map(|note| note.tray_text())
                .unwrap_or_else(|| self.state.tooltip_body().to_string()),
            MeetingTrayState::Starting => "Starting meeting...".to_string(),
            MeetingTrayState::Recording => "Meeting in progress".to_string(),
            MeetingTrayState::Paused => "Meeting paused".to_string(),
            MeetingTrayState::Finalizing => "Finishing meeting...".to_string(),
        }
    }

    /// Take the daemon's meeting state. Anything but idle settles a start.
    fn set_meeting(&mut self, meeting: MeetingMenu) {
        if meeting.state != MeetingTrayState::Idle {
            self.starting = None;
        }
        self.meeting = meeting;
    }

    /// Drop a start the daemon never confirmed.
    fn expire_start(&mut self) {
        if self
            .starting
            .is_some_and(|t| t.elapsed() >= MEETING_START_TIMEOUT)
        {
            self.starting = None;
        }
    }

    /// Dictation holds the mic or the daemon is gone: a meeting can't start.
    fn dictation_busy(&self) -> bool {
        matches!(
            self.state,
            TrayState::Recording | TrayState::Transcribing | TrayState::Stopped
        )
    }

    /// The history entry: a single compact submenu when enabled so history
    /// controls do not expand the top-level menu past compact tray heights.
    fn history_item(&self) -> ksni::MenuItem<Self> {
        if !self.history.enabled {
            return StandardItem {
                label: "Enable History".into(),
                activate: Box::new(|this: &mut Self| (this.actions)(TrayAction::EnableHistory)),
                ..Default::default()
            }
            .into();
        }
        SubMenu {
            label: if self.history.paused {
                "History (paused)"
            } else {
                "History"
            }
            .into(),
            submenu: vec![
                StandardItem {
                    label: "Open History...".into(),
                    activate: Box::new(|this: &mut Self| (this.actions)(TrayAction::OpenHistory)),
                    ..Default::default()
                }
                .into(),
                StandardItem {
                    label: "Copy last transcript".into(),
                    activate: Box::new(|this: &mut Self| {
                        (this.actions)(TrayAction::CopyLastTranscript)
                    }),
                    ..Default::default()
                }
                .into(),
                StandardItem {
                    label: if self.history.paused {
                        "Resume History (paused)"
                    } else {
                        "Pause History"
                    }
                    .into(),
                    activate: Box::new(|this: &mut Self| {
                        (this.actions)(if this.history.paused {
                            TrayAction::ResumeHistory
                        } else {
                            TrayAction::PauseHistory
                        })
                    }),
                    ..Default::default()
                }
                .into(),
            ],
            ..Default::default()
        }
        .into()
    }

    /// The meeting entries: one compact `Meetings` submenu while idle so the
    /// tray menu fits comfortably inside 420px popups, expanding to direct
    /// top-level `Stop`/`Pause`/`Resume` controls only while a meeting is active.
    fn meeting_items(&self) -> Vec<ksni::MenuItem<Self>> {
        fn entry(
            label: &str,
            enabled: bool,
            action: TrayAction,
            when: fn(&VoxtypeTray) -> bool,
        ) -> ksni::MenuItem<VoxtypeTray> {
            StandardItem {
                label: label.into(),
                enabled,
                activate: Box::new(move |this: &mut VoxtypeTray| {
                    // Re-check: the menu may be stale by the time it is clicked.
                    if when(this) {
                        (this.actions)(action);
                    }
                }),
                ..Default::default()
            }
            .into()
        }
        fn can_start(t: &VoxtypeTray) -> bool {
            t.meeting.enabled && t.meeting_state() == MeetingTrayState::Idle && !t.dictation_busy()
        }
        fn active(t: &VoxtypeTray) -> bool {
            matches!(
                t.meeting_state(),
                MeetingTrayState::Recording | MeetingTrayState::Paused
            )
        }
        fn recording(t: &VoxtypeTray) -> bool {
            t.meeting_state() == MeetingTrayState::Recording
        }
        fn paused(t: &VoxtypeTray) -> bool {
            t.meeting_state() == MeetingTrayState::Paused
        }

        if !self.meeting.enabled {
            if self.meeting.restart_pending {
                return vec![entry(
                    "Start Meeting (restart Voxtype first)",
                    false,
                    TrayAction::StartMeeting,
                    |_| false,
                )];
            }
            if self.meeting.offer {
                return vec![entry(
                    "Turn on meetings...",
                    true,
                    TrayAction::EnableMeetings,
                    |t| !t.meeting.enabled && t.meeting.offer,
                )];
            }
            return vec![entry(
                "Start Meeting (meeting mode is off)",
                false,
                TrayAction::StartMeeting,
                can_start,
            )];
        }
        let open_meetings = StandardItem {
            label: "Meetings...".into(),
            activate: Box::new(|this: &mut Self| (this.actions)(TrayAction::OpenMeetings)),
            ..Default::default()
        }
        .into();
        match self.meeting_state() {
            MeetingTrayState::Idle => vec![SubMenu {
                label: "Meetings".into(),
                submenu: vec![
                    StandardItem {
                        label: "Start Meeting".into(),
                        enabled: can_start(self),
                        activate: Box::new(|this: &mut VoxtypeTray| {
                            if can_start(this) {
                                this.starting = Some(std::time::Instant::now());
                                if let Some(tx) = &this.start_clicked {
                                    let _ = tx.send(());
                                }
                                (this.actions)(TrayAction::StartMeeting);
                            }
                        }),
                        ..Default::default()
                    }
                    .into(),
                    open_meetings,
                ],
                ..Default::default()
            }
            .into()],
            MeetingTrayState::Starting => vec![SubMenu {
                label: "Meetings".into(),
                submenu: vec![
                    entry(
                        "Starting Meeting...",
                        false,
                        TrayAction::StartMeeting,
                        |_| false,
                    ),
                    open_meetings,
                ],
                ..Default::default()
            }
            .into()],
            MeetingTrayState::Finalizing => vec![SubMenu {
                label: "Meetings".into(),
                submenu: vec![
                    entry(
                        "Finishing Meeting...",
                        false,
                        TrayAction::StopMeeting,
                        |_| false,
                    ),
                    open_meetings,
                ],
                ..Default::default()
            }
            .into()],
            MeetingTrayState::Recording => vec![
                entry("Stop Meeting", true, TrayAction::StopMeeting, active),
                entry("Pause Meeting", true, TrayAction::PauseMeeting, recording),
                open_meetings,
            ],
            MeetingTrayState::Paused => vec![
                entry("Stop Meeting", true, TrayAction::StopMeeting, active),
                entry("Resume Meeting", true, TrayAction::ResumeMeeting, paused),
                open_meetings,
            ],
        }
    }

    /// Option B "Dictate with" radio group: `Local (<name>)` / `Cloud (<name>)`.
    /// Clicking an unready side opens Settings instead of switching to it.
    fn dictate_with_menu(&self) -> Option<ksni::MenuItem<Self>> {
        let d = self.dictation.as_ref()?;
        let format_side = |prefix: &str,
                           side: Option<&crate::status_json::SideStatus>,
                           fallback_engine: Option<&str>|
         -> (String, bool) {
            if let Some(s) = side {
                let name = if s.label.is_empty() {
                    String::new()
                } else {
                    s.label.clone()
                };
                if s.ready {
                    let lbl = if name.is_empty() {
                        prefix.to_string()
                    } else {
                        format!("{prefix} ({name})")
                    };
                    (lbl, true)
                } else {
                    let prob = s.problem.as_deref().unwrap_or("Not ready");
                    let lbl = if name.is_empty() {
                        format!("{prefix} ({prob})")
                    } else {
                        format!("{prefix} ({name}: {prob})")
                    };
                    (lbl, false)
                }
            } else {
                let name = fallback_engine
                    .and_then(|e| e.parse::<crate::config::TranscriptionEngine>().ok())
                    .map(|e| e.info().display_name.to_string())
                    .or_else(|| fallback_engine.map(str::to_string))
                    .unwrap_or_default();
                let lbl = if name.is_empty() {
                    format!("{prefix} (Not set up)")
                } else {
                    format!("{prefix} ({name})")
                };
                (lbl, !name.is_empty())
            }
        };

        let (local_label, local_ready) =
            format_side("Local", d.local.as_ref(), d.local_engine.as_deref());
        let (cloud_label, cloud_ready) =
            format_side("Cloud", d.cloud.as_ref(), d.cloud_engine.as_deref());
        let selected = if d.source == "cloud" && !d.fell_back {
            1
        } else {
            0
        };
        Some(
            SubMenu {
                label: "Dictate with".into(),
                submenu: vec![RadioGroup {
                    selected,
                    select: Box::new(move |this: &mut Self, idx| {
                        let (side, ready) = if idx == 1 {
                            ("cloud", cloud_ready)
                        } else {
                            ("local", local_ready)
                        };
                        if ready {
                            (this.actions)(TrayAction::SelectDictationSource(side));
                        } else {
                            (this.actions)(TrayAction::OpenSettings);
                        }
                    }),
                    options: vec![
                        RadioItem {
                            label: local_label,
                            ..Default::default()
                        },
                        RadioItem {
                            label: cloud_label,
                            ..Default::default()
                        },
                    ],
                }
                .into()],
                ..Default::default()
            }
            .into(),
        )
    }

    fn language_menu(&self) -> ksni::MenuItem<Self> {
        let menu = self
            .language
            .as_ref()
            .map(|m| m.lock().unwrap().clone())
            .unwrap_or_default();
        let choices = menu.choices.clone();
        let mut children: Vec<ksni::MenuItem<Self>> = vec![
            StandardItem {
                label: menu.context.replace('_', "__"),
                enabled: false,
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: menu.explanation.replace('_', "__"),
                enabled: false,
                ..Default::default()
            }
            .into(),
        ];
        if !choices.is_empty() {
            children.push(
                RadioGroup {
                    selected: choices
                        .iter()
                        .position(|c| c.0 == menu.current)
                        .unwrap_or(usize::MAX),
                    options: choices
                        .iter()
                        .map(|(code, label)| RadioItem {
                            label: format!("{label} ({code})"),
                            ..Default::default()
                        })
                        .collect(),
                    select: Box::new(move |this: &mut Self, index| {
                        if let Some((code, _)) = choices.get(index) {
                            // No optimistic checkmark: daemon persists/readbacks before publishing.
                            (this.actions)(TrayAction::SelectLanguage(code));
                        }
                    }),
                }
                .into(),
            );
        }
        SubMenu {
            label: format!(
                "Language: {}",
                if menu.current.is_empty() {
                    "unavailable"
                } else {
                    &menu.current
                }
            ),
            enabled: !children.is_empty(),
            submenu: children,
            ..Default::default()
        }
        .into()
    }

    /// Consolidated low-nag guidance entry (at most ONE row under `Settings...`)
    /// plus optional post-migration old-model cleanup when pending and not
    /// dismissed.
    fn guidance_items(&self) -> Vec<ksni::MenuItem<Self>> {
        use crate::advisor::TrayGuidanceTarget;

        let mut items: Vec<ksni::MenuItem<Self>> = Vec::new();
        if let Some(g) = &self.guidance {
            let (primary_label, primary_action) = match g.target {
                TrayGuidanceTarget::Health if g.urgent => {
                    ("Open 2.0 upgrade & Health...", TrayAction::OpenHealth)
                }
                TrayGuidanceTarget::Health => {
                    ("Open Health & recommendations...", TrayAction::OpenHealth)
                }
                TrayGuidanceTarget::ModelUpgrade => {
                    ("Review model update...", TrayAction::OpenModelUpgrade)
                }
                TrayGuidanceTarget::Calibrate => (
                    "Run Guided Voice Calibration...",
                    TrayAction::OpenCalibration,
                ),
            };
            let mut submenu: Vec<ksni::MenuItem<Self>> = vec![
                StandardItem {
                    label: primary_label.into(),
                    icon_data: MENU_ICON_UPDATE.to_vec(),
                    activate: Box::new(move |this: &mut Self| (this.actions)(primary_action)),
                    ..Default::default()
                }
                .into(),
                StandardItem {
                    label: "Dismiss reminder".into(),
                    activate: Box::new(|this: &mut Self| {
                        (this.actions)(TrayAction::DismissGuidance)
                    }),
                    ..Default::default()
                }
                .into(),
            ];
            // Keep alerts to at most ONE top-level row by folding pending model
            // cleanup inside the active guidance submenu.
            if self.upgrade.cleanup {
                submenu.push(MenuItem::Separator);
                submenu.push(
                    StandardItem {
                        label: "Remove old model files".into(),
                        icon_data: MENU_ICON_TRASH.to_vec(),
                        activate: Box::new(|this: &mut Self| {
                            (this.actions)(TrayAction::CleanupOldModels)
                        }),
                        ..Default::default()
                    }
                    .into(),
                );
                submenu.push(
                    StandardItem {
                        label: "Keep old files (dismiss)".into(),
                        activate: Box::new(|this: &mut Self| {
                            (this.actions)(TrayAction::DismissCleanup)
                        }),
                        ..Default::default()
                    }
                    .into(),
                );
            }
            items.push(
                SubMenu {
                    label: g.label.clone(),
                    icon_data: MENU_ICON_UPDATE.to_vec(),
                    submenu,
                    ..Default::default()
                }
                .into(),
            );
        } else if self.upgrade.cleanup {
            items.push(
                SubMenu {
                    label: "Remove old model files".into(),
                    icon_data: MENU_ICON_TRASH.to_vec(),
                    submenu: vec![
                        StandardItem {
                            label: "Remove old model files".into(),
                            icon_data: MENU_ICON_TRASH.to_vec(),
                            activate: Box::new(|this: &mut Self| {
                                (this.actions)(TrayAction::CleanupOldModels)
                            }),
                            ..Default::default()
                        }
                        .into(),
                        StandardItem {
                            label: "Keep old files (dismiss)".into(),
                            activate: Box::new(|this: &mut Self| {
                                (this.actions)(TrayAction::DismissCleanup)
                            }),
                            ..Default::default()
                        }
                        .into(),
                    ],
                    ..Default::default()
                }
                .into(),
            );
        }
        items
    }

    fn badged(&self) -> bool {
        self.guidance.as_ref().is_some_and(|g| g.badge) && self.state == TrayState::Idle
    }

    fn tooltip_title(&self) -> String {
        if let Some(g) = &self.guidance {
            format!("Voxtype: {} ({})", self.status_text(), g.tooltip_summary)
        } else {
            format!("Voxtype: {}", self.status_text())
        }
    }
}

impl Tray for VoxtypeTray {
    const MENU_ON_ACTIVATE: bool = true;
    fn id(&self) -> String {
        "voxtype".into()
    }
    fn title(&self) -> String {
        "Voxtype".into()
    }
    // Quickshell prefers a nonempty theme name even when it cannot resolve it.
    // Always publish embedded pixels, independent of optional icon installation.
    fn icon_name(&self) -> String {
        String::new()
    }
    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        let badged = self.badged();
        state_icons(self.state, badged)
    }
    fn attention_icon_name(&self) -> String {
        String::new()
    }
    fn attention_icon_pixmap(&self) -> Vec<ksni::Icon> {
        self.icon_pixmap()
    }
    fn status(&self) -> Status {
        self.state.sni_status()
    }
    fn tool_tip(&self) -> ToolTip {
        let description = match &self.guidance {
            Some(g) if !g.details.is_empty() => {
                format!("{}\n{}", self.status_text(), g.details.join("\n"))
            }
            Some(g) => format!("{}\n{}", self.status_text(), g.tooltip_summary),
            None => self.status_text(),
        };
        ToolTip {
            // Omarchy's compact tooltip displays the title, not the body.
            title: self.tooltip_title(),
            description,
            ..Default::default()
        }
    }
    // Hosts use ItemIsMenu to show the native menu. Legacy Activate is harmless.
    fn activate(&mut self, _x: i32, _y: i32) {}
    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        let mut menu: Vec<ksni::MenuItem<Self>> = vec![StandardItem {
            label: format!("Voxtype: {}", self.status_text()),
            enabled: false,
            ..Default::default()
        }
        .into()];
        if let Some(dictate_with) = self.dictate_with_menu() {
            menu.push(dictate_with);
        }
        menu.push(
            StandardItem {
                label: "Settings...".into(),
                icon_data: MENU_ICON_SETTINGS.to_vec(),
                activate: Box::new(|this: &mut Self| (this.actions)(TrayAction::OpenSettings)),
                ..Default::default()
            }
            .into(),
        );
        menu.extend(self.guidance_items());
        menu.push(self.history_item());
        menu.extend(self.meeting_items());
        menu.push(self.language_menu());
        menu.push(MenuItem::Separator);
        menu.push(
            StandardItem {
                label: if self.state == TrayState::Recording {
                    "Stop Recording"
                } else {
                    "Start Recording"
                }
                .into(),
                enabled: !matches!(self.state, TrayState::Transcribing | TrayState::Stopped),
                activate: Box::new(|this: &mut Self| {
                    if !matches!(this.state, TrayState::Transcribing | TrayState::Stopped) {
                        (this.actions)(TrayAction::ToggleRecording);
                    }
                }),
                ..Default::default()
            }
            .into(),
        );
        if matches!(self.state, TrayState::Recording | TrayState::Transcribing) {
            menu.push(
                StandardItem {
                    label: "Cancel".into(),
                    enabled: true,
                    activate: Box::new(|this: &mut Self| {
                        if matches!(this.state, TrayState::Recording | TrayState::Transcribing) {
                            (this.actions)(TrayAction::Cancel);
                        }
                    }),
                    ..Default::default()
                }
                .into(),
            );
        }
        menu.push(MenuItem::Separator);
        menu.push(
            StandardItem {
                label: "Quit".into(),
                icon_data: MENU_ICON_EXIT.to_vec(),
                activate: Box::new(|this: &mut Self| (this.actions)(TrayAction::Quit)),
                ..Default::default()
            }
            .into(),
        );
        menu
    }
    fn watcher_offline(&self, reason: ksni::OfflineReason) -> bool {
        tracing::debug!(?reason, "Tray host offline; waiting for it to return");
        true
    }
}

/// Embedded 22x22 PNG menu icons delivered via dbusmenu `icon-data` (#1281).
///
/// Hosts such as Omarchy's Quickshell prefer `icon-name` over `icon-data` and
/// fall back to a black/magenta checkerboard when `QT_QPA_PLATFORMTHEME` is
/// unset and `QIcon::fromTheme()` cannot resolve theme names. Publishing
/// embedded PNG bytes avoids theme lookups altogether.
const MENU_ICON_SETTINGS: &[u8] = include_bytes!("../assets/menu-icons/preferences-system.png");
const MENU_ICON_UPDATE: &[u8] =
    include_bytes!("../assets/menu-icons/software-update-available.png");
const MENU_ICON_TRASH: &[u8] = include_bytes!("../assets/menu-icons/user-trash.png");
const MENU_ICON_EXIT: &[u8] = include_bytes!("../assets/menu-icons/application-exit.png");

/// Tray icon pixmap sizes published over SNI (#1227).
///
/// Panels draw tray icons at 16–32 px; providing pre-scaled small pixmaps
/// alongside the 128 px master keeps thin strokes legible on high-DPI bars.
const TRAY_ICON_SIZES: &[usize] = &[16, 22, 24, 32, 128];

/// Build the full set of SNI pixmaps for `state` (with optional upgrade badge).
fn state_icons(state: TrayState, badged: bool) -> Vec<ksni::Icon> {
    let base = base_icon(state);
    TRAY_ICON_SIZES
        .iter()
        .map(|&size| {
            let mut icon = if size as i32 == base.width && size as i32 == base.height {
                base.clone()
            } else {
                downscale_icon(base, size)
            };
            apply_state_badge(&mut icon, state);
            if badged {
                upgrade_badge(&mut icon);
            }
            icon
        })
        .collect()
}

/// Area-averaged downscale in premultiplied ARGB with a slight alpha boost
/// so thin 2 px strokes remain legible at 16–24 px (#1227).
fn downscale_icon(src: &ksni::Icon, target: usize) -> ksni::Icon {
    let sw = src.width.max(1) as usize;
    let sh = src.height.max(1) as usize;
    let mut data = vec![0u8; target * target * 4];
    for ty in 0..target {
        let y0 = ty * sh / target;
        let y1 = ((ty + 1) * sh / target).max(y0 + 1).min(sh);
        for tx in 0..target {
            let x0 = tx * sw / target;
            let x1 = ((tx + 1) * sw / target).max(x0 + 1).min(sw);
            let mut sa = 0.0f64;
            let mut sr = 0.0f64;
            let mut sg = 0.0f64;
            let mut sb = 0.0f64;
            let mut count = 0.0f64;
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let i = (sy * sw + sx) * 4;
                    let a = src.data[i] as f64 / 255.0;
                    sa += a;
                    sr += src.data[i + 1] as f64 * a;
                    sg += src.data[i + 2] as f64 * a;
                    sb += src.data[i + 3] as f64 * a;
                    count += 1.0;
                }
            }
            let out_i = (ty * target + tx) * 4;
            if sa > 0.0 && count > 0.0 {
                let avg_a = (sa / count).clamp(0.0, 1.0);
                // Mild gamma lift on alpha keeps thin strokes crisp at 16–24 px.
                let boosted_a = avg_a.powf(0.75).clamp(0.0, 1.0);
                data[out_i] = (boosted_a * 255.0).round() as u8;
                data[out_i + 1] = (sr / sa).round().clamp(0.0, 255.0) as u8;
                data[out_i + 2] = (sg / sa).round().clamp(0.0, 255.0) as u8;
                data[out_i + 3] = (sb / sa).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    ksni::Icon {
        width: target as i32,
        height: target as i32,
        data,
    }
}

// Embedded fallback means a read-only home or a missing icon installer is harmless.
// PNG pixels are converted to SNI's network-order ARGB, not native-endian RGBA.
fn base_icon(state: TrayState) -> &'static ksni::Icon {
    static IDLE: OnceLock<ksni::Icon> = OnceLock::new();
    static RECORDING: OnceLock<ksni::Icon> = OnceLock::new();
    let recording = matches!(state, TrayState::Recording | TrayState::Error);
    if recording { &RECORDING } else { &IDLE }.get_or_init(|| {
        let bytes: &[u8] = if recording {
            include_bytes!("../assets/icon-recording.png")
        } else {
            include_bytes!("../assets/icon.png")
        };
        let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        // Bundled assets are checked by tests, not read from external files.
        let mut reader = decoder.read_info().expect("bundled tray PNG");
        let mut pixels = vec![0; reader.output_buffer_size()];
        let info = reader
            .next_frame(&mut pixels)
            .expect("bundled tray PNG pixels");
        let channels = info.color_type.samples();
        let mut data = Vec::with_capacity(info.width as usize * info.height as usize * 4);
        for p in pixels[..info.buffer_size()].chunks_exact(channels) {
            data.extend_from_slice(&[if channels == 4 { p[3] } else { 255 }, p[0], p[1], p[2]]);
        }
        ksni::Icon {
            width: info.width as i32,
            height: info.height as i32,
            data,
        }
    })
}

/// Distinct high-contrast badges distinguish busy/error without color, scaled
/// proportionally to the pixmap size.
fn apply_state_badge(icon: &mut ksni::Icon, state: TrayState) {
    if !matches!(state, TrayState::Transcribing | TrayState::Error) {
        return;
    }
    let w = icon.width.max(0) as usize;
    let h = icon.height.max(0) as usize;
    if w < 12 || h < 12 || icon.data.len() < w * h * 4 {
        return;
    }
    let pad = (w / 32).max(1);
    let badge = (w / 4).max(5);
    let y0 = pad;
    let y1 = (pad + badge).min(h);
    let x0 = w.saturating_sub(pad + badge);
    let x1 = w.saturating_sub(pad);
    let bw = (x1 - x0).max(1);
    let bh = (y1 - y0).max(1);
    for y in y0..y1 {
        let ry = ((y - y0) * 32) / bh;
        for x in x0..x1 {
            let rx = ((x - x0) * 32) / bw;
            let i = (y * w + x) * 4;
            let mark = if state == TrayState::Error {
                (13..=18).contains(&rx) && !(20..=24).contains(&ry)
            } else {
                (4..=6).contains(&ry) || (25..=27).contains(&ry) || (rx + ry) % 16 < 3
            };
            icon.data[i..i + 4].copy_from_slice(if mark {
                &[255, 255, 255, 255]
            } else {
                &[255, 30, 30, 30]
            });
        }
    }
}

/// A filled dot in the top-right corner, ringed in white so it reads on light
/// and dark bars alike. Only drawn on the idle icon: recording, transcribing
/// and error already carry their own marks, and those states matter more.
fn upgrade_badge(icon: &mut ksni::Icon) {
    let w = icon.width.max(0) as usize;
    let h = icon.height.max(0) as usize;
    if w < 16 || h < 16 || icon.data.len() < w * h * 4 {
        return;
    }
    let r = (w.min(h) / 8).max(3) as i64;
    let ring_w = if w <= 24 { 1 } else { 2 };
    let pad = if w <= 24 { 1 } else { 2 };
    let (cx, cy) = (w as i64 - r - pad, r + pad);
    for y in 0..h as i64 {
        for x in 0..w as i64 {
            let d2 = (x - cx).pow(2) + (y - cy).pow(2);
            if d2 > r * r {
                continue;
            }
            let ring = d2 > (r - ring_w).pow(2);
            let i = (y as usize * w + x as usize) * 4;
            // Network-order ARGB, as everywhere else in this file.
            icon.data[i..i + 4].copy_from_slice(if ring {
                &[255, 255, 255, 255]
            } else {
                &[255, 0x2f, 0x80, 0xed]
            });
        }
    }
}

/// Explicit shutdown is essential: dropping a ksni Handle alone does not close it.
struct ServiceGuard(ksni::Handle<VoxtypeTray>);
impl Drop for ServiceGuard {
    fn drop(&mut self) {
        drop(self.0.shutdown());
    }
}

struct TrayChannels {
    rx: watch::Receiver<TrayState>,
    upgrade_rx: mpsc::UnboundedReceiver<UpgradeMenu>,
    guidance_rx: watch::Receiver<Option<crate::advisor::TrayGuidance>>,
    meeting_rx: watch::Receiver<MeetingMenu>,
    history_rx: watch::Receiver<HistoryMenu>,
    source_rx: watch::Receiver<Option<crate::status_json::IdleNote>>,
}

fn spawn_inner(
    actions: Actions,
    language: Option<Arc<Mutex<crate::language_selection::LanguageMenu>>>,
    channels: TrayChannels,
) -> tokio::task::JoinHandle<()> {
    let TrayChannels {
        mut rx,
        mut upgrade_rx,
        mut guidance_rx,
        mut meeting_rx,
        mut history_rx,
        mut source_rx,
    } = channels;
    tokio::spawn(async move {
        let initial = *rx.borrow_and_update();
        let (start_tx, mut start_rx) = mpsc::unbounded_channel();
        let tray = VoxtypeTray {
            state: initial,
            actions,
            language,
            upgrade: UpgradeMenu::default(),
            guidance: guidance_rx.borrow_and_update().clone(),
            meeting: *meeting_rx.borrow_and_update(),
            history: *history_rx.borrow_and_update(),
            starting: None,
            start_clicked: Some(start_tx),
            source: source_rx.borrow_and_update().clone(),
            dictation: None,
        };
        let start = tray.assume_sni_available(true).spawn();
        // Bounded, cancellable startup. D-Bus must never hold dictation startup hostage.
        let handle = tokio::select! {
            _ = rx.wait_for(|_| false) => return,
            result = tokio::time::timeout(Duration::from_secs(5), start) => match result {
                Ok(Ok(h)) => ServiceGuard(h),
                Ok(Err(error)) => { tracing::warn!(?error, "Native tray unavailable; dictation continues"); return; }
                Err(_) => { tracing::warn!("Native tray startup timed out; dictation continues"); return; }
            }
        };
        // Reflect a state that arrived during registration.
        let state = *rx.borrow_and_update();
        let guidance = guidance_rx.borrow_and_update().clone();
        let meeting = *meeting_rx.borrow_and_update();
        let history = *history_rx.borrow_and_update();
        let source = source_rx.borrow_and_update().clone();
        handle
            .0
            .update(|tray| {
                tray.state = state;
                tray.guidance = guidance;
                tray.set_meeting(meeting);
                tray.history = history;
                tray.source = source;
                tray.dictation = crate::status_json::DictationStatus::read_live(
                    &crate::config::Config::runtime_dir(),
                );
            })
            .await;
        // The state channel alone decides the tray's lifetime; upgrade senders
        // held by background refreshes must never keep it alive, and neither
        // does the meeting channel.
        let mut upgrades_open = true;
        let mut guidance_open = true;
        let mut meeting_open = true;
        let mut history_open = true;
        let mut source_open = true;
        let mut start_deadline: Option<tokio::time::Instant> = None;
        loop {
            tokio::select! {
                Some(()) = start_rx.recv() => {
                    start_deadline = Some(tokio::time::Instant::now() + MEETING_START_TIMEOUT);
                }
                _ = async {
                    match start_deadline {
                        Some(deadline) => tokio::time::sleep_until(deadline).await,
                        None => std::future::pending().await,
                    }
                } => {
                    start_deadline = None;
                    if handle.0.update(|tray| tray.expire_start()).await.is_none() {
                        break;
                    }
                }
                _ = MEETING_START_FAILED.notified() => {
                    start_deadline = None;
                    if handle.0.update(|tray| tray.starting = None).await.is_none() {
                        break;
                    }
                }
                changed = rx.changed() => {
                    if changed.is_err() {
                        break;
                    }
                    let state = *rx.borrow_and_update();
                    if handle.0.update(|tray| tray.state = state).await.is_none() {
                        break;
                    }
                }
                menu = upgrade_rx.recv(), if upgrades_open => match menu {
                    Some(menu) => {
                        if handle.0.update(|tray| tray.upgrade = menu).await.is_none() {
                            break;
                        }
                    }
                    None => upgrades_open = false,
                },
                changed = guidance_rx.changed(), if guidance_open => {
                    if changed.is_err() {
                        guidance_open = false;
                        continue;
                    }
                    let guidance = guidance_rx.borrow_and_update().clone();
                    if handle.0.update(|tray| tray.guidance = guidance).await.is_none() {
                        break;
                    }
                }
                changed = meeting_rx.changed(), if meeting_open => {
                    if changed.is_err() {
                        meeting_open = false;
                        continue;
                    }
                    let meeting = *meeting_rx.borrow_and_update();
                    if handle.0.update(|tray| tray.set_meeting(meeting)).await.is_none() {
                        break;
                    }
                }
                changed = history_rx.changed(), if history_open => {
                    if changed.is_err() { history_open = false; continue; }
                    let history = *history_rx.borrow_and_update();
                    if handle.0.update(|tray| tray.history = history).await.is_none() { break; }
                }
                changed = source_rx.changed(), if source_open => {
                    if changed.is_err() { source_open = false; continue; }
                    let source = source_rx.borrow_and_update().clone();
                    if handle
                        .0
                        .update(|tray| {
                            tray.source = source;
                            tray.dictation = crate::status_json::DictationStatus::read_live(
                                &crate::config::Config::runtime_dir(),
                            );
                        })
                        .await
                        .is_none()
                    {
                        break;
                    }
                }
            }
        }
        handle.0.shutdown().await;
    })
}

/// Starts a tray with recording-free actions for protocol and host probes.
pub fn spawn_with_actions(
    rx: watch::Receiver<TrayState>,
    actions: mpsc::Sender<TrayAction>,
) -> tokio::task::JoinHandle<()> {
    spawn_inner(
        Arc::new(move |action| {
            let _ = actions.try_send(action);
        }),
        None,
        TrayChannels {
            rx,
            upgrade_rx: mpsc::unbounded_channel().1,
            guidance_rx: watch::channel(None).1,
            meeting_rx: watch::channel(MeetingMenu::default()).1,
            history_rx: watch::channel(HistoryMenu::default()).1,
            source_rx: watch::channel(None).1,
        },
    )
}

/// Spawn the daemon tray. Only explicit menu actions run the fixed CLI commands.
pub fn spawn(rx: watch::Receiver<TrayState>) -> tokio::task::JoinHandle<()> {
    spawn_inner(
        Arc::new(dispatch_action),
        None,
        TrayChannels {
            rx,
            upgrade_rx: mpsc::unbounded_channel().1,
            guidance_rx: watch::channel(None).1,
            meeting_rx: watch::channel(MeetingMenu::default()).1,
            history_rx: watch::channel(HistoryMenu::default()).1,
            source_rx: watch::channel(None).1,
        },
    )
}

fn dispatch_action(action: TrayAction) {
    if is_history_action(action) {
        tokio::spawn(run_history_action(action, None));
        return;
    }
    if matches!(action, TrayAction::SelectLanguage(_)) {
        tracing::warn!("Language action requires the daemon control channel");
        return;
    }
    if action == TrayAction::OpenHealth {
        open_health();
        return;
    }
    if action == TrayAction::OpenCalibration {
        open_calibration();
        return;
    }
    if action == TrayAction::OpenModelUpgrade {
        open_model_upgrade();
        return;
    }
    if matches!(
        action,
        TrayAction::DismissGuidance | TrayAction::DismissCleanup
    ) {
        return;
    }
    if action == TrayAction::CleanupOldModels {
        tokio::spawn(run_cleanup());
        return;
    }
    static OPENING: AtomicBool = AtomicBool::new(false);
    if action == TrayAction::OpenSettings && OPENING.swap(true, Ordering::AcqRel) {
        return;
    }
    if action == TrayAction::OpenMeetings {
        tokio::spawn(open_meetings());
        return;
    }
    if action == TrayAction::Quit {
        // Send SIGTERM to the daemon process so it runs its normal graceful
        // shutdown and exits 0 (keeping systemd's Restart=on-failure stopped,
        // and exiting cleanly when started manually) (#1209).
        unsafe {
            libc::kill(std::process::id() as libc::pid_t, libc::SIGTERM);
        }
        return;
    }
    tokio::spawn(async move {
        // On Omarchy with the Settings panel loaded, open the panel. Other
        // desktops get the GTK settings window when it is installed, and
        // anything else (no shell, no window, no display) the TUI.
        if action == TrayAction::OpenSettings && open_settings_plugin(&["open"]).await {
            OPENING.store(false, Ordering::Release);
            return;
        }
        if action == TrayAction::OpenSettings {
            if let Some(window) = settings_window(None) {
                let spawned = Command::from(window).spawn();
                OPENING.store(false, Ordering::Release);
                match spawned {
                    // Reap it when it closes; a second launch hands over to
                    // the running window and exits at once.
                    Ok(mut child) => {
                        let _ = child.wait().await;
                    }
                    Err(error) => tracing::warn!(%error, "Could not open the settings window"),
                }
                return;
            }
        }
        let result = async {
            let bin = std::env::current_exe()?;
            let mut command = if action == TrayAction::OpenSettings {
                let companion = bin
                    .parent()
                    .unwrap_or(std::path::Path::new("."))
                    .join("voxtype-configure-launcher");
                Command::new(if companion.is_file() {
                    companion
                } else {
                    std::path::PathBuf::from("voxtype-configure-launcher")
                })
            } else {
                cli_command(&bin, action)
            };
            command.stdin(std::process::Stdio::null()).status().await
        }
        .await;
        if action == TrayAction::OpenSettings {
            OPENING.store(false, Ordering::Release);
        }
        match result {
            Ok(status) if status.success() => {}
            error => {
                tracing::warn!(?action, ?error, "Tray action failed");
                if action == TrayAction::StartMeeting {
                    MEETING_START_FAILED.notify_one();
                }
            }
        }
    });
}

/// The GTK settings window, for desktops without the Omarchy panel.
/// `setup` opens it on the `local` or `cloud` setup.
fn settings_window(setup: Option<&str>) -> Option<std::process::Command> {
    settings_window_section(None, setup)
}

/// The GTK settings window opened on a specific `section` (e.g. `"Health"` or
/// `"Audio"`) and/or `setup`.
fn settings_window_section(
    section: Option<&str>,
    setup: Option<&str>,
) -> Option<std::process::Command> {
    crate::meeting::view::frontend::settings_window_command(
        &crate::osd::frontend::SystemProbe,
        None,
        section,
        setup,
    )
}

fn is_history_action(action: TrayAction) -> bool {
    matches!(
        action,
        TrayAction::OpenHistory
            | TrayAction::EnableHistory
            | TrayAction::CopyLastTranscript
            | TrayAction::PauseHistory
            | TrayAction::ResumeHistory
    )
}

async fn run_history_action(action: TrayAction, config_path: Option<std::path::PathBuf>) {
    // The public history frontdoor owns integrated/standalone/GTK selection.
    let result = async {
        let mut command = Command::new(std::env::current_exe()?);
        if let Some(path) = config_path {
            command.arg("--config").arg(path);
        }
        command
            .args(action.cli_args().unwrap_or_default())
            .stdin(std::process::Stdio::null())
            .output()
            .await
    }
    .await;
    match result {
        Ok(output) if output.status.success() => {}
        result => tracing::warn!(?action, ?result, "History tray action failed"),
    }
}

/// The meeting view in the Omarchy panel when that plugin answers, otherwise
/// `voxtype meeting view`, which asks whichever shell hosts the view
/// (voxtype's own Quickshell shell) to show it.
async fn open_meetings() {
    static OPENING: AtomicBool = AtomicBool::new(false);
    if OPENING.swap(true, Ordering::AcqRel) {
        return;
    }
    if !open_settings_plugin(&["meetings"]).await {
        let result = match std::env::current_exe() {
            Ok(bin) => {
                cli_command(&bin, TrayAction::OpenMeetings)
                    .stdin(std::process::Stdio::null())
                    .status()
                    .await
            }
            Err(e) => Err(e),
        };
        match result {
            Ok(status) if status.success() => {}
            error => tracing::warn!(?error, "Tray could not open the meeting view"),
        }
    }
    OPENING.store(false, Ordering::Release);
}

/// The `voxtype` command an action runs: the same subcommand a user or a
/// compositor binding would, so the daemon applies the same rules either way.
fn cli_command(bin: &std::path::Path, action: TrayAction) -> Command {
    let mut command = Command::new(bin);
    command.args(action.cli_args().unwrap_or_default());
    command
}

// ------------------------------------------------------- meeting mode offer

/// On daemon start: show "Turn on meetings..." while meeting mode is off,
/// and post the offer notification when one is due.
async fn offer_meetings(
    enabled: bool,
    offer_enabled: bool,
    config_path: Option<std::path::PathBuf>,
    meeting_tx: watch::Sender<MeetingMenu>,
) {
    use crate::meeting_offer as offer;
    if enabled || !offer_enabled {
        return;
    }
    let path = offer::OfferState::path();
    let decision = {
        let path = path.clone();
        tokio::task::spawn_blocking(move || {
            offer::on_daemon_start(
                &path,
                enabled,
                offer_enabled,
                offer::recorder_installed_here(),
                offer::now_secs(),
            )
        })
        .await
        .unwrap_or_default()
    };
    meeting_tx.send_modify(|m| m.offer = decision.show_entry);
    let Some(kind) = decision.notify else { return };
    let answer = match zbus::Connection::session().await {
        Ok(conn) => offer::notify::ask(&conn, kind).await,
        Err(e) => Err(e.into()),
    };
    match answer {
        Ok(offer::Answer::TurnOn) => enable_meetings(config_path, meeting_tx).await,
        Ok(answer) => {
            offer::record_answer(&path, answer);
            if answer == offer::Answer::Never {
                meeting_tx.send_modify(|m| m.offer = false);
            }
        }
        Err(e) => tracing::debug!("Meeting offer notification unavailable: {}", e),
    }
}

/// Turn meeting mode on from the tray or the offer notification.
async fn enable_meetings(
    config_path: Option<std::path::PathBuf>,
    meeting_tx: watch::Sender<MeetingMenu>,
) {
    use crate::meeting_offer as offer;
    let result = match offer::Enabler::for_daemon(config_path) {
        Ok(enabler) => enabler.enable().await,
        Err(e) => Err(e),
    };
    match result {
        // The restart replaces this process; nothing more to show.
        Ok(offer::Enabled::Restarting) => meeting_tx.send_modify(|m| m.offer = false),
        Ok(offer::Enabled::RestartNeeded(why)) => {
            tracing::info!("Meeting mode turned on; restart needed: {}", why);
            meeting_tx.send_modify(|m| {
                m.offer = false;
                m.restart_pending = true;
            });
            let (summary, body) = offer::restart_needed_wording();
            crate::notification::send(summary, body).await;
        }
        Err(e) => {
            tracing::warn!("Could not turn on meeting mode: {}", e);
            crate::notification::send(
                "Could not turn on meetings",
                "Run: voxtype config set meeting.enabled true",
            )
            .await;
        }
    }
}

// ------------------------------------------------------------ model upgrades

const SETTINGS_PLUGIN_TIMEOUT: Duration = Duration::from_secs(3);
/// Read guidance & upgrade offers after startup has settled, never in its way.
const MIGRATE_STATUS_DELAY: Duration = Duration::from_secs(3);
/// How often the history entries re-read `[history]` where the config
/// file's directory cannot be watched.
const HISTORY_POLL: Duration = Duration::from_secs(1);

fn graphical_session() -> bool {
    ["WAYLAND_DISPLAY", "DISPLAY"]
        .iter()
        .any(|k| std::env::var_os(k).is_some_and(|v| !v.is_empty()))
}

fn find_in_path(name: &str) -> Option<std::path::PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    if name.is_empty() {
        return None;
    }
    let candidate = std::path::Path::new(name);
    if candidate.components().count() > 1 {
        return candidate.is_file().then(|| candidate.to_path_buf());
    }
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join(name))
        .find(|p| {
            p.metadata()
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
}

/// Terminals in the same order and with the same window class as
/// `voxtype-configure-launcher`, so compositor rules written for the TUI
/// (`class:^(voxtype)$`) float this window too. `$TERMINAL` wins when set.
const TERMINALS: &[&str] = &[
    "ghostty",
    "alacritty",
    "kitty",
    "foot",
    "wezterm",
    "konsole",
    "gnome-terminal",
    "xterm",
    "xfce4-terminal",
];

/// argv that opens `program` in `terminal`. The terminal's own name decides
/// the flag shape; an unknown one gets `-e`, as in the launcher.
fn terminal_argv(terminal: &str, program: &[String]) -> Vec<String> {
    let name = std::path::Path::new(terminal)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(terminal);
    let prefix: &[&str] = match name {
        "ghostty" => &["--class=voxtype", "-e"],
        "alacritty" => &["--class", "voxtype", "-e"],
        "kitty" => &["--class", "voxtype"],
        "foot" => &["--app-id", "voxtype"],
        "wezterm" => &["start", "--class", "voxtype", "--"],
        "xterm" => &["-class", "voxtype", "-e"],
        "gnome-terminal" => &["--"],
        "xfce4-terminal" => &["-x"],
        _ => &["-e"],
    };
    std::iter::once(terminal.to_string())
        .chain(prefix.iter().map(|s| s.to_string()))
        .chain(program.iter().cloned())
        .collect()
}

/// `voxtype setup migrate` under `sh`, held open afterwards so the outcome
/// stays readable. The binary path is passed as `$0`, never spliced into the
/// script, so a path with spaces or quotes cannot change what runs.
fn migrate_program(bin: &std::path::Path) -> Vec<String> {
    vec![
        "sh".into(),
        "-c".into(),
        "\"$0\" setup migrate; status=$?; printf '\\nPress Enter to close. '; read -r _; exit $status"
            .into(),
        bin.to_string_lossy().into_owned(),
    ]
}

/// `voxtype advise` under `sh`, held open afterwards so the report stays
/// readable when neither the Omarchy Settings panel nor GTK4 settings window
/// is available.
fn advise_program(bin: &std::path::Path) -> Vec<String> {
    vec![
        "sh".into(),
        "-c".into(),
        "\"$0\" advise; status=$?; printf '\\nPress Enter to close. '; read -r _; exit $status"
            .into(),
        bin.to_string_lossy().into_owned(),
    ]
}

/// `voxtype setup calibrate` under `sh`, held open afterwards so the results
/// table stays readable.
fn calibrate_program(bin: &std::path::Path) -> Vec<String> {
    vec![
        "sh".into(),
        "-c".into(),
        "\"$0\" setup calibrate; status=$?; printf '\\nPress Enter to close. '; read -r _; exit $status"
            .into(),
        bin.to_string_lossy().into_owned(),
    ]
}

fn find_terminal() -> Option<std::path::PathBuf> {
    let preferred = std::env::var("TERMINAL").ok();
    preferred
        .iter()
        .map(String::as_str)
        .chain(TERMINALS.iter().copied())
        .find_map(find_in_path)
}

/// Open the settings on the cloud setup, for the first-run "Use the cloud"
/// action: the Omarchy panel's cloud setup (`setup cloud`, which opens the
/// panel there or jumps to it, and never closes it), then the shell's
/// `summon` with the `{"setup":"cloud"}` payload for an older panel, then
/// its Engine section, else `voxtype configure` through its launcher.
/// Returns whether one of them opened.
pub async fn open_cloud_settings() -> bool {
    if open_settings_plugin(&["setup", "cloud"]).await
        || summon_panel_cloud_setup(find_omarchy_shell()).await
        || open_settings_engine_section().await
    {
        return true;
    }
    if !graphical_session() {
        tracing::warn!("No graphical session; run `voxtype configure` to choose a cloud engine");
        return false;
    }
    // The GTK settings window, straight on its cloud setup.
    if let Some(window) = settings_window(Some("cloud")) {
        match Command::from(window).spawn() {
            Ok(mut child) => {
                tokio::spawn(async move {
                    let _ = child.wait().await;
                });
                return true;
            }
            Err(error) => tracing::warn!(%error, "Could not open the settings window"),
        }
    }
    let launcher = std::env::current_exe()
        .ok()
        .and_then(|bin| {
            bin.parent()
                .map(|dir| dir.join("voxtype-configure-launcher"))
        })
        .filter(|companion| companion.is_file())
        .unwrap_or_else(|| std::path::PathBuf::from("voxtype-configure-launcher"));
    match Command::new(launcher)
        .stdin(std::process::Stdio::null())
        .status()
        .await
    {
        Ok(status) => status.success(),
        Err(error) => {
            tracing::warn!(%error, "Could not open voxtype configure");
            false
        }
    }
}

/// The cloud setup through the shell's registry, for a panel that predates
/// the `setup` verb but takes the payload form: `omarchy-shell shell summon
/// io.voxtype.settings '{"setup":"cloud"}'`. Summon never closes an open
/// panel. The shell's summon answers `ok` when it opened the panel and
/// `unknown` when the plugin is missing or disabled, exiting 0 both times,
/// so only `ok` counts.
async fn summon_panel_cloud_setup(shell: Option<std::path::PathBuf>) -> bool {
    let Some(shell) = shell else {
        return false;
    };
    let mut command = Command::new(shell);
    command
        .args([
            "shell",
            "summon",
            "io.voxtype.settings",
            r#"{"setup":"cloud"}"#,
        ])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    match tokio::time::timeout(SETTINGS_PLUGIN_TIMEOUT, command.output()).await {
        Ok(Ok(out)) => out.status.success() && String::from_utf8_lossy(&out.stdout).trim() == "ok",
        _ => false,
    }
}

/// Asks the Omarchy Settings plugin to open on its Engine section.
async fn open_settings_engine_section() -> bool {
    open_settings_plugin(&["section", "Engine"]).await
}

/// Asks the Omarchy Settings plugin to open on its Health section.
async fn open_settings_health_section() -> bool {
    open_settings_plugin(&["section", "Health"]).await
}

/// Asks the Omarchy Settings plugin to open on its Audio section.
async fn open_settings_audio_section() -> bool {
    open_settings_plugin(&["section", "Audio"]).await
}

/// Calls the Omarchy Settings plugin's IPC target (`omarchy-shell
/// io.voxtype.settings <args>`). Only a literal `ok` counts: a missing
/// shell, a missing plugin and a hung shell all fall through to the caller's
/// terminal fallback.
async fn open_settings_plugin(args: &[&str]) -> bool {
    open_settings_plugin_with(find_omarchy_shell(), args).await
}

/// `omarchy-shell` on PATH, then in Omarchy's bin directory: the daemon runs
/// under systemd, whose PATH usually lacks it.
fn find_omarchy_shell() -> Option<std::path::PathBuf> {
    find_in_path("omarchy-shell").or_else(|| find_in_path("/usr/share/omarchy/bin/omarchy-shell"))
}

async fn open_settings_plugin_with(shell: Option<std::path::PathBuf>, args: &[&str]) -> bool {
    let Some(shell) = shell else {
        return false;
    };
    let mut command = Command::new(shell);
    command
        .arg("io.voxtype.settings")
        .args(args)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    match tokio::time::timeout(SETTINGS_PLUGIN_TIMEOUT, command.output()).await {
        Ok(Ok(out)) => out.status.success() && String::from_utf8_lossy(&out.stdout).trim() == "ok",
        _ => false,
    }
}

fn open_health() {
    static OPENING: AtomicBool = AtomicBool::new(false);
    if !graphical_session() {
        tracing::warn!("No graphical session; run `voxtype advise` in a terminal");
        return;
    }
    if OPENING.swap(true, Ordering::AcqRel) {
        return;
    }
    tokio::spawn(async move {
        let result: std::io::Result<()> = async {
            if open_settings_health_section().await {
                return Ok(());
            }
            if let Some(window) = settings_window_section(Some("Health"), None) {
                match Command::from(window).spawn() {
                    Ok(mut child) => {
                        let _ = child.wait().await;
                        return Ok(());
                    }
                    Err(error) => {
                        tracing::warn!(%error, "Could not open the GTK settings window on Health")
                    }
                }
            }
            let bin = std::env::current_exe()?;
            if let Some(terminal) = find_terminal() {
                let argv = terminal_argv(&terminal.to_string_lossy(), &advise_program(&bin));
                return Command::new(&argv[0])
                    .args(&argv[1..])
                    .stdin(std::process::Stdio::null())
                    .status()
                    .await
                    .map(|_| ());
            }
            let companion = bin
                .parent()
                .unwrap_or(std::path::Path::new("."))
                .join("voxtype-configure-launcher");
            Command::new(if companion.is_file() {
                companion
            } else {
                std::path::PathBuf::from("voxtype-configure-launcher")
            })
            .stdin(std::process::Stdio::null())
            .status()
            .await
            .map(|_| ())
        }
        .await;
        OPENING.store(false, Ordering::Release);
        if let Err(error) = result {
            tracing::warn!(%error, "Could not open Settings Health / Configuration Advisor");
        }
    });
}

fn open_calibration() {
    static OPENING: AtomicBool = AtomicBool::new(false);
    if !graphical_session() {
        tracing::warn!("No graphical session; run `voxtype setup calibrate` in a terminal");
        return;
    }
    if OPENING.swap(true, Ordering::AcqRel) {
        return;
    }
    tokio::spawn(async move {
        let result: std::io::Result<()> = async {
            let bin = std::env::current_exe()?;
            if let Some(terminal) = find_terminal() {
                let argv = terminal_argv(&terminal.to_string_lossy(), &calibrate_program(&bin));
                return Command::new(&argv[0])
                    .args(&argv[1..])
                    .stdin(std::process::Stdio::null())
                    .status()
                    .await
                    .map(|_| ());
            }
            if open_settings_audio_section().await {
                return Ok(());
            }
            if let Some(window) = settings_window_section(Some("Audio"), None) {
                match Command::from(window).spawn() {
                    Ok(mut child) => {
                        let _ = child.wait().await;
                        return Ok(());
                    }
                    Err(error) => {
                        tracing::warn!(%error, "Could not open the GTK settings window on Audio")
                    }
                }
            }
            Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "no terminal emulator or settings UI found for Guided Voice Calibration",
            ))
        }
        .await;
        OPENING.store(false, Ordering::Release);
        if let Err(error) = result {
            tracing::warn!(%error, "Could not launch Guided Voice Calibration");
        }
    });
}

fn open_model_upgrade() {
    // One window at a time: held until the terminal closes, like the
    // launcher's lock for the TUI.
    static OPENING: AtomicBool = AtomicBool::new(false);
    if !graphical_session() {
        tracing::warn!("No graphical session; run `voxtype setup migrate` in a terminal");
        return;
    }
    if OPENING.swap(true, Ordering::AcqRel) {
        return;
    }
    tokio::spawn(async move {
        let result: std::io::Result<()> = async {
            if open_settings_engine_section().await {
                return Ok(());
            }
            let bin = std::env::current_exe()?;
            let terminal = find_terminal().ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::NotFound, "no terminal emulator found")
            })?;
            let argv = terminal_argv(&terminal.to_string_lossy(), &migrate_program(&bin));
            Command::new(&argv[0])
                .args(&argv[1..])
                .stdin(std::process::Stdio::null())
                .status()
                .await
                .map(|_| ())
        }
        .await;
        OPENING.store(false, Ordering::Release);
        if let Err(error) = result {
            tracing::warn!(%error, "Could not open the model upgrade offer");
        }
    });
}

async fn run_cleanup() {
    static RUNNING: AtomicBool = AtomicBool::new(false);
    if RUNNING.swap(true, Ordering::AcqRel) {
        return;
    }
    let result = async {
        Command::new(std::env::current_exe()?)
            .args(["setup", "migrate", "--cleanup", "--yes"])
            .stdin(std::process::Stdio::null())
            .status()
            .await
    }
    .await;
    RUNNING.store(false, Ordering::Release);
    match result {
        Ok(status) if status.success() => {}
        error => tracing::warn!(?error, "Removing old model files failed"),
    }
}

/// Record a tray prompt in `advisor.json` at `state_path` and return whether
/// `guidance` is now quiet (true when non-urgent and `prompt_count >= 2`).
fn record_guidance_prompt_at(
    state_path: &std::path::Path,
    guidance: &crate::advisor::TrayGuidance,
    now_secs: u64,
) -> bool {
    let mut state = crate::advisor::AdvisorState::load(state_path);
    state.record_tray_prompt(&guidance.nudge_id, &guidance.fingerprint, now_secs);
    if let Err(err) = state.save(state_path) {
        tracing::warn!(%err, "Could not persist tray nudge prompt count");
    }
    let max_prompts = if guidance.urgent {
        0
    } else {
        crate::advisor::DEFAULT_MAX_TRAY_PROMPTS
    };
    state.is_tray_nudge_quiet(&guidance.nudge_id, &guidance.fingerprint, max_prompts)
}

/// Explicitly dismiss `guidance` in `advisor.json` at `state_path`.
fn dismiss_guidance_at(
    state_path: &std::path::Path,
    guidance: &crate::advisor::TrayGuidance,
    now_secs: u64,
) {
    let mut state = crate::advisor::AdvisorState::load(state_path);
    state.dismiss_tray_nudge(&guidance.nudge_id, &guidance.fingerprint, now_secs);
    if let Err(err) = state.save(state_path) {
        tracing::warn!(%err, "Could not persist tray guidance dismissal");
    }
}

/// Explicitly dismiss the post-migration "Remove old model files" prompt in
/// `advisor.json` at `state_path`.
fn dismiss_cleanup_at(state_path: &std::path::Path, cleanup_fp: &str, now_secs: u64) {
    let mut state = crate::advisor::AdvisorState::load(state_path);
    state.dismiss_tray_nudge(crate::advisor::TRAY_NUDGE_CLEANUP, cleanup_fp, now_secs);
    if let Err(err) = state.save(state_path) {
        tracing::warn!(%err, "Could not persist old-model cleanup dismissal");
    }
}

/// Compute the filtered [`UpgradeMenu`], cleanup fingerprint, and consolidated
/// [`crate::advisor::TrayGuidance`] for `config`.
fn compute_tray_upgrade_and_guidance(
    config: &crate::config::Config,
    config_path: Option<&std::path::Path>,
) -> (
    UpgradeMenu,
    Option<String>,
    Option<crate::advisor::TrayGuidance>,
) {
    let status = crate::model_upgrade::status_for_config(config);
    let advisor_state = crate::advisor::AdvisorState::load(&crate::advisor::default_state_path());
    let mut menu = serde_json::to_value(&status)
        .map(|v| UpgradeMenu::from_status_value(&v))
        .unwrap_or_default();
    let cleanup_fp = crate::advisor::cleanup_fingerprint(&status);
    if menu.cleanup && crate::advisor::is_cleanup_dismissed(&status, &advisor_state) {
        menu.cleanup = false;
    }
    let guidance = crate::advisor::tray_guidance_for_config(config, config_path, Some(&status));
    (menu, cleanup_fp, guidance)
}

async fn refresh_guidance_async(
    config: crate::config::Config,
    config_path: Option<std::path::PathBuf>,
    upgrade_tx: mpsc::UnboundedSender<UpgradeMenu>,
    guidance_tx: watch::Sender<Option<crate::advisor::TrayGuidance>>,
    cleanup_fp: Arc<Mutex<Option<String>>>,
) {
    let computed = tokio::task::spawn_blocking(move || {
        compute_tray_upgrade_and_guidance(&config, config_path.as_deref())
    })
    .await;
    if let Ok((menu, fp, guidance)) = computed {
        *cleanup_fp.lock().unwrap() = fp;
        let _ = upgrade_tx.send(menu);
        guidance_tx.send_if_modified(|old| {
            let changed = *old != guidance;
            *old = guidance;
            changed
        });
    }
}

fn handle_guidance_runtime_action(
    action: TrayAction,
    guidance_tx: &watch::Sender<Option<crate::advisor::TrayGuidance>>,
    upgrade_tx: &mpsc::UnboundedSender<UpgradeMenu>,
    cleanup_fp: &Arc<Mutex<Option<String>>>,
) -> bool {
    match action {
        TrayAction::OpenHealth | TrayAction::OpenModelUpgrade | TrayAction::OpenCalibration => {
            dispatch_action(action);
            let current = guidance_tx.borrow().clone();
            let target_matches = current.as_ref().is_some_and(|g| {
                matches!(
                    (action, g.target),
                    (
                        TrayAction::OpenHealth,
                        crate::advisor::TrayGuidanceTarget::Health
                    ) | (
                        TrayAction::OpenModelUpgrade,
                        crate::advisor::TrayGuidanceTarget::ModelUpgrade
                    ) | (
                        TrayAction::OpenCalibration,
                        crate::advisor::TrayGuidanceTarget::Calibrate
                    )
                )
            });
            if target_matches {
                if let Some(g) = current {
                    let g_tx = guidance_tx.clone();
                    tokio::spawn(async move {
                        let quiet = tokio::task::spawn_blocking(move || {
                            record_guidance_prompt_at(
                                &crate::advisor::default_state_path(),
                                &g,
                                crate::advisor::now_epoch_secs(),
                            )
                        })
                        .await
                        .unwrap_or(false);
                        if quiet {
                            g_tx.send_if_modified(|old| {
                                let changed = old.is_some();
                                *old = None;
                                changed
                            });
                        }
                    });
                }
            }
            true
        }
        TrayAction::DismissGuidance => {
            let current = guidance_tx.borrow().clone();
            if let Some(g) = current {
                guidance_tx.send_if_modified(|old| {
                    let changed = old.is_some();
                    *old = None;
                    changed
                });
                let state_path = crate::advisor::default_state_path();
                tokio::spawn(async move {
                    let _ = tokio::task::spawn_blocking(move || {
                        dismiss_guidance_at(&state_path, &g, crate::advisor::now_epoch_secs());
                    })
                    .await;
                });
            }
            true
        }
        TrayAction::DismissCleanup => {
            let fp = cleanup_fp
                .lock()
                .unwrap()
                .clone()
                .unwrap_or_else(|| "cleanup".to_string());
            let _ = upgrade_tx.send(UpgradeMenu {
                offers: Vec::new(),
                cleanup: false,
            });
            tokio::spawn(async move {
                let _ = tokio::task::spawn_blocking(move || {
                    dismiss_cleanup_at(
                        &crate::advisor::default_state_path(),
                        &fp,
                        crate::advisor::now_epoch_secs(),
                    );
                })
                .await;
            });
            true
        }
        _ => false,
    }
}

/// Daemon-owned guard. Early errors/cancellation also request service shutdown.
pub struct TrayRuntime {
    tx: Option<watch::Sender<TrayState>>,
    task: tokio::task::JoinHandle<()>,
    language: Option<Arc<Mutex<crate::language_selection::LanguageMenu>>>,
    language_rx: mpsc::UnboundedReceiver<&'static str>,
    upgrade_tx: mpsc::UnboundedSender<UpgradeMenu>,
    guidance_tx: watch::Sender<Option<crate::advisor::TrayGuidance>>,
    cleanup_fp: Arc<Mutex<Option<String>>>,
    upgrade_refresh: Option<tokio::task::JoinHandle<()>>,
    meeting_tx: watch::Sender<MeetingMenu>,
    history_tx: watch::Sender<HistoryMenu>,
    history_refresh: Option<tokio::task::JoinHandle<()>>,
    source_tx: watch::Sender<Option<crate::status_json::IdleNote>>,
}
impl TrayRuntime {
    pub fn start(enabled: bool) -> Option<Self> {
        if !enabled {
            return None;
        }
        let (tx, rx) = watch::channel(TrayState::Idle);
        let (upgrade_tx, upgrade_rx) = mpsc::unbounded_channel();
        let (guidance_tx, guidance_rx) = watch::channel(None);
        let (meeting_tx, meeting_rx) = watch::channel(MeetingMenu::default());
        let (history_tx, history_rx) = watch::channel(HistoryMenu::default());
        let (source_tx, source_rx) = watch::channel(None);
        Some(Self {
            tx: Some(tx),
            task: spawn_inner(
                Arc::new(dispatch_action),
                None,
                TrayChannels {
                    rx,
                    upgrade_rx,
                    guidance_rx,
                    meeting_rx,
                    history_rx,
                    source_rx,
                },
            ),
            language: None,
            language_rx: mpsc::unbounded_channel().1,
            upgrade_tx,
            guidance_tx,
            cleanup_fp: Arc::new(Mutex::new(None)),
            upgrade_refresh: None,
            meeting_tx,
            history_tx,
            history_refresh: None,
            source_tx,
        })
    }
    /// The daemon's tray. Reads consolidated guidance and cleanup state once
    /// startup has settled, and again after the tray removes old model files.
    pub fn start_for_config(config: &crate::config::Config) -> Option<Self> {
        let (upgrade_tx, upgrade_rx) = mpsc::unbounded_channel();
        let (guidance_tx, guidance_rx) = watch::channel(None);
        let cleanup_fp: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let refresher = upgrade_tx.clone();
        let g_tx = guidance_tx.clone();
        let fp_slot = cleanup_fp.clone();
        let cfg_for_action = config.clone();
        let actions: Actions = Arc::new(move |action| {
            if action == TrayAction::CleanupOldModels {
                let refresher = refresher.clone();
                let g_tx = g_tx.clone();
                let fp_slot = fp_slot.clone();
                let cfg = cfg_for_action.clone();
                tokio::spawn(async move {
                    run_cleanup().await;
                    refresh_guidance_async(cfg, None, refresher, g_tx, fp_slot).await;
                });
            } else if !handle_guidance_runtime_action(action, &g_tx, &refresher, &fp_slot) {
                dispatch_action(action);
            }
        });
        let mut runtime = Self::start_controlled(
            config,
            actions,
            upgrade_tx,
            upgrade_rx,
            guidance_tx,
            guidance_rx,
            cleanup_fp,
        )?;
        let initial_up = runtime.upgrade_tx.clone();
        let initial_g = runtime.guidance_tx.clone();
        let initial_fp = runtime.cleanup_fp.clone();
        let initial_cfg = config.clone();
        runtime.upgrade_refresh = Some(tokio::spawn(async move {
            tokio::time::sleep(MIGRATE_STATUS_DELAY).await;
            refresh_guidance_async(initial_cfg, None, initial_up, initial_g, initial_fp).await;
        }));
        Some(runtime)
    }
    /// The daemon's tray, with the offer to turn meeting mode on when it is
    /// off. `config_path` is the config the daemon runs on, for the
    /// `config set` that Turn on runs.
    pub fn start_for_daemon(
        config: &crate::config::Config,
        config_path: Option<std::path::PathBuf>,
    ) -> Option<Self> {
        let (upgrade_tx, upgrade_rx) = mpsc::unbounded_channel();
        let (guidance_tx, guidance_rx) = watch::channel(None);
        let cleanup_fp: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let refresher = upgrade_tx.clone();
        let g_tx = guidance_tx.clone();
        let fp_slot = cleanup_fp.clone();
        let cfg_for_cleanup = config.clone();
        let path_for_cleanup = config_path.clone();
        // Filled in once the runtime exists; the action closure needs it to
        // update the meeting entries.
        let meeting_slot: Arc<OnceLock<watch::Sender<MeetingMenu>>> = Arc::new(OnceLock::new());
        let slot = meeting_slot.clone();
        let enable_path = config_path.clone();
        let history_path = config_path.clone();
        let actions: Actions = Arc::new(move |action| match action {
            TrayAction::CleanupOldModels => {
                let refresher = refresher.clone();
                let g_tx = g_tx.clone();
                let fp_slot = fp_slot.clone();
                let cfg = cfg_for_cleanup.clone();
                let path = path_for_cleanup.clone();
                tokio::spawn(async move {
                    run_cleanup().await;
                    refresh_guidance_async(cfg, path, refresher, g_tx, fp_slot).await;
                });
            }
            TrayAction::EnableMeetings => {
                if let Some(tx) = slot.get().cloned() {
                    tokio::spawn(enable_meetings(enable_path.clone(), tx));
                }
            }
            action if is_history_action(action) => {
                tokio::spawn(run_history_action(action, history_path.clone()));
            }
            action => {
                if !handle_guidance_runtime_action(action, &g_tx, &refresher, &fp_slot) {
                    dispatch_action(action);
                }
            }
        });
        let mut runtime = Self::start_controlled(
            config,
            actions,
            upgrade_tx,
            upgrade_rx,
            guidance_tx,
            guidance_rx,
            cleanup_fp,
        )?;
        let _ = meeting_slot.set(runtime.meeting_tx.clone());
        let history_tx = runtime.history_tx.clone();
        let mut history_reader =
            crate::history::recorder::Recorder::new(config, config_path.clone());
        // The entries show `[history]` from the config file, so look again
        // when the file's directory changes rather than every second, which
        // woke the idle daemon three times a second for nothing.
        let history_dir = config_path
            .clone()
            .or_else(crate::config::Config::resolve_existing_path)
            .and_then(|path| std::fs::canonicalize(path).ok())
            .and_then(|path| path.parent().map(std::path::Path::to_path_buf));
        runtime.history_refresh = Some(tokio::spawn(async move {
            use crate::trigger_watch::TriggerWatch;
            let mut changes = match history_dir {
                Some(dir) => TriggerWatch::watch_or_poll(&dir, HISTORY_POLL),
                None => TriggerWatch::polling(HISTORY_POLL),
            };
            loop {
                changes.changed().await;
                let refreshed = tokio::task::spawn_blocking(move || {
                    let menu = HistoryMenu::from(history_reader.refresh());
                    (history_reader, menu)
                })
                .await;
                let Ok((reader, menu)) = refreshed else {
                    break;
                };
                history_reader = reader;
                history_tx.send_if_modified(|old| {
                    if *old == menu {
                        false
                    } else {
                        *old = menu;
                        true
                    }
                });
            }
        }));
        let initial_up = runtime.upgrade_tx.clone();
        let initial_g = runtime.guidance_tx.clone();
        let initial_fp = runtime.cleanup_fp.clone();
        let initial_cfg = config.clone();
        let initial_path = config_path.clone();
        let meeting_tx = runtime.meeting_tx.clone();
        let (enabled, offer_enabled) = (config.meeting.enabled, config.meeting.offer_enable);
        runtime.upgrade_refresh = Some(tokio::spawn(async move {
            tokio::time::sleep(MIGRATE_STATUS_DELAY).await;
            tokio::spawn(offer_meetings(
                enabled,
                offer_enabled,
                config_path,
                meeting_tx,
            ));
            refresh_guidance_async(initial_cfg, initial_path, initial_up, initial_g, initial_fp)
                .await;
        }));
        Some(runtime)
    }

    /// Recording-free host harness; non-language actions are delivered, never executed.
    pub fn start_for_config_with_actions(
        config: &crate::config::Config,
        actions: mpsc::Sender<TrayAction>,
    ) -> Option<Self> {
        let (upgrade_tx, upgrade_rx) = mpsc::unbounded_channel();
        let (guidance_tx, guidance_rx) = watch::channel(None);
        Self::start_controlled(
            config,
            Arc::new(move |action| {
                let _ = actions.try_send(action);
            }),
            upgrade_tx,
            upgrade_rx,
            guidance_tx,
            guidance_rx,
            Arc::new(Mutex::new(None)),
        )
    }
    fn start_controlled(
        config: &crate::config::Config,
        other_actions: Actions,
        upgrade_tx: mpsc::UnboundedSender<UpgradeMenu>,
        upgrade_rx: mpsc::UnboundedReceiver<UpgradeMenu>,
        guidance_tx: watch::Sender<Option<crate::advisor::TrayGuidance>>,
        guidance_rx: watch::Receiver<Option<crate::advisor::TrayGuidance>>,
        cleanup_fp: Arc<Mutex<Option<String>>>,
    ) -> Option<Self> {
        if !config.tray.enabled {
            return None;
        }
        let (tx, rx) = watch::channel(TrayState::Idle);
        let language = Arc::new(Mutex::new(
            crate::language_selection::LanguageMenu::for_config(config),
        ));
        let (language_tx, language_rx) = mpsc::unbounded_channel();
        let actions = Arc::new(move |action| match action {
            TrayAction::SelectLanguage(code) => {
                let _ = language_tx.send(code);
            }
            action => other_actions(action),
        });
        let (meeting_tx, meeting_rx) = watch::channel(MeetingMenu {
            enabled: config.meeting.enabled,
            ..Default::default()
        });
        let (history_tx, history_rx) = watch::channel(HistoryMenu::from(&config.history));
        let (source_tx, source_rx) = watch::channel(None);
        let task = spawn_inner(
            actions,
            Some(language.clone()),
            TrayChannels {
                rx,
                upgrade_rx,
                guidance_rx,
                meeting_rx,
                history_rx,
                source_rx,
            },
        );
        Some(Self {
            tx: Some(tx),
            task,
            language: Some(language),
            language_rx,
            upgrade_tx,
            guidance_tx,
            cleanup_fp,
            upgrade_refresh: None,
            meeting_tx,
            history_tx,
            history_refresh: None,
            source_tx,
        })
    }
    /// Show the dictation source next to the idle status: "Ready (Soniox
    /// Cloud)" while plain dictation goes to a cloud engine. The daemon
    /// calls this whenever its setup changes, so a flip shows at once.
    pub fn update_dictation(
        &self,
        status: &crate::status_json::DictationStatus,
        remote_preset: Option<&str>,
    ) {
        let label = status.idle_note(remote_preset);
        self.source_tx.send_if_modified(|old| {
            let changed = *old != label;
            *old = label;
            changed
        });
    }
    /// Replace the upgrade entries with what the status object now says, for
    /// a caller that already holds it (the daemon after computing it).
    pub fn update_upgrade(&self, menu: UpgradeMenu) {
        let _ = self.upgrade_tx.send(menu);
    }
    /// Replace the consolidated tray guidance directly.
    pub fn update_guidance(&self, guidance: Option<crate::advisor::TrayGuidance>) {
        self.guidance_tx.send_if_modified(|old| {
            let changed = *old != guidance;
            *old = guidance;
            changed
        });
    }
    /// Recompute upgrade/cleanup state and consolidated tray guidance off the
    /// daemon's event loop and publish both to the tray.
    pub fn refresh_guidance(
        &self,
        config: crate::config::Config,
        config_path: Option<std::path::PathBuf>,
    ) {
        let upgrade_tx = self.upgrade_tx.clone();
        let guidance_tx = self.guidance_tx.clone();
        let cleanup_fp = self.cleanup_fp.clone();
        tokio::spawn(async move {
            refresh_guidance_async(config, config_path, upgrade_tx, guidance_tx, cleanup_fp).await;
        });
    }
    pub async fn next_language(&mut self) -> Option<&'static str> {
        self.language_rx.recv().await
    }
    pub fn update_language(&self, menu: crate::language_selection::LanguageMenu) {
        if let Some(language) = &self.language {
            *language.lock().unwrap() = menu;
        }
        if let Some(tx) = &self.tx {
            tx.send_modify(|_| {});
        }
    }
    pub fn update(&self, state: TrayState) {
        if let Some(tx) = &self.tx {
            tx.send_if_modified(|old| {
                if *old == state {
                    false
                } else {
                    *old = state;
                    true
                }
            });
        }
    }
    /// Follow the meeting: the daemon calls this wherever it writes
    /// `meeting_state`, so meetings started from the CLI or a detection
    /// prompt show here too, with no file watching.
    pub fn update_meeting(&self, state: MeetingTrayState) {
        self.meeting_tx.send_if_modified(|menu| {
            let changed = menu.state != state;
            menu.state = state;
            changed
        });
    }
    pub async fn shutdown(mut self) {
        if let Some(refresh) = self.history_refresh.take() {
            refresh.abort();
        }
        if let Some(refresh) = self.upgrade_refresh.take() {
            refresh.abort();
        }
        self.tx.take();
        if tokio::time::timeout(Duration::from_secs(2), &mut self.task)
            .await
            .is_err()
        {
            self.task.abort();
        }
    }
}
impl Drop for TrayRuntime {
    fn drop(&mut self) {
        if let Some(refresh) = self.history_refresh.take() {
            refresh.abort();
        }
        if let Some(refresh) = self.upgrade_refresh.take() {
            refresh.abort();
        }
        self.tx.take();
        self.task.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fake `omarchy-shell` that logs its arguments and prints `answer`.
    fn fake_shell(dir: &std::path::Path, answer: &str) -> std::path::PathBuf {
        let path = dir.join("omarchy-shell");
        crate::test_support::write_script(
            &path,
            &format!("#!/bin/sh\necho \"$*\" >> \"$0.log\"\necho {answer}\n"),
        );
        path
    }

    #[tokio::test]
    async fn settings_opens_the_omarchy_panel_when_it_answers_ok() {
        let dir = tempfile::tempdir().unwrap();
        let shell = fake_shell(dir.path(), "ok");
        assert!(open_settings_plugin_with(Some(shell.clone()), &["open"]).await);
        let log = std::fs::read_to_string(dir.path().join("omarchy-shell.log")).unwrap();
        assert_eq!(log.trim(), "io.voxtype.settings open");
    }

    /// An older panel takes the cloud setup only through `shell summon`,
    /// which answers `ok` when it opened the panel and `unknown` (exit 0)
    /// when the plugin is missing or disabled.
    #[tokio::test]
    async fn summon_counts_only_an_ok_answer() {
        let dir = tempfile::tempdir().unwrap();
        let shell = fake_shell(dir.path(), "ok");
        assert!(summon_panel_cloud_setup(Some(shell)).await);
        let log = std::fs::read_to_string(dir.path().join("omarchy-shell.log")).unwrap();
        assert_eq!(
            log.trim(),
            r#"shell summon io.voxtype.settings {"setup":"cloud"}"#
        );

        for answer in ["unknown", ""] {
            let dir = tempfile::tempdir().unwrap();
            let shell = fake_shell(dir.path(), answer);
            assert!(!summon_panel_cloud_setup(Some(shell)).await, "{answer:?}");
        }
        assert!(!summon_panel_cloud_setup(None).await);
    }

    #[tokio::test]
    async fn the_setup_verb_needs_an_ok_answer() {
        let dir = tempfile::tempdir().unwrap();
        let shell = fake_shell(dir.path(), "ok");
        assert!(open_settings_plugin_with(Some(shell), &["setup", "cloud"]).await);
        let log = std::fs::read_to_string(dir.path().join("omarchy-shell.log")).unwrap();
        assert_eq!(log.trim(), "io.voxtype.settings setup cloud");
    }

    #[tokio::test]
    async fn settings_falls_back_when_the_panel_is_not_loaded() {
        let dir = tempfile::tempdir().unwrap();
        let shell = fake_shell(dir.path(), "unknown");
        assert!(!open_settings_plugin_with(Some(shell), &["open"]).await);
        assert!(!open_settings_plugin_with(None, &["open"]).await);
        assert!(!open_settings_plugin_with(Some(dir.path().join("missing")), &["open"]).await);
    }

    #[test]
    fn language_context_preserves_model_identifier_underscores() {
        let mut config = crate::config::Config::default();
        config.set_model_for(
            crate::config::TranscriptionEngine::Cohere,
            "cohere-transcribe-03-2026-Q4_K_M.gguf",
        );
        let tray = VoxtypeTray {
            history: HistoryMenu::default(),
            state: TrayState::Idle,
            actions: Arc::new(|_| {}),
            language: Some(Arc::new(Mutex::new(
                crate::language_selection::LanguageMenu::for_config(&config),
            ))),
            upgrade: UpgradeMenu::default(),
            guidance: None,
            meeting: MeetingMenu::default(),
            starting: None,
            start_clicked: None,
            source: None,
            dictation: None,
        };
        let ksni::MenuItem::SubMenu(menu) = tray.language_menu() else {
            panic!("submenu missing")
        };
        let ksni::MenuItem::Standard(context) = &menu.submenu[0] else {
            panic!("context missing")
        };
        assert!(
            context.label.contains("Q4__K__M.gguf"),
            "SNI mnemonic escaping: {}",
            context.label
        );
    }

    #[test]
    fn language_submenu_is_present() {
        let tray = VoxtypeTray {
            history: HistoryMenu::default(),
            language: None,
            state: TrayState::Idle,
            actions: Arc::new(|_| {}),
            upgrade: UpgradeMenu::default(),
            guidance: None,
            meeting: MeetingMenu::default(),
            starting: None,
            start_clicked: None,
            source: None,
            dictation: None,
        };
        assert!(tray.menu().iter().any(|item| matches!(item,
            ksni::MenuItem::SubMenu(menu) if menu.label.starts_with("Language"))));
    }

    #[test]
    fn menu_offers_app_without_duplicate_recording_actions() {
        let tray = VoxtypeTray {
            history: HistoryMenu::default(),
            language: None,
            state: TrayState::Transcribing,
            actions: std::sync::Arc::new(|_| {}),
            upgrade: UpgradeMenu::default(),
            guidance: None,
            meeting: MeetingMenu::default(),
            starting: None,
            start_clicked: None,
            source: None,
            dictation: None,
        };
        let menu = tray.menu();
        let items: Vec<_> = menu
            .iter()
            .filter_map(|item| match item {
                ksni::MenuItem::Standard(item) => Some(item),
                _ => None,
            })
            .collect();
        assert!(items.iter().any(|item| item.label == "Settings..."));
        assert_eq!(
            items
                .iter()
                .filter(|item| item.label.contains("Recording"))
                .count(),
            1
        );
        assert!(
            !items
                .iter()
                .find(|item| item.label.contains("Recording"))
                .unwrap()
                .enabled
        );
        assert!(
            !tray.icon_pixmap().is_empty(),
            "no icon installation must be required"
        );
        assert_eq!(
            format!("{:?}", TrayState::from_state_name("error")),
            "Error"
        );
    }

    #[test]
    fn recording_and_transcription_have_distinct_icons() {
        let mut tray = VoxtypeTray {
            history: HistoryMenu::default(),
            language: None,
            state: TrayState::Idle,
            actions: std::sync::Arc::new(|_| {}),
            upgrade: UpgradeMenu::default(),
            guidance: None,
            meeting: MeetingMenu::default(),
            starting: None,
            start_clicked: None,
            source: None,
            dictation: None,
        };
        let idle = tray.icon_pixmap();
        tray.state = TrayState::Recording;
        let recording = tray.icon_pixmap();
        tray.state = TrayState::Transcribing;
        assert_ne!(idle[0].data, recording[0].data);
        assert_ne!(recording[0].data, tray.icon_pixmap()[0].data);
        assert_ne!(idle[0].data, tray.icon_pixmap()[0].data);
    }

    // ── model upgrade offers ──────────────────────────────────────────────────

    fn contract(offers: serde_json::Value, cleanup: serde_json::Value) -> serde_json::Value {
        serde_json::json!({
            "schema": 1,
            "current": {"engine": "parakeet", "model": "parakeet-tdt-0.6b-v3", "format": "onnx"},
            "offers": offers,
            "removal_notice": null,
            "cleanup": cleanup,
        })
    }

    fn both_offers() -> serde_json::Value {
        // The format offer first on purpose: the recommended one must lead.
        serde_json::json!([
            {"id": "format-gguf", "kind": "format", "engine": "parakeet",
             "model": "parakeet-tdt-0.6b-v3-Q8_0.gguf",
             "title": "Your model format has been updated", "detail": "",
             "download_bytes": 739508576, "recommended": false, "declined": false},
            {"id": "parakeet-ultra", "kind": "model", "engine": "parakeet",
             "model": "parakeet-ultra-Q8_0.gguf", "title": "Parakeet Ultra is now available",
             "detail": "", "download_bytes": 740363168, "recommended": true, "declined": false}
        ])
    }

    fn tray_with(upgrade: UpgradeMenu, log: Arc<Mutex<Vec<TrayAction>>>) -> VoxtypeTray {
        let guidance = upgrade.to_guidance();
        tray_with_guidance(guidance, upgrade, log)
    }

    fn tray_with_guidance(
        guidance: Option<crate::advisor::TrayGuidance>,
        upgrade: UpgradeMenu,
        log: Arc<Mutex<Vec<TrayAction>>>,
    ) -> VoxtypeTray {
        VoxtypeTray {
            history: HistoryMenu::default(),
            language: None,
            state: TrayState::Idle,
            actions: Arc::new(move |action| log.lock().unwrap().push(action)),
            upgrade,
            guidance,
            meeting: MeetingMenu::default(),
            starting: None,
            start_clicked: None,
            source: None,
            dictation: None,
        }
    }

    fn standard_items(tray: &VoxtypeTray) -> Vec<StandardItem<VoxtypeTray>> {
        tray.menu()
            .into_iter()
            .filter_map(|item| match item {
                ksni::MenuItem::Standard(item) => Some(item),
                _ => None,
            })
            .collect()
    }

    fn submenus(tray: &VoxtypeTray) -> Vec<SubMenu<VoxtypeTray>> {
        tray.menu()
            .into_iter()
            .filter_map(|item| match item {
                ksni::MenuItem::SubMenu(item) => Some(item),
                _ => None,
            })
            .collect()
    }

    fn submenu_standard_items(sub: &SubMenu<VoxtypeTray>) -> Vec<&StandardItem<VoxtypeTray>> {
        sub.submenu
            .iter()
            .filter_map(|item| match item {
                ksni::MenuItem::Standard(item) => Some(item),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn upgrade_menu_reads_contract_recommended_first() {
        let menu = UpgradeMenu::from_status_value(&contract(
            both_offers(),
            serde_json::json!({"model": "parakeet-tdt-0.6b-v3", "bytes": 2600000000u64}),
        ));
        assert_eq!(
            menu.offers,
            vec![
                "Parakeet Ultra is now available".to_string(),
                "Your model format has been updated".to_string()
            ]
        );
        assert!(menu.cleanup);
        assert!(menu.has_offers());
    }

    #[test]
    fn upgrade_menu_is_empty_for_null_or_nothing_to_offer() {
        assert_eq!(
            UpgradeMenu::from_status_value(&serde_json::Value::Null),
            UpgradeMenu::default()
        );
        let none = UpgradeMenu::from_status_value(&contract(
            serde_json::json!([]),
            serde_json::Value::Null,
        ));
        assert!(!none.has_offers());
        assert!(!none.cleanup);
        // An offer without an id is not something the CLI could accept.
        let malformed = UpgradeMenu::from_status_value(&contract(
            serde_json::json!([{"title": "no id"}]),
            serde_json::Value::Null,
        ));
        assert!(!malformed.has_offers());
    }

    #[test]
    fn declined_offers_are_filtered_out_and_clear_badge_and_menu() {
        let mut offers = both_offers();
        // Declining one leaves only the non-declined offer.
        offers.as_array_mut().unwrap()[0]["declined"] = serde_json::json!(true);
        let partial =
            UpgradeMenu::from_status_value(&contract(offers.clone(), serde_json::Value::Null));
        assert_eq!(partial.offers, vec!["Parakeet Ultra is now available"]);

        // Declining all offers clears offers, menu entry, tooltip suffix, and badge dot.
        for offer in offers.as_array_mut().unwrap() {
            offer["declined"] = serde_json::json!(true);
        }
        let all_declined =
            UpgradeMenu::from_status_value(&contract(offers, serde_json::Value::Null));
        assert!(!all_declined.has_offers());
        assert!(all_declined.to_guidance().is_none());

        let plain = tray_with(UpgradeMenu::default(), Arc::default());
        let declined_tray = tray_with(all_declined, Arc::default());
        assert!(!declined_tray.badged());
        assert_eq!(
            plain.icon_pixmap()[0].data,
            declined_tray.icon_pixmap()[0].data
        );
        assert!(!declined_tray.tool_tip().title.contains("model update"));
        assert!(!submenus(&declined_tray)
            .iter()
            .any(|s| s.label.starts_with("Model update")));
    }

    #[test]
    fn menu_has_no_upgrade_entries_without_offers() {
        let tray = tray_with(UpgradeMenu::default(), Arc::default());
        let labels: Vec<_> = submenus(&tray).into_iter().map(|i| i.label).collect();
        assert!(!labels.iter().any(|l| l.starts_with("Model update")));
        assert!(!labels.iter().any(|l| l == "Remove old model files"));
        assert!(!tray.tool_tip().title.contains("model update"));
    }

    #[test]
    fn offer_entry_opens_model_upgrade_and_supports_dismiss() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut tray = tray_with(
            UpgradeMenu {
                offers: vec!["Parakeet Ultra is now available".into()],
                cleanup: false,
            },
            log.clone(),
        );
        let subs = submenus(&tray);
        let entry = subs
            .iter()
            .find(|s| s.label == "Model update available...")
            .expect("guidance submenu");
        assert!(entry.enabled);
        assert!(!subs.iter().any(|s| s.label == "Remove old model files"));
        let children = submenu_standard_items(entry);
        assert_eq!(children.len(), 2);
        assert_eq!(children[0].label, "Review model update...");
        assert_eq!(children[1].label, "Dismiss reminder");
        (children[0].activate)(&mut tray);
        (children[1].activate)(&mut tray);
        assert_eq!(
            *log.lock().unwrap(),
            vec![TrayAction::OpenModelUpgrade, TrayAction::DismissGuidance]
        );
        // Directly under Settings, above the language submenu.
        let menu = tray.menu();
        let settings_pos = menu.iter().position(
            |item| matches!(item, ksni::MenuItem::Standard(i) if i.label == "Settings..."),
        );
        let guidance_pos = menu.iter().position(
            |item| matches!(item, ksni::MenuItem::SubMenu(s) if s.label == "Model update available..."),
        );
        assert_eq!(guidance_pos, settings_pos.map(|p| p + 1));
        let tip = tray.tool_tip();
        assert!(tip.title.contains("model update available"));
        assert!(tip.description.contains("Parakeet Ultra is now available"));
    }

    #[test]
    fn cleanup_entry_runs_cleanup_or_dismisses_even_without_offers() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut tray = tray_with(
            UpgradeMenu {
                offers: vec![],
                cleanup: true,
            },
            log.clone(),
        );
        let subs = submenus(&tray);
        assert!(!subs.iter().any(|s| s.label.starts_with("Model update")));
        let cleanup = subs
            .iter()
            .find(|s| s.label == "Remove old model files")
            .expect("cleanup submenu");
        let children = submenu_standard_items(cleanup);
        assert_eq!(children.len(), 2);
        (children[0].activate)(&mut tray);
        (children[1].activate)(&mut tray);
        assert_eq!(
            *log.lock().unwrap(),
            vec![TrayAction::CleanupOldModels, TrayAction::DismissCleanup]
        );
    }

    #[test]
    fn offer_badges_only_the_idle_icon() {
        let plain = tray_with(UpgradeMenu::default(), Arc::default());
        let mut offered = tray_with(
            UpgradeMenu {
                offers: vec!["x".into()],
                cleanup: false,
            },
            Arc::default(),
        );
        assert_ne!(plain.icon_pixmap()[0].data, offered.icon_pixmap()[0].data);
        // Recording keeps its own icon unmarked: that state matters more.
        offered.state = TrayState::Recording;
        let mut recording = tray_with(UpgradeMenu::default(), Arc::default());
        recording.state = TrayState::Recording;
        assert_eq!(
            offered.icon_pixmap()[0].data,
            recording.icon_pixmap()[0].data
        );
        // A badge, not a status change: hosts would otherwise flash the icon.
        assert!(matches!(offered.status(), Status::NeedsAttention));
        offered.state = TrayState::Idle;
        assert!(matches!(offered.status(), Status::Active));
    }

    #[test]
    fn terminal_argv_matches_configure_launcher_shapes() {
        let program = vec![
            "sh".to_string(),
            "-c".into(),
            "x".into(),
            "/bin/voxtype".into(),
        ];
        let argv = |t: &str| terminal_argv(t, &program);
        assert_eq!(
            argv("ghostty")[..3],
            ["ghostty", "--class=voxtype", "-e"].map(String::from)
        );
        assert_eq!(
            argv("/usr/bin/foot")[..3],
            ["/usr/bin/foot", "--app-id", "voxtype"].map(String::from)
        );
        assert_eq!(
            argv("kitty")[1..3],
            ["--class", "voxtype"].map(String::from)
        );
        assert_eq!(
            argv("wezterm")[1..5],
            ["start", "--class", "voxtype", "--"].map(String::from)
        );
        assert_eq!(argv("gnome-terminal")[1], "--");
        assert_eq!(argv("xfce4-terminal")[1], "-x");
        assert_eq!(argv("some-term")[1], "-e");
        for t in [
            "ghostty",
            "alacritty",
            "kitty",
            "foot",
            "wezterm",
            "xterm",
            "konsole",
        ] {
            assert!(
                argv(t).ends_with(&program),
                "{t} must pass the program as argv"
            );
        }
    }

    #[test]
    fn migrate_program_passes_binary_as_argument_not_script() {
        let bin = std::path::Path::new("/opt/odd path/vox'type");
        let program = migrate_program(bin);
        assert_eq!(program[..2], ["sh", "-c"].map(String::from));
        assert!(program[2].starts_with("\"$0\" setup migrate;"));
        assert!(!program[2].contains("odd path"));
        assert_eq!(program[3], "/opt/odd path/vox'type");
    }

    // ── TrayState::from_state_name ────────────────────────────────────────────

    #[test]
    fn from_str_idle() {
        assert_eq!(TrayState::from_state_name("idle"), TrayState::Idle);
    }

    #[test]
    fn from_str_recording() {
        assert_eq!(
            TrayState::from_state_name("recording"),
            TrayState::Recording
        );
    }

    #[test]
    fn from_str_transcribing() {
        assert_eq!(
            TrayState::from_state_name("transcribing"),
            TrayState::Transcribing
        );
    }

    #[test]
    fn from_str_unknown_is_idle() {
        // Unknown state names default to Idle (not Stopped) so the tray does
        // not falsely report "Daemon not running" if a new state is added.
        assert_eq!(TrayState::from_state_name("whatever"), TrayState::Idle);
        assert_eq!(TrayState::from_state_name(""), TrayState::Idle);
    }

    #[test]
    fn from_str_stopped_is_explicit() {
        assert_eq!(TrayState::from_state_name("stopped"), TrayState::Stopped);
    }

    #[test]
    fn from_str_case_insensitive() {
        assert_eq!(TrayState::from_state_name("IDLE"), TrayState::Idle);
        assert_eq!(
            TrayState::from_state_name("Recording"),
            TrayState::Recording
        );
        assert_eq!(
            TrayState::from_state_name("TRANSCRIBING"),
            TrayState::Transcribing
        );
    }

    #[test]
    fn from_str_trims_whitespace() {
        assert_eq!(TrayState::from_state_name("  idle  "), TrayState::Idle);
        assert_eq!(
            TrayState::from_state_name("recording\n"),
            TrayState::Recording
        );
    }

    // ── icon names ────────────────────────────────────────────────────────────

    #[test]
    fn idle_pixmap_is_not_shadowed_by_missing_theme() {
        use ksni::Tray;
        // Must match the filename stem written by setup::icons::install().
        let t = VoxtypeTray {
            history: HistoryMenu::default(),
            language: None,
            state: TrayState::Idle,
            actions: std::sync::Arc::new(|_| {}),
            upgrade: UpgradeMenu::default(),
            guidance: None,
            meeting: MeetingMenu::default(),
            starting: None,
            start_clicked: None,
            source: None,
            dictation: None,
        };
        assert!(t.icon_name().is_empty());
    }

    #[test]
    fn attention_pixmap_is_not_shadowed_by_missing_theme() {
        use ksni::Tray;
        let t = VoxtypeTray {
            history: HistoryMenu::default(),
            language: None,
            state: TrayState::Idle,
            actions: std::sync::Arc::new(|_| {}),
            upgrade: UpgradeMenu::default(),
            guidance: None,
            meeting: MeetingMenu::default(),
            starting: None,
            start_clicked: None,
            source: None,
            dictation: None,
        };
        assert!(t.attention_icon_name().is_empty());
    }

    // ── sni_status ────────────────────────────────────────────────────────────

    #[test]
    fn sni_status_recording_is_needs_attention() {
        assert!(matches!(
            TrayState::Recording.sni_status(),
            Status::NeedsAttention
        ));
    }

    #[test]
    fn sni_status_stopped_is_passive() {
        assert!(matches!(TrayState::Stopped.sni_status(), Status::Passive));
    }

    #[test]
    fn sni_status_idle_and_transcribing_are_active() {
        assert!(matches!(TrayState::Idle.sni_status(), Status::Active));
        assert!(matches!(
            TrayState::Transcribing.sni_status(),
            Status::Active
        ));
    }

    // ── tooltip_body ──────────────────────────────────────────────────────────

    #[test]
    fn tooltip_body_non_empty_for_all_states() {
        for state in [
            TrayState::Idle,
            TrayState::Recording,
            TrayState::Transcribing,
            TrayState::Stopped,
        ] {
            assert!(
                !state.tooltip_body().is_empty(),
                "{:?} tooltip was empty",
                state
            );
        }
    }

    // ── meeting entries ───────────────────────────────────────────────────────

    fn meeting_tray(
        state: TrayState,
        meeting: MeetingMenu,
        log: Arc<Mutex<Vec<TrayAction>>>,
    ) -> VoxtypeTray {
        VoxtypeTray {
            history: HistoryMenu::default(),
            language: None,
            state,
            actions: Arc::new(move |action| log.lock().unwrap().push(action)),
            upgrade: UpgradeMenu::default(),
            guidance: None,
            meeting,
            starting: None,
            start_clicked: None,
            source: None,
            dictation: None,
        }
    }

    fn on(state: MeetingTrayState) -> MeetingMenu {
        MeetingMenu {
            enabled: true,
            state,
            ..Default::default()
        }
    }

    /// Every standard menu item, including items inside submenus, for tests
    /// that inspect or activate actions regardless of submenu nesting.
    fn all_standard_items(tray: &VoxtypeTray) -> Vec<ksni::menu::StandardItem<VoxtypeTray>> {
        let mut out = Vec::new();
        for item in tray.menu() {
            match item {
                ksni::MenuItem::Standard(i) => out.push(i),
                ksni::MenuItem::SubMenu(s) => {
                    for child in s.submenu {
                        if let ksni::MenuItem::Standard(i) = child {
                            out.push(i);
                        }
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// The meeting entries as `(label, enabled)` across top-level and the
    /// compact `Meetings` submenu.
    fn meeting_entries(tray: &VoxtypeTray) -> Vec<(String, bool)> {
        all_standard_items(tray)
            .into_iter()
            .filter(|i| {
                i.label.contains("Meeting")
                    && !i.label.starts_with("Voxtype:")
                    && i.label != "Meetings..."
            })
            .map(|i| (i.label, i.enabled))
            .collect()
    }

    fn click(tray: &mut VoxtypeTray, label: &str) {
        let item = all_standard_items(tray)
            .into_iter()
            .find(|i| i.label == label)
            .unwrap_or_else(|| panic!("no menu item {label}"));
        (item.activate)(tray);
    }

    fn entries(list: &[(&str, bool)]) -> Vec<(String, bool)> {
        list.iter().map(|(l, e)| (l.to_string(), *e)).collect()
    }

    #[test]
    fn meeting_entries_follow_the_meeting_state() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let cases = [
            (MeetingTrayState::Idle, vec![("Start Meeting", true)]),
            (
                MeetingTrayState::Recording,
                vec![("Stop Meeting", true), ("Pause Meeting", true)],
            ),
            (
                MeetingTrayState::Paused,
                vec![("Stop Meeting", true), ("Resume Meeting", true)],
            ),
            (
                MeetingTrayState::Finalizing,
                vec![("Finishing Meeting...", false)],
            ),
        ];
        for (state, expected) in cases {
            let tray = meeting_tray(TrayState::Idle, on(state), log.clone());
            assert_eq!(meeting_entries(&tray), entries(&expected), "{state:?}");
        }
    }

    #[test]
    fn meeting_mode_off_shows_a_greyed_start_with_a_hint() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut tray = meeting_tray(TrayState::Idle, MeetingMenu::default(), log.clone());
        assert_eq!(
            meeting_entries(&tray),
            entries(&[("Start Meeting (meeting mode is off)", false)])
        );
        click(&mut tray, "Start Meeting (meeting mode is off)");
        assert!(log.lock().unwrap().is_empty());
    }

    #[test]
    fn meeting_entries_sit_compactly_under_meetings_when_idle_and_top_level_when_active() {
        let idle = meeting_tray(
            TrayState::Idle,
            on(MeetingTrayState::Idle),
            Arc::new(Mutex::new(Vec::new())),
        );
        assert!(
            submenus(&idle).iter().any(|s| s.label == "Meetings"),
            "idle meeting controls live in one compact Meetings submenu"
        );
        let active = meeting_tray(
            TrayState::Idle,
            on(MeetingTrayState::Recording),
            Arc::new(Mutex::new(Vec::new())),
        );
        let labels: Vec<String> = standard_items(&active)
            .into_iter()
            .map(|i| i.label)
            .collect();
        assert!(labels.iter().any(|l| l == "Stop Meeting"));
        assert!(labels.iter().any(|l| l == "Pause Meeting"));
    }

    #[test]
    fn dictation_in_progress_greys_out_start_meeting_only() {
        let log = Arc::new(Mutex::new(Vec::new()));
        for state in [
            TrayState::Recording,
            TrayState::Transcribing,
            TrayState::Stopped,
        ] {
            let mut tray = meeting_tray(state, on(MeetingTrayState::Idle), log.clone());
            assert_eq!(
                meeting_entries(&tray),
                entries(&[("Start Meeting", false)]),
                "{state:?}"
            );
            click(&mut tray, "Start Meeting");
        }
        assert!(log.lock().unwrap().is_empty());
        // A meeting already running can always be stopped.
        let tray = meeting_tray(
            TrayState::Recording,
            on(MeetingTrayState::Recording),
            log.clone(),
        );
        assert_eq!(
            meeting_entries(&tray),
            entries(&[("Stop Meeting", true), ("Pause Meeting", true)])
        );
        // The dictation entry is untouched by a meeting.
        let tray = meeting_tray(TrayState::Idle, on(MeetingTrayState::Recording), log);
        assert!(standard_items(&tray)
            .iter()
            .any(|i| i.label == "Start Recording" && i.enabled));
    }

    #[test]
    fn meeting_clicks_send_the_matching_action() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut tray = meeting_tray(TrayState::Idle, on(MeetingTrayState::Idle), log.clone());
        click(&mut tray, "Start Meeting");
        tray.meeting = on(MeetingTrayState::Recording);
        click(&mut tray, "Pause Meeting");
        tray.meeting = on(MeetingTrayState::Paused);
        click(&mut tray, "Resume Meeting");
        click(&mut tray, "Stop Meeting");
        tray.meeting = on(MeetingTrayState::Finalizing);
        click(&mut tray, "Finishing Meeting...");
        assert_eq!(
            *log.lock().unwrap(),
            vec![
                TrayAction::StartMeeting,
                TrayAction::PauseMeeting,
                TrayAction::ResumeMeeting,
                TrayAction::StopMeeting,
            ]
        );
    }

    #[test]
    fn a_stale_menu_click_is_dropped() {
        // The menu was built while recording; the meeting stopped before the click.
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut tray = meeting_tray(
            TrayState::Idle,
            on(MeetingTrayState::Recording),
            log.clone(),
        );
        let stop = standard_items(&tray)
            .into_iter()
            .find(|i| i.label == "Pause Meeting")
            .unwrap();
        tray.meeting = on(MeetingTrayState::Finalizing);
        (stop.activate)(&mut tray);
        assert!(log.lock().unwrap().is_empty());
    }

    #[test]
    fn meeting_state_names_match_the_daemon_file() {
        for (name, state) in [
            ("idle", MeetingTrayState::Idle),
            ("recording", MeetingTrayState::Recording),
            ("paused", MeetingTrayState::Paused),
            ("finalizing\n", MeetingTrayState::Finalizing),
            ("", MeetingTrayState::Idle),
            ("bogus", MeetingTrayState::Idle),
        ] {
            assert_eq!(MeetingTrayState::from_state_name(name), state, "{name:?}");
        }
    }

    #[test]
    fn meeting_actions_run_the_meeting_subcommands() {
        assert_eq!(
            TrayAction::StartMeeting.cli_args(),
            Some(&["meeting", "start"][..])
        );
        assert_eq!(
            TrayAction::StopMeeting.cli_args(),
            Some(&["meeting", "stop"][..])
        );
        assert_eq!(
            TrayAction::PauseMeeting.cli_args(),
            Some(&["meeting", "pause"][..])
        );
        assert_eq!(
            TrayAction::ResumeMeeting.cli_args(),
            Some(&["meeting", "resume"][..])
        );
        assert_eq!(
            TrayAction::ToggleRecording.cli_args(),
            Some(&["record", "toggle"][..])
        );
        assert_eq!(
            TrayAction::Cancel.cli_args(),
            Some(&["record", "cancel"][..])
        );
        assert_eq!(TrayAction::OpenSettings.cli_args(), None);
        assert_eq!(
            TrayAction::OpenMeetings.cli_args(),
            Some(&["meeting", "view"][..])
        );
    }

    #[test]
    fn meetings_entry_opens_the_meeting_view_when_meetings_are_on() {
        let log = Arc::new(Mutex::new(Vec::new()));
        for state in [MeetingTrayState::Idle, MeetingTrayState::Recording] {
            let mut tray = meeting_tray(TrayState::Idle, on(state), log.clone());
            assert!(
                all_standard_items(&tray)
                    .iter()
                    .any(|i| i.label == "Meetings..."),
                "Meetings... must be reachable in {state:?}"
            );
            click(&mut tray, "Meetings...");
        }
        assert_eq!(
            *log.lock().unwrap(),
            vec![TrayAction::OpenMeetings, TrayAction::OpenMeetings]
        );
        for menu in [off(true, false), off(false, false), off(false, true)] {
            let tray = meeting_tray(TrayState::Idle, menu, log.clone());
            assert!(
                all_standard_items(&tray)
                    .iter()
                    .all(|i| i.label != "Meetings..."),
                "no Meetings... while meeting mode is off"
            );
        }
    }

    #[tokio::test]
    async fn meetings_asks_the_omarchy_panel_for_its_meeting_view() {
        let dir = tempfile::tempdir().unwrap();
        let shell = fake_shell(dir.path(), "ok");
        assert!(open_settings_plugin_with(Some(shell), &["meetings"]).await);
        let log = std::fs::read_to_string(dir.path().join("omarchy-shell.log")).unwrap();
        assert_eq!(log.trim(), "io.voxtype.settings meetings");
    }

    #[tokio::test]
    async fn meeting_actions_reach_the_cli() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("calls");
        let bin = dir.path().join("voxtype");
        crate::test_support::write_script(
            &bin,
            &format!("#!/bin/sh\necho \"$*\" >> '{}'\n", out.display()),
        );
        for action in [TrayAction::StartMeeting, TrayAction::StopMeeting] {
            assert!(cli_command(&bin, action).status().await.unwrap().success());
        }
        assert_eq!(
            std::fs::read_to_string(&out).unwrap(),
            "meeting start\nmeeting stop\n"
        );
    }

    // ── status text ───────────────────────────────────────────────────────────

    #[test]
    fn status_text_for_every_dictation_and_meeting_state() {
        use MeetingTrayState as M;
        use TrayState as D;
        let log = Arc::new(Mutex::new(Vec::new()));
        let meeting_text = |m: M| match m {
            M::Idle => "Ready",
            M::Starting => "Starting meeting...",
            M::Recording => "Meeting in progress",
            M::Paused => "Meeting paused",
            M::Finalizing => "Finishing meeting...",
        };
        for d in [D::Idle, D::Recording, D::Transcribing, D::Error, D::Stopped] {
            for m in [M::Idle, M::Starting, M::Recording, M::Paused, M::Finalizing] {
                let mut tray = meeting_tray(d, on(M::Idle), log.clone());
                if m == M::Starting {
                    tray.starting = Some(std::time::Instant::now());
                } else {
                    tray.meeting = on(m);
                }
                assert_eq!(tray.meeting_state(), m);
                // Dictation wins unless it is idle; only "Ready" gives way.
                let want = if d == D::Idle {
                    meeting_text(m)
                } else {
                    d.tooltip_body()
                };
                assert_eq!(tray.status_text(), want, "{d:?} + {m:?}");
                assert_eq!(tray.tool_tip().title, format!("Voxtype: {want}"));
                assert_eq!(tray.tool_tip().description, want);
                let header = standard_items(&tray).remove(0).label;
                assert_eq!(header, format!("Voxtype: {want}"), "{d:?} + {m:?}");
            }
        }
    }

    fn dictation(
        source: &str,
        engine: &str,
        fell_back: bool,
    ) -> crate::status_json::DictationStatus {
        crate::status_json::DictationStatus {
            source: source.into(),
            engine: engine.into(),
            model: String::new(),
            local_engine: Some("parakeet".into()),
            cloud_engine: (source == "cloud" && !fell_back).then(|| engine.into()),
            fell_back,
            needs_choice: false,
            ready: true,
            problem: None,
            live: true,
            local: None,
            cloud: None,
        }
    }

    #[test]
    fn dictate_with_radio_group_switches_ready_sides_and_opens_settings_when_unready() {
        assert_eq!(
            TrayAction::SelectDictationSource("cloud").cli_args(),
            Some(&["config", "set", "dictation.source", "cloud"][..])
        );
        assert_eq!(
            TrayAction::SelectDictationSource("local").cli_args(),
            Some(&["config", "set", "dictation.source", "local"][..])
        );

        let recorded = Arc::new(Mutex::new(Vec::new()));
        let mut tray = tray_with(UpgradeMenu::default(), Arc::clone(&recorded));
        let mut d = dictation("local", "parakeet", false);
        d.local = Some(crate::status_json::SideStatus {
            label: "Parakeet".into(),
            ready: true,
            problem: None,
        });
        d.cloud = Some(crate::status_json::SideStatus {
            label: "ElevenLabs".into(),
            ready: false,
            problem: Some("Needs a key".into()),
        });
        tray.dictation = Some(d);

        let items = tray.menu();
        let sub = items
            .into_iter()
            .find_map(|item| match item {
                ksni::MenuItem::SubMenu(s) if s.label == "Dictate with" => Some(s),
                _ => None,
            })
            .expect("Dictate with submenu present");
        let group = match sub.submenu.into_iter().next().unwrap() {
            ksni::MenuItem::RadioGroup(g) => g,
            _ => panic!("expected RadioGroup"),
        };
        assert_eq!(group.selected, 0);
        assert_eq!(group.options[0].label, "Local (Parakeet)");
        assert_eq!(group.options[1].label, "Cloud (ElevenLabs: Needs a key)");

        // Clicking ready Local writes dictation.source=local; clicking unready Cloud opens Settings.
        (group.select)(&mut tray, 0);
        (group.select)(&mut tray, 1);
        assert_eq!(
            *recorded.lock().unwrap(),
            vec![
                TrayAction::SelectDictationSource("local"),
                TrayAction::OpenSettings
            ]
        );
    }

    #[test]
    fn the_cloud_source_is_named_and_local_stays_ready() {
        // Local: plain "Ready", as before.
        assert_eq!(
            cloud_source_label(&dictation("local", "parakeet", false), None),
            None
        );
        // Cloud: the engine's display name.
        assert_eq!(
            cloud_source_label(&dictation("cloud", "soniox", false), None).as_deref(),
            Some("Soniox Cloud")
        );
        // Cloud with nothing set up dictates locally, so no cloud label.
        assert_eq!(
            cloud_source_label(&dictation("cloud", "whisper", true), None),
            None
        );
        // Remote Whisper: the preset name, else "Remote".
        let remote = dictation("cloud", "remote", false);
        assert_eq!(
            cloud_source_label(&remote, None).as_deref(),
            Some("Remote Cloud")
        );
        assert_eq!(
            cloud_source_label(&remote, Some("groq")).as_deref(),
            Some("Groq Cloud")
        );
        assert_eq!(
            cloud_source_label(&remote, Some("openai")).as_deref(),
            Some("OpenAI Cloud")
        );
    }

    #[test]
    fn idle_text_carries_the_cloud_source_and_other_states_do_not() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut tray = meeting_tray(TrayState::Idle, MeetingMenu::default(), log.clone());
        tray.source = dictation("cloud", "soniox", false).idle_note(None);
        assert_eq!(tray.status_text(), "Ready (Soniox Cloud)");
        assert_eq!(tray.tool_tip().title, "Voxtype: Ready (Soniox Cloud)");
        assert_eq!(
            standard_items(&tray).remove(0).label,
            "Voxtype: Ready (Soniox Cloud)"
        );
        tray.state = TrayState::Recording;
        assert_eq!(tray.status_text(), "Recording...");
        tray.state = TrayState::Idle;
        tray.meeting = on(MeetingTrayState::Recording);
        assert_eq!(tray.status_text(), "Meeting in progress");

        let mut local = meeting_tray(TrayState::Idle, MeetingMenu::default(), log);
        local.source = dictation("local", "parakeet", false).idle_note(None);
        assert_eq!(local.status_text(), "Ready");
    }

    /// A source that cannot run says so instead of "Ready", and never
    /// pretends to be the other source.
    #[test]
    fn a_source_that_cannot_run_reads_not_ready() {
        let not_ready = |source: &str, engine: &str, problem: &str| {
            let mut status = dictation(source, engine, false);
            status.ready = false;
            status.problem = Some(problem.into());
            status.idle_note(None)
        };
        assert_eq!(
            not_ready("cloud", "soniox", "no API key")
                .map(|n| n.tray_text())
                .as_deref(),
            Some("Not ready (Soniox Cloud: no API key)")
        );
        assert_eq!(
            not_ready("local", "parakeet", "model not downloaded")
                .map(|n| n.tray_text())
                .as_deref(),
            Some("Not ready (model not downloaded)")
        );
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut tray = meeting_tray(TrayState::Idle, MeetingMenu::default(), log);
        tray.source = not_ready("cloud", "soniox", "no API key");
        assert_eq!(
            tray.tool_tip().title,
            "Voxtype: Not ready (Soniox Cloud: no API key)"
        );
        // The startup failure the missing key causes shows the same reason.
        tray.state = TrayState::Error;
        assert_eq!(tray.status_text(), "Not ready (Soniox Cloud: no API key)");
        tray.state = TrayState::Recording;
        assert_eq!(tray.status_text(), "Recording...");
    }

    /// The daemon's update reaches the tray's label, and only a change
    /// sends anything.
    #[tokio::test]
    async fn a_flip_updates_the_label() {
        let runtime = TrayRuntime {
            tx: None,
            task: tokio::spawn(async {}),
            language: None,
            language_rx: mpsc::unbounded_channel().1,
            upgrade_tx: mpsc::unbounded_channel().0,
            guidance_tx: watch::channel(None).0,
            cleanup_fp: Arc::new(Mutex::new(None)),
            upgrade_refresh: None,
            meeting_tx: watch::channel(MeetingMenu::default()).0,
            history_tx: watch::channel(HistoryMenu::default()).0,
            history_refresh: None,
            source_tx: watch::channel(None).0,
        };
        let mut rx = runtime.source_tx.subscribe();
        runtime.update_dictation(&dictation("cloud", "soniox", false), None);
        assert!(rx.has_changed().unwrap());
        assert_eq!(
            rx.borrow_and_update()
                .as_ref()
                .map(|n| n.tray_text())
                .as_deref(),
            Some("Ready (Soniox Cloud)")
        );
        runtime.update_dictation(&dictation("cloud", "soniox", false), None);
        assert!(!rx.has_changed().unwrap());
        runtime.update_dictation(&dictation("local", "parakeet", false), None);
        assert_eq!(*rx.borrow_and_update(), None);
    }

    #[test]
    fn meeting_mode_off_keeps_ready() {
        let tray = meeting_tray(
            TrayState::Idle,
            MeetingMenu::default(),
            Arc::new(Mutex::new(Vec::new())),
        );
        assert_eq!(tray.status_text(), "Ready");
    }

    #[test]
    fn start_click_shows_starting_until_the_daemon_reports() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut tray = meeting_tray(TrayState::Idle, on(MeetingTrayState::Idle), log.clone());
        let (tx, mut rx) = mpsc::unbounded_channel();
        tray.start_clicked = Some(tx);
        click(&mut tray, "Start Meeting");
        assert_eq!(*log.lock().unwrap(), vec![TrayAction::StartMeeting]);
        assert!(rx.try_recv().is_ok(), "the tray task arms the timeout");
        assert_eq!(
            meeting_entries(&tray),
            entries(&[("Starting Meeting...", false)])
        );
        assert_eq!(tray.status_text(), "Starting meeting...");
        // A second click on the stale menu does nothing.
        click(&mut tray, "Starting Meeting...");
        assert_eq!(log.lock().unwrap().len(), 1);
        // The daemon reports the meeting: Starting is settled.
        tray.set_meeting(on(MeetingTrayState::Recording));
        assert_eq!(tray.starting, None);
        assert_eq!(tray.status_text(), "Meeting in progress");
        assert_eq!(
            meeting_entries(&tray),
            entries(&[("Stop Meeting", true), ("Pause Meeting", true)])
        );
    }

    #[test]
    fn an_unconfirmed_start_expires() {
        let mut tray = meeting_tray(
            TrayState::Idle,
            on(MeetingTrayState::Idle),
            Arc::new(Mutex::new(Vec::new())),
        );
        tray.starting = Some(std::time::Instant::now());
        tray.expire_start();
        assert_eq!(
            tray.meeting_state(),
            MeetingTrayState::Starting,
            "too early"
        );
        tray.starting = Some(std::time::Instant::now() - MEETING_START_TIMEOUT);
        tray.expire_start();
        assert_eq!(tray.meeting_state(), MeetingTrayState::Idle);
        assert_eq!(tray.status_text(), "Ready");
        assert_eq!(meeting_entries(&tray), entries(&[("Start Meeting", true)]));
    }

    // ── meeting mode offer ────────────────────────────────────────────────────

    fn off(offer: bool, restart_pending: bool) -> MeetingMenu {
        MeetingMenu {
            enabled: false,
            offer,
            restart_pending,
            ..Default::default()
        }
    }

    #[test]
    fn meeting_mode_off_offers_to_turn_it_on() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut tray = meeting_tray(TrayState::Idle, off(true, false), log.clone());
        assert_eq!(
            meeting_entries(&tray),
            Vec::<(String, bool)>::new(),
            "no Start Meeting while the offer shows"
        );
        let labels: Vec<_> = standard_items(&tray).into_iter().map(|i| i.label).collect();
        assert!(labels.iter().any(|l| l == "Turn on meetings..."));
        click(&mut tray, "Turn on meetings...");
        assert_eq!(*log.lock().unwrap(), vec![TrayAction::EnableMeetings]);
    }

    #[test]
    fn declined_offer_falls_back_to_the_greyed_hint() {
        let tray = meeting_tray(
            TrayState::Idle,
            off(false, false),
            Arc::new(Mutex::new(Vec::new())),
        );
        assert_eq!(
            meeting_entries(&tray),
            entries(&[("Start Meeting (meeting mode is off)", false)])
        );
        assert!(!standard_items(&tray)
            .iter()
            .any(|i| i.label == "Turn on meetings..."));
    }

    #[test]
    fn turned_on_without_a_restart_says_so() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut tray = meeting_tray(TrayState::Idle, off(false, true), log.clone());
        assert_eq!(
            meeting_entries(&tray),
            entries(&[("Start Meeting (restart Voxtype first)", false)])
        );
        click(&mut tray, "Start Meeting (restart Voxtype first)");
        assert!(log.lock().unwrap().is_empty());
    }

    #[test]
    fn a_stale_turn_on_click_after_enabling_is_dropped() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut tray = meeting_tray(TrayState::Idle, off(true, false), log.clone());
        let item = standard_items(&tray)
            .into_iter()
            .find(|i| i.label == "Turn on meetings...")
            .unwrap();
        tray.meeting.offer = false;
        (item.activate)(&mut tray);
        assert!(log.lock().unwrap().is_empty());
    }

    #[test]
    fn meeting_mode_on_never_shows_the_offer() {
        let mut menu = on(MeetingTrayState::Idle);
        menu.offer = true;
        let tray = meeting_tray(TrayState::Idle, menu, Arc::new(Mutex::new(Vec::new())));
        assert!(!standard_items(&tray)
            .iter()
            .any(|i| i.label == "Turn on meetings..."));
        assert_eq!(meeting_entries(&tray), entries(&[("Start Meeting", true)]));
    }

    #[test]
    fn history_off_offers_an_enable_action_without_opening_settings() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut tray = tray_with(UpgradeMenu::default(), log.clone());
        assert!(standard_items(&tray)
            .iter()
            .any(|i| i.label == "Enable History"));
        click(&mut tray, "Enable History");
        let actions: Vec<String> = log
            .lock()
            .unwrap()
            .iter()
            .map(|a| format!("{a:?}"))
            .collect();
        assert_eq!(actions, vec!["EnableHistory"]);
    }

    #[test]
    fn history_on_exposes_recovery_and_a_clear_paused_state() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut tray = tray_with(UpgradeMenu::default(), log.clone());
        tray.history = HistoryMenu {
            enabled: true,
            paused: false,
        };
        assert!(!standard_items(&tray)
            .iter()
            .any(|i| i.label == "Enable History"));
        assert!(submenus(&tray).iter().any(|s| s.label == "History"));
        click(&mut tray, "Open History...");
        click(&mut tray, "Copy last transcript");
        click(&mut tray, "Pause History");
        tray.history.paused = true;
        assert!(submenus(&tray)
            .iter()
            .any(|s| s.label == "History (paused)"));
        click(&mut tray, "Resume History (paused)");
        assert_eq!(
            *log.lock().unwrap(),
            vec![
                TrayAction::OpenHistory,
                TrayAction::CopyLastTranscript,
                TrayAction::PauseHistory,
                TrayAction::ResumeHistory
            ]
        );
        assert_eq!(
            TrayAction::EnableHistory.cli_args(),
            Some(["history", "enable", "--json"].as_slice())
        );
        assert_eq!(
            TrayAction::PauseHistory.cli_args(),
            Some(["history", "pause", "--json"].as_slice())
        );
    }

    #[test]
    fn tray_publishes_small_and_large_icon_pixmaps() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let tray = tray_with(UpgradeMenu::default(), log);
        let sizes: Vec<(i32, i32)> = tray
            .icon_pixmap()
            .into_iter()
            .map(|i| (i.width, i.height))
            .collect();
        assert_eq!(
            sizes,
            vec![(16, 16), (22, 22), (24, 24), (32, 32), (128, 128)]
        );
    }

    #[test]
    fn tray_menu_exposes_quit_action() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut tray = tray_with(UpgradeMenu::default(), log.clone());
        click(&mut tray, "Quit");
        assert_eq!(*log.lock().unwrap(), vec![TrayAction::Quit]);
        assert_eq!(TrayAction::Quit.cli_args(), None);
    }

    #[test]
    fn menu_items_use_embedded_png_icon_data_never_icon_name() {
        const PNG_SIGNATURE: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

        let log = Arc::new(Mutex::new(Vec::new()));
        let mut tray = tray_with(
            UpgradeMenu {
                offers: vec!["parakeet-tdt-0.6b-v3".into()],
                cleanup: true,
            },
            log,
        );
        tray.meeting.enabled = true;
        tray.history.enabled = true;

        let items = standard_items(&tray);
        let subs = submenus(&tray);
        for item in &items {
            assert!(
                item.icon_name.is_empty(),
                "menu item {:?} must not set icon_name ({:?}) because hosts without a Qt \
                 platform theme draw a missing-icon checkerboard",
                item.label,
                item.icon_name
            );
        }
        for sub in &subs {
            assert!(
                sub.icon_name.is_empty(),
                "submenu {:?} must not set icon_name ({:?})",
                sub.label,
                sub.icon_name
            );
            for child in submenu_standard_items(sub) {
                assert!(
                    child.icon_name.is_empty(),
                    "submenu child {:?} must not set icon_name ({:?})",
                    child.label,
                    child.icon_name
                );
            }
        }

        let check_png = |expected_label: &str, icon_data: &[u8]| {
            assert!(
                icon_data.starts_with(PNG_SIGNATURE),
                "menu item {expected_label:?} must carry PNG icon_data"
            );

            let mut decoder = png::Decoder::new(std::io::Cursor::new(icon_data));
            decoder
                .set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
            let mut reader = decoder
                .read_info()
                .unwrap_or_else(|e| panic!("{expected_label:?} icon_data invalid PNG: {e}"));
            let mut pixels = vec![0; reader.output_buffer_size()];
            let info = reader
                .next_frame(&mut pixels)
                .unwrap_or_else(|e| panic!("{expected_label:?} icon_data decode failed: {e}"));
            assert_eq!(
                (info.width, info.height),
                (22, 22),
                "{expected_label:?} icon should be 22x22"
            );
            let channels = info.color_type.samples();
            assert_eq!(
                channels, 4,
                "{expected_label:?} icon should have RGBA channels"
            );
            let has_visible_pixels = pixels[..info.buffer_size()]
                .as_chunks::<4>()
                .0
                .iter()
                .any(|rgba| rgba[3] > 0);
            assert!(
                has_visible_pixels,
                "{expected_label:?} icon should have non-transparent pixels"
            );
        };

        for expected_label in ["Settings...", "Quit"] {
            let item = items
                .iter()
                .find(|i| i.label == expected_label)
                .unwrap_or_else(|| panic!("missing menu item {expected_label:?}"));
            check_png(expected_label, &item.icon_data);
        }
        let guidance_sub = subs
            .iter()
            .find(|s| s.label == "Model update available...")
            .expect("missing guidance submenu");
        check_png("Model update available...", &guidance_sub.icon_data);
        let cleanup_item = submenu_standard_items(guidance_sub)
            .into_iter()
            .find(|i| i.label == "Remove old model files")
            .expect("cleanup should fold into the single guidance submenu");
        check_png("Remove old model files", &cleanup_item.icon_data);
    }

    #[test]
    fn tray_menu_stays_compact_even_with_all_features_and_alerts_active() {
        let mut tray = tray_with(
            UpgradeMenu {
                offers: vec!["parakeet-ultra-Q8_0.gguf".into()],
                cleanup: true,
            },
            Arc::default(),
        );
        tray.history.enabled = true;
        tray.meeting.enabled = true;
        tray.dictation = Some(crate::status_json::DictationStatus {
            source: "local".into(),
            engine: "parakeet".into(),
            model: "parakeet-ultra-Q8_0.gguf".into(),
            local_engine: Some("parakeet".into()),
            cloud_engine: None,
            local: Some(crate::status_json::SideStatus {
                label: "Parakeet".into(),
                ready: true,
                problem: None,
            }),
            cloud: None,
            fell_back: false,
            live: true,
            ready: true,
            problem: None,
            needs_choice: false,
        });

        let top_level = tray.menu();
        assert!(
            top_level.len() <= 11,
            "idle tray menu must stay compact (<=11 items) so Quit/Meetings are never truncated in 420px popups; got {}",
            top_level.len()
        );
        // Cancel is hidden while idle and shown only while recording/transcribing.
        assert!(!standard_items(&tray).iter().any(|i| i.label == "Cancel"));
        tray.state = TrayState::Recording;
        assert!(standard_items(&tray).iter().any(|i| i.label == "Cancel"));
    }

    // ── consolidated low-nag tray guidance ────────────────────────────────────

    fn sample_advisor_report(
        suggestions: Vec<crate::advisor::Suggestion>,
    ) -> crate::advisor::AdvisorReport {
        use crate::advisor::{
            AdvisorReport, ConfiguredSummary, DetectedEnvironment, SuggestionStatus,
            VerifiedAcceleration, SCHEMA_VERSION,
        };
        let open = suggestions
            .iter()
            .filter(|s| s.status == SuggestionStatus::Open)
            .count();
        AdvisorReport {
            schema: SCHEMA_VERSION,
            healthy: open == 0,
            config_path: None,
            effective_settings: Vec::new(),
            configured: ConfiguredSummary::from_config(&crate::config::Config::default()),
            detected: DetectedEnvironment {
                display_server: "Wayland".into(),
                desktop: Some("Hyprland".into()),
                cpu_avx2: true,
                cpu_avx512: false,
                gpu_nvidia: false,
                gpu_amd: true,
                gpu_intel: false,
                vulkan_runtime_available: true,
                vulkan_blocker: None,
                intel_npu_detected: false,
                hexagon_npu_detected: false,
                hexagon_npu_issue: None,
                total_memory_mb: Some(16_384),
                available_memory_mb: Some(10_000),
                available_drivers: vec!["wtype".into()],
                installed_drivers: vec!["wtype".into()],
                probe_failures: Vec::new(),
            },
            verified_acceleration: VerifiedAcceleration::unknown_not_running(),
            benchmark: None,
            suggestions,
            dismissed_count: 0,
            undo_available: None,
        }
    }

    fn sample_suggestion(id: &str, title: &str, fp: &str) -> crate::advisor::Suggestion {
        crate::advisor::Suggestion {
            id: id.into(),
            category: crate::advisor::Category::Output,
            title: title.into(),
            summary: title.into(),
            evidence: Vec::new(),
            evidence_fingerprint: fp.into(),
            benefit: "better".into(),
            downside: "none".into(),
            confidence: crate::advisor::Confidence::High,
            is_estimate: false,
            prerequisites: Vec::new(),
            download_bytes: 0,
            license: None,
            restart_required: false,
            applicable: true,
            unavailable_reason: None,
            changes: Vec::new(),
            status: crate::advisor::SuggestionStatus::Open,
        }
    }

    fn sample_upgrade_status(
        declined: bool,
        with_cleanup: bool,
    ) -> crate::model_upgrade::UpgradeStatus {
        use crate::model_upgrade::{Cleanup, CurrentModel, Offer, UpgradeStatus};
        UpgradeStatus {
            schema: 1,
            current: CurrentModel {
                engine: "parakeet".into(),
                model: "parakeet-tdt-0.6b-v3-Q8_0.gguf".into(),
                format: "gguf".into(),
            },
            offers: vec![Offer {
                id: "parakeet-ultra".into(),
                kind: "model".into(),
                engine: "parakeet".into(),
                model: "parakeet-ultra-Q8_0.gguf".into(),
                title: "Parakeet Ultra is now available".into(),
                detail: String::new(),
                download_bytes: 740_000_000,
                recommended: true,
                declined,
            }],
            removal_notice: None,
            cleanup: with_cleanup.then(|| Cleanup {
                model: "parakeet-tdt-0.6b-v3".into(),
                bytes: 2_600_000_000,
                models: vec!["parakeet-tdt-0.6b-v3".into()],
            }),
            profile_offers: Vec::new(),
            models_dir_artifacts: Vec::new(),
        }
    }

    #[test]
    fn advisor_migration_and_calibration_consolidate_into_one_tray_item() {
        use crate::advisor::{
            build_tray_guidance, AdvisorState, TrayGuidanceInput, TrayGuidanceTarget,
        };

        let mut config = crate::config::Config::default();
        config.set_model_for(
            crate::config::TranscriptionEngine::Parakeet,
            crate::model_upgrade::ULTRA_MODEL,
        );
        let state = AdvisorState::default();
        let upgrade = sample_upgrade_status(false, false);

        // Multiple open advisor suggestions + open model offer + uncalibrated -> ONE row.
        let report = sample_advisor_report(vec![
            sample_suggestion("output.kde-wayland-driver", "Use kwin-type", "fp-kde"),
            sample_suggestion(
                "model.language-mismatch",
                "Switch to multilingual",
                "fp-lang",
            ),
        ]);
        let g = build_tray_guidance(&TrayGuidanceInput {
            config: &config,
            report: &report,
            legacy_artifacts: &[],
            model_upgrade: Some(&upgrade),
            state: &state,
            offer_calibration: true,
        })
        .expect("consolidated guidance");
        assert_eq!(g.label, "Review 3 suggestions...");
        assert_eq!(g.target, TrayGuidanceTarget::Health);
        assert!(!g.urgent);
        assert!(g.badge);

        let log = Arc::new(Mutex::new(Vec::new()));
        let mut tray = tray_with_guidance(Some(g), UpgradeMenu::default(), log.clone());
        // Exactly ONE guidance submenu directly under Settings... (Language is the only other submenu).
        let non_lang_subs: Vec<_> = submenus(&tray)
            .into_iter()
            .filter(|s| !s.label.starts_with("Language"))
            .collect();
        assert_eq!(non_lang_subs.len(), 1);
        assert_eq!(non_lang_subs[0].label, "Review 3 suggestions...");
        let children = submenu_standard_items(&non_lang_subs[0]);
        assert_eq!(children[0].label, "Open Health & recommendations...");
        (children[0].activate)(&mut tray);
        assert_eq!(*log.lock().unwrap(), vec![TrayAction::OpenHealth]);

        // Healthy setup with no suggestions/offers and uncalibrated -> single Calibrate voice row.
        let clean_report = sample_advisor_report(vec![]);
        let cal = build_tray_guidance(&TrayGuidanceInput {
            config: &config,
            report: &clean_report,
            legacy_artifacts: &[],
            model_upgrade: None,
            state: &state,
            offer_calibration: true,
        })
        .expect("calibration nudge");
        assert_eq!(cal.label, "Calibrate voice...");
        assert_eq!(cal.target, TrayGuidanceTarget::Calibrate);
        assert!(!cal.urgent);

        let log_cal = Arc::new(Mutex::new(Vec::new()));
        let mut cal_tray = tray_with_guidance(Some(cal), UpgradeMenu::default(), log_cal.clone());
        let cal_sub = submenus(&cal_tray)
            .into_iter()
            .find(|s| s.label == "Calibrate voice...")
            .expect("calibrate submenu");
        (submenu_standard_items(&cal_sub)[0].activate)(&mut cal_tray);
        assert_eq!(*log_cal.lock().unwrap(), vec![TrayAction::OpenCalibration]);
    }

    #[test]
    fn dismissing_or_two_prompts_clears_menu_entry_and_badge() {
        use crate::advisor::{build_tray_guidance, AdvisorState, TrayGuidanceInput};

        let dir = tempfile::tempdir().unwrap();
        let state_path = dir.path().join("advisor.json");
        let mut config = crate::config::Config::default();
        config.set_model_for(
            crate::config::TranscriptionEngine::Parakeet,
            crate::model_upgrade::ULTRA_MODEL,
        );
        let report = sample_advisor_report(vec![sample_suggestion(
            "output.kde-wayland-driver",
            "Use kwin-type",
            "fp-kde",
        )]);
        let plain = tray_with_guidance(None, UpgradeMenu::default(), Arc::default());

        // Prompt 0 -> visible & badged
        let state0 = AdvisorState::load(&state_path);
        let g0 = build_tray_guidance(&TrayGuidanceInput {
            config: &config,
            report: &report,
            legacy_artifacts: &[],
            model_upgrade: None,
            state: &state0,
            offer_calibration: true,
        })
        .expect("visible at 0 prompts");
        let tray0 = tray_with_guidance(Some(g0.clone()), UpgradeMenu::default(), Arc::default());
        assert!(tray0.badged());
        assert_ne!(plain.icon_pixmap()[0].data, tray0.icon_pixmap()[0].data);

        // Prompt 1 -> still visible
        assert!(!record_guidance_prompt_at(&state_path, &g0, 1_000));
        let state1 = AdvisorState::load(&state_path);
        let g1 = build_tray_guidance(&TrayGuidanceInput {
            config: &config,
            report: &report,
            legacy_artifacts: &[],
            model_upgrade: None,
            state: &state1,
            offer_calibration: true,
        });
        assert!(g1.is_some(), "still visible after 1 prompt");

        // Prompt 2 -> quiet! Clears both menu entry AND badge dot (and does not fall through to calibration).
        assert!(record_guidance_prompt_at(&state_path, &g0, 2_000));
        let state2 = AdvisorState::load(&state_path);
        let g2 = build_tray_guidance(&TrayGuidanceInput {
            config: &config,
            report: &report,
            legacy_artifacts: &[],
            model_upgrade: None,
            state: &state2,
            offer_calibration: true,
        });
        assert!(g2.is_none(), "quiet after 2 prompts");
        let tray2 = tray_with_guidance(g2, UpgradeMenu::default(), Arc::default());
        assert!(!tray2.badged());
        assert_eq!(plain.icon_pixmap()[0].data, tray2.icon_pixmap()[0].data);
        assert!(!submenus(&tray2)
            .iter()
            .any(|s| s.label.starts_with("Review") || s.label.starts_with("Calibrate")));

        // Explicit dismiss clears immediately even at 0 prompts.
        let state_path_dismiss = dir.path().join("advisor-dismiss.json");
        dismiss_guidance_at(&state_path_dismiss, &g0, 3_000);
        let dismissed_state = AdvisorState::load(&state_path_dismiss);
        let after_dismiss = build_tray_guidance(&TrayGuidanceInput {
            config: &config,
            report: &report,
            legacy_artifacts: &[],
            model_upgrade: None,
            state: &dismissed_state,
            offer_calibration: true,
        });
        assert!(after_dismiss.is_none());
    }

    #[test]
    fn urgent_1x_breakage_stays_visible_until_fixed_or_explicitly_dismissed() {
        use crate::advisor::{
            build_tray_guidance, AdvisorState, TrayGuidanceInput, TrayGuidanceTarget,
        };

        let dir = tempfile::tempdir().unwrap();
        let state_path = dir.path().join("advisor.json");

        // Configured retired 1.x ONNX engine (Moonshine)
        let broken_cfg = crate::config::Config {
            engine: crate::config::TranscriptionEngine::Moonshine,
            ..Default::default()
        };
        let report = sample_advisor_report(vec![sample_suggestion(
            "model.onnx-to-gguf",
            "Migrate from 1.x moonshine",
            "fp-moonshine",
        )]);

        let g = build_tray_guidance(&TrayGuidanceInput {
            config: &broken_cfg,
            report: &report,
            legacy_artifacts: &[],
            model_upgrade: None,
            state: &AdvisorState::default(),
            offer_calibration: true,
        })
        .expect("urgent breakage shown");
        assert!(g.urgent);
        assert!(g.badge);
        assert_eq!(g.label, "Finish 2.0 upgrade...");
        assert_eq!(g.target, TrayGuidanceTarget::Health);

        // Clicking 3 times does NOT silently hide urgent breakage.
        for t in [1_000, 2_000, 3_000] {
            assert!(!record_guidance_prompt_at(&state_path, &g, t));
            let state = AdvisorState::load(&state_path);
            let still_shown = build_tray_guidance(&TrayGuidanceInput {
                config: &broken_cfg,
                report: &report,
                legacy_artifacts: &[],
                model_upgrade: None,
                state: &state,
                offer_calibration: true,
            });
            assert!(
                still_shown.is_some(),
                "urgent breakage stays visible at {t}"
            );
        }

        // Explicitly dismissing DOES silence it (and does not respawn as Tier B or Tier C).
        dismiss_guidance_at(&state_path, &g, 4_000);
        let dismissed = AdvisorState::load(&state_path);
        let after_dismiss = build_tray_guidance(&TrayGuidanceInput {
            config: &broken_cfg,
            report: &report,
            legacy_artifacts: &[],
            model_upgrade: None,
            state: &dismissed,
            offer_calibration: true,
        });
        assert!(after_dismiss.is_none());

        // Active stale 1.x systemd unit also triggers urgent guidance.
        let mut clean_cfg = crate::config::Config::default();
        clean_cfg.set_model_for(
            crate::config::TranscriptionEngine::Parakeet,
            crate::model_upgrade::ULTRA_MODEL,
        );
        let active_unit = crate::setup::legacy_cleanup::LegacyArtifact {
            kind: crate::setup::legacy_cleanup::ArtifactKind::SystemdUnit,
            path: std::path::PathBuf::from("/home/u/.config/systemd/user/voxtype.service"),
            detail: "ExecStart points to retired voxtype-onnx-avx2".into(),
            writable_by_user: true,
            safe_auto_fix: true,
            remediation_command: "voxtype setup migrate --cleanup-binaries".into(),
            owned_by_package: None,
        };
        let unit_guidance = build_tray_guidance(&TrayGuidanceInput {
            config: &clean_cfg,
            report: &sample_advisor_report(vec![]),
            legacy_artifacts: &[active_unit],
            model_upgrade: None,
            state: &AdvisorState::default(),
            offer_calibration: true,
        })
        .expect("active unit breakage shown");
        assert!(unit_guidance.urgent);
        assert_eq!(unit_guidance.label, "Finish 2.0 upgrade...");
        assert_eq!(unit_guidance.target, TrayGuidanceTarget::Health);
    }

    #[test]
    fn post_migration_cleanup_can_be_dismissed_in_advisor_state() {
        let dir = tempfile::tempdir().unwrap();
        let state_path = dir.path().join("advisor.json");
        let status = sample_upgrade_status(true, true);
        let fp = crate::advisor::cleanup_fingerprint(&status).expect("cleanup fingerprint");

        assert!(!crate::advisor::is_cleanup_dismissed(
            &status,
            &crate::advisor::AdvisorState::load(&state_path)
        ));
        dismiss_cleanup_at(&state_path, &fp, 5_000);
        assert!(crate::advisor::is_cleanup_dismissed(
            &status,
            &crate::advisor::AdvisorState::load(&state_path)
        ));
    }

    #[tokio::test]
    async fn health_opens_the_omarchy_health_section() {
        let dir = tempfile::tempdir().unwrap();
        let shell = fake_shell(dir.path(), "ok");
        assert!(open_settings_plugin_with(Some(shell), &["section", "Health"]).await);
        let log = std::fs::read_to_string(dir.path().join("omarchy-shell.log")).unwrap();
        assert_eq!(log.trim(), "io.voxtype.settings section Health");
    }

    #[test]
    fn advise_and_calibrate_programs_pass_binary_as_argument_not_script() {
        let bin = std::path::Path::new("/opt/odd path/vox'type");
        let adv = advise_program(bin);
        assert_eq!(adv[..2], ["sh", "-c"].map(String::from));
        assert!(adv[2].starts_with("\"$0\" advise;"));
        assert!(!adv[2].contains("odd path"));
        assert_eq!(adv[3], "/opt/odd path/vox'type");

        let cal = calibrate_program(bin);
        assert_eq!(cal[..2], ["sh", "-c"].map(String::from));
        assert!(cal[2].starts_with("\"$0\" setup calibrate;"));
        assert!(!cal[2].contains("odd path"));
        assert_eq!(cal[3], "/opt/odd path/vox'type");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn dismiss_guidance_action_completes_without_deadlock_and_persists_dismissal() {
        struct RestoreXdgStateHome(Option<std::ffi::OsString>);
        impl Drop for RestoreXdgStateHome {
            fn drop(&mut self) {
                match self.0.take() {
                    Some(prev) => std::env::set_var("XDG_STATE_HOME", prev),
                    None => std::env::remove_var("XDG_STATE_HOME"),
                }
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let _restore = RestoreXdgStateHome(std::env::var_os("XDG_STATE_HOME"));
        std::env::set_var("XDG_STATE_HOME", dir.path());

        let guidance = crate::advisor::TrayGuidance {
            label: "Calibrate voice...".into(),
            tooltip_summary: "Calibrate voice".into(),
            badge: false,
            target: crate::advisor::TrayGuidanceTarget::Calibrate,
            fingerprint: "calibrate:v1".into(),
            nudge_id: "tray.calibrate".into(),
            urgent: false,
            details: Vec::new(),
        };
        let (guidance_tx, guidance_rx) = watch::channel(Some(guidance.clone()));
        let (upgrade_tx, _upgrade_rx) = mpsc::unbounded_channel();
        let cleanup_fp = Arc::new(Mutex::new(None));

        // Run on a dedicated OS thread with the Tokio runtime entered, matching
        // how ksni invokes menu callbacks. If DismissGuidance holds the watch
        // read guard across send_if_modified, only that thread deadlocks and
        // the timeout below fails cleanly instead of hanging the test runner.
        let rt = tokio::runtime::Handle::current();
        let (done_tx, done_rx) = tokio::sync::oneshot::channel();
        let g_tx = guidance_tx.clone();
        let u_tx = upgrade_tx.clone();
        let fp = cleanup_fp.clone();
        let worker = std::thread::spawn(move || {
            let _enter = rt.enter();
            let handled =
                handle_guidance_runtime_action(TrayAction::DismissGuidance, &g_tx, &u_tx, &fp);
            let _ = done_tx.send(handled);
        });

        let handled = tokio::time::timeout(Duration::from_secs(2), done_rx)
            .await
            .expect("DismissGuidance deadlocked on guidance_tx")
            .expect("worker thread panicked");
        worker.join().unwrap();

        assert!(handled);
        assert!(
            guidance_rx.borrow().is_none(),
            "active guidance should be cleared immediately"
        );

        let state_path = dir.path().join("voxtype").join("advisor.json");
        assert_eq!(crate::advisor::default_state_path(), state_path);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        let state = loop {
            if state_path.is_file() {
                let loaded = crate::advisor::AdvisorState::load(&state_path);
                if loaded.is_tray_nudge_quiet(&guidance.nudge_id, &guidance.fingerprint, 0) {
                    break loaded;
                }
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for dismissal to persist in {}",
                state_path.display()
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        };

        assert!(state.tray_nudges.iter().any(|entry| {
            entry.id == guidance.nudge_id
                && entry.fingerprint == guidance.fingerprint
                && entry.dismissed
        }));
    }
}
