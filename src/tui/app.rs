//! TUI application state.

use crate::setup::binary::{self, InstallKind, Inventory};
use crate::setup::legacy_cleanup::{self, LegacyReport, SystemPaths};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;

use super::advanced_section::{self, AdvancedState};
use super::audio::{self, AudioState};
use super::common::{FeedbackLevel, FormRowSpec, CARET};
use super::engine::{self, EngineState};
use super::history_section::HistoryState;
use super::hotkey::{self, HotkeyState};
use super::meeting_section::MeetingState;
use super::notifications_section::{self, NotificationsState};
use super::osd_section::{self, OsdState};
use super::output_section::{self, OutputState};
use super::section::Section;
use super::text_section::{self, TextState};
use super::vad_section::{self, VadState};
use super::waybar_section::{self, WaybarState};

/// What the event handler asks the run-loop to do next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    None,
    /// q / Ctrl-C / Esc from the page list. Asks first when anything is
    /// unsaved.
    Quit,
    /// The quit question was answered; leave without asking again.
    ForceQuit,
    /// `s`: save every page, then do whatever the saves need, then restart
    /// voxtype so it uses them.
    Save,
    /// The quit question's "save": save and apply, then quit if every page
    /// saved.
    SaveAndQuit,
    /// `s` with nothing unsaved, after a save voxtype hasn't picked up yet
    /// (it was busy): try the restart again.
    Apply,
    /// Run `voxtype setup --download --model <model>`, then restart voxtype.
    DownloadModel {
        engine: String,
        model: String,
    },
    /// Run `voxtype setup calibrate` interactively in the terminal.
    RunCalibrate,
    /// Run `voxtype setup migrate` interactively in the terminal.
    RunMigrate,
    /// Run `voxtype setup migrate --cleanup-binaries` in the terminal.
    CleanupLegacyBinaries,
}

pub struct App {
    pub inventory: Inventory,
    /// Row under the cursor on the Build page.
    pub build_cursor: usize,
    /// Row under the cursor on the Basics page.
    pub basics_cursor: usize,
    /// Row under the cursor on the Health page.
    pub health_cursor: usize,
    /// Whether the Health page is showing an apply preview for the focused row.
    pub health_preview: bool,
    /// Cached advisor report for the Health page.
    pub health: Option<crate::advisor::AdvisorReport>,
    /// Hidden testing flag: render as Package install even when running from a
    /// source build, so the Build page can be exercised in dev.
    pub force_package_mode: bool,
    /// Page shown on the right.
    pub current_section: Section,
    /// Index into Section::ALL of the page under the cursor in the list.
    pub sidebar_cursor: usize,
    /// True when keys go to the page list rather than the open page.
    pub sidebar_focused: bool,
    pub help_open: bool,
    /// First visible line of the help overlay.
    pub help_scroll: std::cell::Cell<u16>,
    /// First visible line of the explanation under the settings.
    pub guidance_scroll: std::cell::Cell<u16>,
    /// Each page's values as last saved (or loaded), keyed by row label, so
    /// a row that differs can carry the unsaved marker.
    baselines: RefCell<HashMap<&'static str, HashMap<String, String>>>,
    /// The open page's own message, handed over while it renders so the
    /// status line can show it.
    page_message: RefCell<Option<(FeedbackLevel, String)>>,
    /// True while the quit question is showing.
    pub quit_pending: bool,
    /// Saved settings voxtype hasn't picked up because it was busy, or the
    /// saved selection couldn't run. `s` with nothing unsaved tries again.
    pub restart_pending: bool,
    /// Result of the last save, switch, download or restart. Stays until
    /// something changes again.
    pub notice: Option<(FeedbackLevel, String)>,
    /// The configured engine's model when it isn't downloaded.
    pub missing_model: Option<MissingModel>,
    /// Leftover 1.x multi-binary / shim / systemd artifacts (R2).
    pub legacy_report: LegacyReport,
    /// 1.x model / quantization migration status (R3).
    pub upgrade_status: Option<crate::model_upgrade::UpgradeStatus>,
    /// Cached hardware probe for the Build/Runtime page.
    pub runtime_probe: Option<crate::recommend::HardwareProbe>,
    /// Cached Vulkan compatibility facts for the Build/Runtime page.
    pub vulkan_facts: Option<crate::setup::vulkan_check::VulkanFacts>,
    pub hotkey: Option<HotkeyState>,
    pub audio: Option<AudioState>,
    pub engine: Option<EngineState>,
    pub cloud: Option<super::cloud::CloudState>,
    pub output: Option<OutputState>,
    pub text: Option<TextState>,
    pub vad: Option<VadState>,
    pub meeting: Option<MeetingState>,
    pub history: Option<HistoryState>,
    pub notifications: Option<NotificationsState>,
    pub osd: Option<OsdState>,
    pub waybar: Option<WaybarState>,
    pub advanced: Option<AdvancedState>,
}

#[derive(Debug, Clone)]
pub struct MissingModel {
    pub engine: String,
    pub model: String,
}

/// Build the inventory and, if `force_package_mode` is set, override the
/// install_kind so the TUI exercises the Build page during development
/// without needing to install the binary.
fn build_inventory(force_package_mode: bool) -> Inventory {
    let mut inv = binary::inventory();
    if force_package_mode && inv.install_kind == InstallKind::Source {
        inv.install_kind = InstallKind::Package;
        if inv.package_lib_dir.is_none() {
            inv.package_lib_dir = Some(Path::new(binary::LIB_DIR).to_path_buf());
        }
        if inv.variants.is_empty() {
            inv.variants = binary::variant_statuses(
                Path::new(binary::LIB_DIR),
                &inv.cpu,
                &inv.gpus,
                inv.active_variant,
            );
        }
    }
    inv
}

/// Run `$body` with `$state` bound to each loaded section's state.
macro_rules! for_each_loaded {
    ($app:expr, |$state:ident| $body:expr) => {{
        if let Some($state) = $app.engine.as_mut() {
            $body
        }
        if let Some($state) = $app.hotkey.as_mut() {
            $body
        }
        if let Some($state) = $app.audio.as_mut() {
            $body
        }
        if let Some($state) = $app.vad.as_mut() {
            $body
        }
        if let Some($state) = $app.output.as_mut() {
            $body
        }
        if let Some($state) = $app.text.as_mut() {
            $body
        }
        if let Some($state) = $app.notifications.as_mut() {
            $body
        }
        if let Some($state) = $app.osd.as_mut() {
            $body
        }
        if let Some($state) = $app.waybar.as_mut() {
            $body
        }
        if let Some($state) = $app.advanced.as_mut() {
            $body
        }
    }};
}

impl App {
    pub fn new(force_package_mode: bool) -> Self {
        let inventory = build_inventory(force_package_mode);
        let mut app = Self {
            inventory,
            build_cursor: 0,
            basics_cursor: 0,
            health_cursor: 0,
            health_preview: false,
            health: None,
            force_package_mode,
            current_section: Section::Basics,
            sidebar_cursor: 0,
            sidebar_focused: false,
            help_open: false,
            help_scroll: std::cell::Cell::new(0),
            guidance_scroll: std::cell::Cell::new(0),
            baselines: RefCell::new(HashMap::new()),
            page_message: RefCell::new(None),
            quit_pending: false,
            restart_pending: false,
            notice: None,
            missing_model: detect_missing_model(),
            legacy_report: detect_legacy_report(),
            upgrade_status: detect_upgrade_status(),
            runtime_probe: None,
            vulkan_facts: None,
            hotkey: None,
            audio: None,
            engine: None,
            cloud: None,
            output: None,
            text: None,
            vad: None,
            meeting: None,
            history: None,
            notifications: None,
            osd: None,
            waybar: None,
            advanced: None,
        };
        app.ensure_section_loaded();
        app.capture_baselines();
        app
    }

    /// Load a page's settings the first time it opens. Basics shows settings
    /// from four pages, so it loads all four.
    pub fn ensure_section_loaded(&mut self) {
        let wanted: &[Section] = match self.current_section {
            Section::Basics => &[
                Section::Engine,
                Section::Cloud,
                Section::Hotkey,
                Section::Output,
                Section::Osd,
            ],
            Section::Engine => &[Section::Engine],
            Section::Cloud => &[Section::Cloud],
            Section::Hotkey => &[Section::Hotkey],
            Section::Audio => &[Section::Audio],
            Section::Output => &[Section::Output],
            Section::Text => &[Section::Text],
            Section::Vad => &[Section::Vad],
            Section::Meeting => &[Section::Meeting],
            Section::History => &[Section::History],
            Section::Notifications => &[Section::Notifications],
            Section::Osd => &[Section::Osd],
            Section::Waybar => &[Section::Waybar],
            Section::Advanced => &[Section::Advanced],
            Section::Health => &[Section::Health],
            Section::Build => &[Section::Build, Section::Health],
        };
        for section in wanted {
            self.load_section(*section);
        }
    }

    fn load_section(&mut self, section: Section) {
        match section {
            Section::Build => {
                if self.runtime_probe.is_none() || self.vulkan_facts.is_none() {
                    let (probe, vulkan) = super::build::load_runtime_facts();
                    self.runtime_probe = Some(probe);
                    self.vulkan_facts = Some(vulkan);
                }
            }
            Section::Hotkey if self.hotkey.is_none() => self.hotkey = HotkeyState::load().ok(),
            Section::Health if self.health.is_none() => {
                self.health = Some(super::health::load_report())
            }
            Section::Audio if self.audio.is_none() => self.audio = AudioState::load().ok(),
            Section::Engine if self.engine.is_none() => self.engine = EngineState::load().ok(),
            Section::Cloud if self.cloud.is_none() => {
                self.cloud = super::cloud::CloudState::load().ok()
            }
            Section::Output if self.output.is_none() => self.output = OutputState::load().ok(),
            Section::Text if self.text.is_none() => self.text = TextState::load().ok(),
            Section::Vad if self.vad.is_none() => self.vad = VadState::load().ok(),
            Section::Meeting if self.meeting.is_none() => self.meeting = MeetingState::load().ok(),
            Section::History if self.history.is_none() => self.history = HistoryState::load().ok(),
            Section::Notifications if self.notifications.is_none() => {
                self.notifications = NotificationsState::load().ok()
            }
            Section::Osd if self.osd.is_none() => self.osd = OsdState::load().ok(),
            Section::Waybar if self.waybar.is_none() => self.waybar = WaybarState::load().ok(),
            Section::Advanced if self.advanced.is_none() => {
                self.advanced = AdvancedState::load().ok()
            }
            _ => {}
        }
    }

    pub fn move_sidebar(&mut self, delta: i32) {
        let len = Section::ALL.len() as i32;
        let new = (self.sidebar_cursor as i32 + delta).clamp(0, len - 1);
        self.sidebar_cursor = new as usize;
    }

    /// Switch sections. Leaving the OSD section closes a live sample
    /// started there.
    fn enter_section(&mut self, section: Section) {
        if section != self.current_section {
            self.notice = None;
        }
        if self.current_section == Section::Osd && section != Section::Osd {
            if let Some(osd) = self.osd.as_mut() {
                osd.stop_preview();
            }
        }
        self.current_section = section;
    }

    pub fn open_hovered_section(&mut self) {
        if let Some(section) = Section::ALL.get(self.sidebar_cursor).copied() {
            self.enter_section(section);
            self.ensure_section_loaded();
            self.capture_baselines();
        }
    }

    /// Open a page and put the keys on it.
    pub fn jump_to_section(&mut self, section: Section) {
        self.enter_section(section);
        if let Some(idx) = Section::ALL.iter().position(|s| *s == section) {
            self.sidebar_cursor = idx;
        }
        self.sidebar_focused = false;
        self.ensure_section_loaded();
        self.capture_baselines();
    }

    pub fn focus_sidebar(&mut self) {
        self.sidebar_focused = true;
        if let Some(idx) = Section::ALL.iter().position(|s| *s == self.current_section) {
            self.sidebar_cursor = idx;
        }
    }

    pub fn focus_content(&mut self) {
        self.sidebar_focused = false;
    }

    /// True when keys go to the open page rather than the list.
    pub fn content_focused(&self) -> bool {
        !self.sidebar_focused
    }

    /// True when `section` holds edits that are not in the config file yet.
    pub fn section_dirty(&self, section: Section) -> bool {
        match section {
            Section::Basics => [
                Section::Engine,
                Section::Cloud,
                Section::Hotkey,
                Section::Output,
                Section::Osd,
            ]
            .iter()
            .any(|s| self.section_dirty(*s)),
            Section::Build | Section::Health => false,
            Section::Engine => self.engine.as_ref().is_some_and(|s| s.dirty_since_load),
            Section::Cloud => self.cloud.as_ref().is_some_and(|s| s.dirty_since_load),
            Section::Hotkey => self.hotkey.as_ref().is_some_and(|s| s.dirty_since_load),
            Section::Audio => self.audio.as_ref().is_some_and(|s| s.dirty_since_load),
            Section::Output => self.output.as_ref().is_some_and(|s| s.dirty_since_load),
            Section::Text => self.text.as_ref().is_some_and(|s| s.dirty_since_load),
            Section::Vad => self.vad.as_ref().is_some_and(|s| s.dirty_since_load),
            Section::Meeting => self.meeting.as_ref().is_some_and(|s| s.form.is_dirty()),
            Section::History => self.history.as_ref().is_some_and(|s| s.form.is_dirty()),
            Section::Notifications => self
                .notifications
                .as_ref()
                .is_some_and(|s| s.dirty_since_load),
            Section::Osd => self.osd.as_ref().is_some_and(|s| s.dirty_since_load),
            Section::Waybar => self.waybar.as_ref().is_some_and(|s| s.dirty_since_load),
            Section::Advanced => self.advanced.as_ref().is_some_and(|s| s.dirty_since_load),
        }
    }

    /// Pages holding unsaved edits, in list order. Basics is left out: its
    /// settings belong to other pages, which are counted instead.
    pub fn dirty_sections(&self) -> Vec<Section> {
        Section::ALL
            .iter()
            .copied()
            .filter(|s| *s != Section::Basics && self.section_dirty(*s))
            .collect()
    }

    /// How many settings differ from the file, across every page.
    pub fn unsaved_count(&self) -> usize {
        self.dirty_sections()
            .into_iter()
            .map(|s| {
                let rows = self.section_rows(s).unwrap_or_default();
                let changed = self
                    .modified_rows(s, &rows)
                    .into_iter()
                    .filter(|m| *m)
                    .count();
                // An edit with no row of its own (a removed replacement)
                // still counts; one undone by hand doesn't.
                match changed {
                    0 if self.matches_baseline(s, &rows) => 0,
                    0 => 1,
                    n => n,
                }
            })
            .sum()
    }

    /// True when `rows` are exactly what `section` had when last saved.
    fn matches_baseline(&self, section: Section, rows: &[FormRowSpec]) -> bool {
        let baselines = self.baselines.borrow();
        let Some(saved) = baselines.get(section.label()) else {
            return false;
        };
        let tracked: Vec<&FormRowSpec> = rows.iter().filter(|r| !r.ui_only).collect();
        tracked.len() == saved.len()
            && tracked
                .iter()
                .all(|r| saved.get(&r.label).is_some_and(|v| *v == r.value))
    }

    /// The rows a page shows, from its current in-memory settings.
    pub fn section_rows(&self, section: Section) -> Option<Vec<FormRowSpec>> {
        match section {
            Section::Basics => Some(super::basics::rows(self)),
            Section::Build => Some(super::build::rows(self)),
            Section::Health => None,
            Section::Engine => self.engine.as_ref().map(engine::rows),
            Section::Cloud => self.cloud.as_ref().map(super::cloud::rows),
            Section::Hotkey => self.hotkey.as_ref().map(hotkey::rows),
            Section::Audio => self.audio.as_ref().map(audio::rows),
            Section::Output => self.output.as_ref().map(output_section::rows),
            Section::Text => self.text.as_ref().map(text_section::rows),
            Section::Vad => self.vad.as_ref().map(vad_section::rows),
            Section::Meeting => self.meeting.as_ref().map(|s| s.form.row_specs()),
            Section::History => self.history.as_ref().map(|s| s.form.row_specs()),
            Section::Notifications => self.notifications.as_ref().map(notifications_section::rows),
            Section::Osd => self.osd.as_ref().map(osd_section::rows),
            Section::Waybar => self.waybar.as_ref().map(waybar_section::rows),
            Section::Advanced => self.advanced.as_ref().map(advanced_section::rows),
        }
    }

    /// Remember the rows of every loaded page that has nothing unsaved, as
    /// the values a later edit is compared against. Called after every key,
    /// so a save, a revert or a reload resets the markers.
    pub fn capture_baselines(&self) {
        for section in Section::ALL {
            if *section == Section::Basics || self.section_dirty(*section) {
                continue;
            }
            let Some(rows) = self.section_rows(*section) else {
                continue;
            };
            let values: HashMap<String, String> = rows
                .into_iter()
                .filter(|r| !r.value.contains(CARET) && !r.ui_only)
                .map(|r| (r.label, r.value))
                .collect();
            self.baselines.borrow_mut().insert(section.label(), values);
        }
    }

    /// Which of `rows` on `section` differ from what is saved.
    pub fn modified_rows(&self, section: Section, rows: &[FormRowSpec]) -> Vec<bool> {
        if section == Section::Basics {
            return super::basics::modified(self, rows);
        }
        if !self.section_dirty(section) {
            return vec![false; rows.len()];
        }
        let baselines = self.baselines.borrow();
        let saved = baselines.get(section.label());
        rows.iter()
            .map(|row| {
                !row.ui_only
                    && !row.value.contains(CARET)
                    && saved
                        .and_then(|s| s.get(&row.label))
                        .is_some_and(|before| *before != row.value)
            })
            .collect()
    }

    /// Whether the row labelled `label` on `section` differs from the file.
    pub fn row_modified(&self, section: Section, label: &str, value: &str) -> bool {
        self.section_dirty(section)
            && !value.contains(CARET)
            && self
                .baselines
                .borrow()
                .get(section.label())
                .and_then(|s| s.get(label))
                .is_some_and(|before| before != value)
    }

    pub fn set_page_message(&self, message: Option<(FeedbackLevel, &str)>) {
        *self.page_message.borrow_mut() = message.map(|(l, m)| (l, m.to_string()));
    }

    pub fn page_message(&self) -> Option<(FeedbackLevel, String)> {
        self.page_message.borrow().clone()
    }

    /// True when a field on the open page is being typed into, so every key
    /// goes to it.
    pub fn is_editing(&self) -> bool {
        let section = match self.current_section {
            Section::Basics => super::basics::target_section(self),
            other => other,
        };
        match section {
            Section::Engine => self.engine.as_ref().is_some_and(|s| s.editing.is_some()),
            Section::Cloud => self.cloud.as_ref().is_some_and(|s| s.editing_key.is_some()),
            Section::Output => self.output.as_ref().is_some_and(|s| s.editing.is_some()),
            Section::Hotkey => self.hotkey.as_ref().is_some_and(|s| s.editing.is_some()),
            Section::Audio => self.audio.as_ref().is_some_and(|s| s.editing.is_some()),
            Section::Waybar => self.waybar.as_ref().is_some_and(|s| s.editing.is_some()),
            Section::Osd => self.osd.as_ref().is_some_and(|s| s.editing.is_some()),
            Section::Text => self.text.as_ref().is_some_and(|s| s.is_editing()),
            Section::Meeting => self
                .meeting
                .as_ref()
                .is_some_and(|s| s.form.editing.is_some()),
            Section::History => self
                .history
                .as_ref()
                .is_some_and(|s| s.form.editing.is_some()),
            _ => false,
        }
    }

    /// Give pages with background work a chance to fold results in.
    pub fn poll_background(&mut self) {
        if let Some(audio) = self.audio.as_mut() {
            audio.poll_device_scan();
        }
        if let Some(engine) = self.engine.as_mut() {
            engine.poll_offers();
        }
    }

    pub fn refresh_inventory(&mut self) {
        self.inventory = build_inventory(self.force_package_mode);
        self.missing_model = detect_missing_model();
        self.legacy_report = detect_legacy_report();
        self.upgrade_status = detect_upgrade_status();
    }

    /// Save every page with unsaved edits. Each save reloads the file,
    /// applies its page and validates before renaming, so the saves
    /// compose. Returns the pages that failed (they keep their error and
    /// their edits) and the follow-up work the saves asked for, such as a
    /// model download.
    pub fn save_all(&mut self) -> (Vec<Section>, Vec<Action>) {
        let before = read_edited_config();
        let mut actions = Vec::new();
        for section in self.dirty_sections() {
            let action = match section {
                Section::Engine => self.engine.as_mut().map(|s| s.save()),
                Section::Cloud => self.cloud.as_mut().map(|s| {
                    if let Err(err) = s.save() {
                        s.note = Some(err);
                    }
                    Action::None
                }),
                Section::Hotkey => self.hotkey.as_mut().map(|s| s.save()),
                Section::Audio => self.audio.as_mut().map(|s| s.save()),
                Section::Output => self.output.as_mut().map(|s| s.save()),
                Section::Text => self.text.as_mut().map(|s| s.save()),
                Section::Vad => self.vad.as_mut().map(|s| s.save()),
                Section::Meeting => self.meeting.as_mut().map(|s| s.save()),
                Section::History => self.history.as_mut().map(|s| s.save()),
                Section::Notifications => self.notifications.as_mut().map(|s| s.save()),
                Section::Osd => self.osd.as_mut().map(|s| s.save()),
                Section::Waybar => self.waybar.as_mut().map(|s| s.save()),
                Section::Advanced => self.advanced.as_mut().map(|s| s.save()),
                Section::Basics | Section::Health | Section::Build => None,
            };
            if let Some(action) = action.filter(|a| *a != Action::None) {
                actions.push(action);
            }
        }
        let failed = self.dirty_sections();
        // One save can write another page's setting (streaming switches the
        // hotkey mode and the Parakeet model), so every clean page re-reads
        // the file. Their per-save messages give way to the one result line.
        for_each_loaded!(self, |state| {
            if !state.dirty_since_load {
                state.reset();
                state.feedback = None;
            }
        });
        for form in [
            self.meeting.as_mut().map(|s| &mut s.form),
            self.history.as_mut().map(|s| &mut s.form),
        ]
        .into_iter()
        .flatten()
        {
            if !form.is_dirty() {
                if let Ok(editor) = super::config_editor::ConfigEditor::load() {
                    form.revert(&editor);
                }
                form.feedback = None;
            }
        }
        if restart_needed(before.as_ref(), read_edited_config().as_ref()) {
            self.restart_pending = true;
        }
        self.refresh_inventory();
        self.capture_baselines();
        (failed, actions)
    }

    /// Make voxtype use what was just saved: restart it when it runs from
    /// the file this TUI edits, unless it is in the middle of a dictation
    /// or a meeting, or nothing saved needs a restart. Sets the result line.
    pub fn apply_saved(&mut self) {
        let edits_daemon = edits_daemon_config();
        let running = edits_daemon && crate::daemon_status::is_daemon_running();
        let checks = if running && self.restart_pending {
            restart_checks()
        } else {
            RestartChecks::default()
        };
        let decision = decide_apply(edits_daemon, running, self.restart_pending, checks);
        self.notice = Some(match decision {
            Apply::OtherFile => {
                self.restart_pending = false;
                (
                    FeedbackLevel::Ok,
                    format!("Saved to {}", super::common::display_config_path()),
                )
            }
            Apply::NotRunning => {
                self.restart_pending = false;
                (
                    FeedbackLevel::Ok,
                    "Saved. voxtype isn't running; it uses these settings when it starts"
                        .to_string(),
                )
            }
            Apply::Live => (
                FeedbackLevel::Ok,
                "Saved; voxtype uses it right away".to_string(),
            ),
            Apply::Busy(Busy::Dictation) => (
                FeedbackLevel::Warn,
                "Saved. Not restarting mid-dictation; press s when it's done".to_string(),
            ),
            Apply::Busy(Busy::Meeting) => (
                FeedbackLevel::Warn,
                "Saved. Not restarting during a meeting; press s after it ends".to_string(),
            ),
            Apply::Busy(Busy::Unknown) => (
                FeedbackLevel::Warn,
                "Saved. Can't tell if voxtype is idle, so it wasn't restarted: \
                 systemctl --user restart voxtype"
                    .to_string(),
            ),
            Apply::Invalid(why) => (
                FeedbackLevel::Err,
                format!("Saved, but voxtype wasn't restarted: {}", why),
            ),
            Apply::Restart => {
                if !self.restart_daemon() {
                    return;
                }
                self.restart_pending = false;
                (
                    FeedbackLevel::Ok,
                    "Saved and applied: voxtype restarted with your changes".to_string(),
                )
            }
        });
    }

    /// Restart the voxtype service, which restarts the on-screen display it
    /// runs too. On failure the result line says what went wrong and how to
    /// do it by hand.
    pub fn restart_daemon(&mut self) -> bool {
        let result = std::process::Command::new("systemctl")
            .args(["--user", "restart", "voxtype"])
            .output();
        match result {
            Ok(out) if out.status.success() => true,
            Ok(out) => {
                let stderr = String::from_utf8_lossy(&out.stderr);
                let detail = stderr.lines().next().unwrap_or("no error output");
                // voxtype started by hand or by the desktop isn't a unit
                // systemd can restart; only its owner can.
                let not_a_service = detail.contains("not found") || detail.contains("not loaded");
                self.notice = Some((
                    FeedbackLevel::Err,
                    if not_a_service {
                        "Saved. voxtype isn't a systemd service here: quit and start it again \
                         the way you started it"
                            .to_string()
                    } else {
                        format!(
                            "Saved, but voxtype didn't restart ({}). Run: systemctl --user restart voxtype",
                            detail
                        )
                    },
                ));
                false
            }
            Err(_) => {
                self.notice = Some((
                    FeedbackLevel::Err,
                    "Saved, but systemctl isn't available. Restart voxtype the way you started it"
                        .to_string(),
                ));
                false
            }
        }
    }

    pub fn record_download_attempt(&mut self, model: &str, result: Result<(), String>) {
        if result.is_ok() {
            self.restart_pending = true;
        }
        self.notice = Some(match result {
            Ok(()) => (FeedbackLevel::Ok, format!("Downloaded {}", model)),
            Err(e) => (
                FeedbackLevel::Err,
                format!("{} not downloaded: {}", model, e),
            ),
        });
        self.refresh_inventory();
    }

    pub fn record_calibrate_attempt(&mut self, result: Result<(), String>) {
        if result.is_ok() {
            self.engine = EngineState::load().ok();
            self.health = Some(super::health::load_report());
            self.restart_pending = true;
        }
        self.notice = Some(match result {
            Ok(()) => (FeedbackLevel::Ok, "Voice calibration finished".to_string()),
            Err(e) => (FeedbackLevel::Err, format!("Calibration failed: {}", e)),
        });
        self.refresh_inventory();
        self.capture_baselines();
    }

    pub fn record_migrate_attempt(&mut self, result: Result<(), String>) {
        if result.is_ok() {
            self.engine = EngineState::load().ok();
            self.health = Some(super::health::load_report());
            self.restart_pending = true;
        }
        self.notice = Some(match result {
            Ok(()) => (FeedbackLevel::Ok, "Model migration finished".to_string()),
            Err(e) => (FeedbackLevel::Err, format!("Migration failed: {}", e)),
        });
        self.refresh_inventory();
        self.capture_baselines();
    }

    pub fn record_legacy_cleanup_attempt(&mut self, result: Result<(), String>) {
        if result.is_ok() {
            self.health = Some(super::health::load_report());
            self.restart_pending = true;
        }
        self.notice = Some(match result {
            Ok(()) => (
                FeedbackLevel::Ok,
                "Legacy 1.x artifact cleanup finished".to_string(),
            ),
            Err(e) => (FeedbackLevel::Err, format!("Cleanup failed: {}", e)),
        });
        self.refresh_inventory();
    }
}

/// True when the file being edited is the one the voxtype service reads,
/// so restarting the service applies it. With `--config` pointing anywhere
/// else, a restart would only reload the old settings.
pub fn edits_daemon_config() -> bool {
    match (
        super::config_editor::tui_config_path(),
        crate::config::Config::default_path(),
    ) {
        (Some(editing), Some(default)) => editing == default,
        _ => false,
    }
}

/// The file this TUI edits, parsed as voxtype parses it, or `None` when it
/// doesn't parse. A missing file is the defaults.
fn read_edited_config() -> Option<crate::config::Config> {
    let path = super::config_editor::tui_config_path()?;
    match std::fs::read_to_string(&path) {
        Ok(text) => toml::from_str(&text).ok(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            Some(crate::config::Config::default())
        }
        Err(_) => None,
    }
}

/// Whether going from `before` to `after` needs voxtype restarted.
///
/// No when nothing changed, or when every change is to a setting the
/// schema marks as live (voxtype reads it again as it runs). Anything the
/// schema doesn't describe, or a file that didn't parse, counts as needing
/// one.
pub fn restart_needed(
    before: Option<&crate::config::Config>,
    after: Option<&crate::config::Config>,
) -> bool {
    use crate::config::schema;
    let (Some(before), Some(after)) = (before, after) else {
        return true;
    };
    let (Ok(mut old), Ok(new)) = (serde_json::to_value(before), serde_json::to_value(after)) else {
        return true;
    };
    if old == new {
        return false;
    }
    for spec in schema::scalar_keys() {
        if schema::resolve(spec.key, before) == schema::resolve(spec.key, after) {
            continue;
        }
        if spec.restart_required {
            return true;
        }
        // A live setting changed: take it over, so only the changes that
        // aren't live are left to compare.
        let Some(value) = json_path(&new, spec.key).cloned() else {
            return true;
        };
        match json_path_mut(&mut old, spec.key) {
            Some(slot) => *slot = value,
            None => return true,
        }
    }
    old != new
}

fn json_path<'a>(value: &'a serde_json::Value, dotted: &str) -> Option<&'a serde_json::Value> {
    dotted.split('.').try_fold(value, |v, part| v.get(part))
}

fn json_path_mut<'a>(
    value: &'a mut serde_json::Value,
    dotted: &str,
) -> Option<&'a mut serde_json::Value> {
    dotted.split('.').try_fold(value, |v, part| v.get_mut(part))
}

/// What the checks before a restart found.
#[derive(Debug, Default)]
pub struct RestartChecks {
    /// Why the saved engine and model can't run, if they can't.
    pub selection: Option<String>,
    /// What voxtype is in the middle of, if anything.
    pub busy: Option<Busy>,
}

/// Work a restart would cut off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Busy {
    /// Recording, transcribing or typing a dictation.
    Dictation,
    /// A meeting is being recorded.
    Meeting,
    /// voxtype's state file is off or unreadable, so idle can't be told
    /// from busy.
    Unknown,
}

/// What voxtype is busy with, from its state file (`None` when that is
/// off or unreadable) and the meeting state file. A missing meeting file
/// means no meeting has run since voxtype started.
pub fn busy_reason(state: Option<&str>, meeting: std::io::Result<String>) -> Option<Busy> {
    let meeting_idle = match meeting {
        Ok(text) => text
            .lines()
            .next()
            .is_some_and(|v| matches!(v.trim(), "idle" | "stopped")),
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    };
    if !meeting_idle {
        return Some(Busy::Meeting);
    }
    match state.map(str::trim) {
        Some("idle") => None,
        Some(_) => Some(Busy::Dictation),
        None => Some(Busy::Unknown),
    }
}

/// Run the checks [`decide_apply`] needs on the saved file.
fn restart_checks() -> RestartChecks {
    let Some(path) = super::config_editor::tui_config_path() else {
        return RestartChecks {
            selection: Some("can't tell which config file this is".to_string()),
            busy: None,
        };
    };
    let config = match std::fs::read_to_string(&path)
        .map_err(|e| e.to_string())
        .and_then(|t| toml::from_str::<crate::config::Config>(&t).map_err(|e| e.to_string()))
    {
        Ok(config) => config,
        Err(e) => {
            return RestartChecks {
                selection: Some(e),
                busy: None,
            }
        }
    };
    let selection = crate::model_selection::validate_config_backend(&config)
        .and_then(|()| {
            crate::model_selection::validate_ready(config.engine.name(), config.model_name())
        })
        .err();
    // The same files `model_selection::validate_idle_for_restart` reads,
    // told apart so the status line can say which.
    let state = config
        .resolve_state_file()
        .and_then(|p| std::fs::read_to_string(p).ok());
    let meeting =
        std::fs::read_to_string(crate::config::Config::runtime_dir().join("meeting_state"));
    let busy = busy_reason(state.as_deref(), meeting);
    RestartChecks { selection, busy }
}

/// What saving does to the running voxtype.
#[derive(Debug, PartialEq, Eq)]
pub enum Apply {
    /// `-c` points at another file: only save.
    OtherFile,
    /// voxtype is stopped and stays stopped.
    NotRunning,
    /// Nothing saved needs a restart.
    Live,
    /// A dictation or meeting is in progress: never cut it off.
    Busy(Busy),
    /// The saved engine or model can't run; restarting would break dictation.
    Invalid(String),
    Restart,
}

/// Decide what saving does to the running voxtype. The order matters: a
/// file voxtype doesn't read and a stopped voxtype are never touched, and a
/// busy one is never restarted, whatever was saved.
pub fn decide_apply(
    edits_daemon: bool,
    running: bool,
    needs_restart: bool,
    checks: RestartChecks,
) -> Apply {
    if !edits_daemon {
        Apply::OtherFile
    } else if !running {
        Apply::NotRunning
    } else if !needs_restart {
        Apply::Live
    } else if let Some(busy) = checks.busy {
        Apply::Busy(busy)
    } else if let Some(why) = checks.selection {
        Apply::Invalid(why)
    } else {
        Apply::Restart
    }
}

/// Detect leftover 1.x multi-binary / shim / systemd artifacts (R2).
/// Skipped in unit tests so host files don't leak into test fixtures.
fn detect_legacy_report() -> LegacyReport {
    if cfg!(test) {
        LegacyReport::default()
    } else {
        legacy_cleanup::inspect(&SystemPaths::live())
    }
}

/// Detect 1.x non-GGUF models and deprecated quantizations (R3).
fn detect_upgrade_status() -> Option<crate::model_upgrade::UpgradeStatus> {
    let cfg = load_edited_config()?;
    if cfg!(test) {
        let empty = Path::new("/nonexistent/voxtype-test-models");
        let status = crate::model_upgrade::status_for_config_in(
            &cfg,
            empty,
            &crate::model_upgrade::UpgradeState::default(),
            || "pin voxtype 1.4.x".to_string(),
        );
        status.has_anything().then_some(status)
    } else {
        let status = crate::model_upgrade::status_for_config(&cfg);
        status.has_anything().then_some(status)
    }
}

/// The engines the voxtype on PATH was built with, when that isn't this
/// binary: `None` when this binary is that voxtype, or it can't be asked.
///
/// Dictation runs the installed voxtype (the service starts it from PATH),
/// so that build decides whether an engine runs, not this one. A source
/// build of `voxtype configure` without the GGUF client would otherwise
/// tell a healthy GGUF setup it can't run. Asked once per run.
fn service_engines() -> Option<&'static [&'static str]> {
    static ENGINES: std::sync::OnceLock<Option<Vec<&'static str>>> = std::sync::OnceLock::new();
    ENGINES.get_or_init(probe_service_engines).as_deref()
}

fn probe_service_engines() -> Option<Vec<&'static str>> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};
    use strum::IntoEnumIterator;
    // Unit tests run as the test harness, never against an installed voxtype.
    if cfg!(test) {
        return None;
    }
    let installed = std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join("voxtype"))
        .find(|p| p.is_file())?;
    let this = std::env::current_exe().ok()?;
    if std::fs::canonicalize(&installed).ok()? == std::fs::canonicalize(this).ok()? {
        return None;
    }
    let mut child = Command::new(&installed)
        .args(["info", "engines", "--json"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let mut out = String::new();
    child.stdout.take()?.read_to_string(&mut out).ok()?;
    let listed: Vec<serde_json::Value> = serde_json::from_str(&out).ok()?;
    Some(
        crate::config::TranscriptionEngine::iter()
            .map(|e| e.name())
            .filter(|name| {
                listed.iter().any(|entry| {
                    entry["name"].as_str() == Some(*name)
                        && entry["compiled"].as_bool() == Some(true)
                })
            })
            .collect(),
    )
}

/// The features that decide which engines run: the installed voxtype's
/// engines when this binary isn't it, else this binary's features.
pub fn runnable_features(inventory: &Inventory) -> Vec<&'static str> {
    match service_engines() {
        Some(engines) => engines.to_vec(),
        None => inventory.compiled_features.clone(),
    }
}

/// Whether the voxtype that does the dictating can run `engine`.
pub fn engine_runs(engine: &str) -> bool {
    match service_engines() {
        Some(engines) => engines.contains(&engine),
        None => crate::config_set::engine_feature_compiled(engine),
    }
}

/// The config this TUI edits, parsed.
fn load_edited_config() -> Option<crate::config::Config> {
    let path = super::config_editor::tui_config_path();
    crate::config::load_config(path.as_deref()).ok()
}

/// The configured engine's model, when it isn't on disk.
fn detect_missing_model() -> Option<MissingModel> {
    use crate::config;
    let cfg = load_edited_config()?;
    let (engine_name, model) = match cfg.engine {
        config::TranscriptionEngine::Whisper => ("whisper", cfg.whisper.model.clone()),
        config::TranscriptionEngine::Parakeet => (
            "parakeet",
            cfg.parakeet
                .as_ref()
                .map(|c| c.model.clone())
                .unwrap_or_default(),
        ),
        // Retired 1.x ONNX engines and OpenVINO surface via `upgrade_status`
        // (Row::MigrateModels) rather than legacy `setup --download`.
        config::TranscriptionEngine::Moonshine
        | config::TranscriptionEngine::SenseVoice
        | config::TranscriptionEngine::Paraformer
        | config::TranscriptionEngine::Dolphin
        | config::TranscriptionEngine::Omnilingual
        | config::TranscriptionEngine::OpenVino => return None,
        // Cohere's model layout differs between releases; skip the disk
        // probe rather than warn about a model that is there.
        config::TranscriptionEngine::Cohere => return None,
        // A GGUF model is a file path or a catalog name with its own
        // layout; the engine page says when it's missing.
        config::TranscriptionEngine::Gguf => return None,
        config::TranscriptionEngine::TinyAsr => (
            "tinyasr",
            cfg.tinyasr
                .as_ref()
                .map(|c| c.model.clone())
                .unwrap_or_else(|| config::DEFAULT_TINYASR_MODEL.to_string()),
        ),
        // Cloud engines have no local model to probe.
        config::TranscriptionEngine::Soniox
        | config::TranscriptionEngine::Deepgram
        | config::TranscriptionEngine::Xai
        | config::TranscriptionEngine::AssemblyAi
        | config::TranscriptionEngine::ElevenLabs
        | config::TranscriptionEngine::VoxtypeCloud => return None,
    };

    // A remote Whisper has no local model to download.
    if engine_name == "whisper" && cfg.whisper.mode == Some(config::WhisperMode::Remote) {
        return None;
    }
    if model.is_empty() {
        return None;
    }
    if crate::model_upgrade::is_legacy_model(engine_name, &model) {
        return None;
    }

    if crate::model_catalog::model_installed(engine_name, &model) {
        None
    } else {
        Some(MissingModel {
            engine: engine_name.to_string(),
            model,
        })
    }
}
