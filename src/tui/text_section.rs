//! Text cleanup: independent deterministic stages, optional model-assisted
//! cleanup, and inline editors for the local model path and replacements.

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    layout::Rect,
    text::{Line, Span},
    Frame,
};

use super::app::{Action, App};
use super::common::{self, FeedbackLevel, FormRowSpec, TextInput, TextInputResult};
use super::config_editor::{ConfigEditor, EditorError};
use super::theme;

/// Auto-submit app rule values. True = press Enter after dictation in the
/// matched app, false = never submit there (overrides the global setting).
type AppRule = (String, bool);

#[derive(Debug, Clone)]
pub struct TextState {
    pub spoken_punctuation: bool,
    pub smart_auto_submit: bool,
    pub filter_filler_words: bool,
    pub collapse_restarts: bool,
    pub repair_sentence_breaks: bool,
    pub format_numbers: bool,
    pub lard_disfluency: bool,
    pub punctuation_casing: bool,
    original_switches: [bool; 8],
    pub lard_model_path: Option<String>,
    original_model_path: Option<String>,
    pub model_edit: Option<TextInput>,
    /// `text.language` as this form holds it: `auto`, or the language the
    /// user declares they dictate in.
    pub language: String,
    original_language: String,
    pub language_edit: Option<TextInput>,
    /// The configuration in the file, which the language of the text is
    /// worked out from (engine, model and this form's `language`). `None`
    /// when the file does not load.
    candidate: Option<crate::config::Config>,
    /// Why LARD would be skipped with the switch and path as they are now,
    /// kept current as either is edited. `None` while it is off or working.
    pub lard_problem: Option<crate::setup::lard::Problem>,
    /// Per-app auto-submit overrides from `[output.auto_submit_apps]`, sorted by key.
    pub apps: Vec<AppRule>,
    /// Set of original app keys at load time, so save() can detect deletions.
    pub original_app_keys: Vec<String>,
    /// Sorted by key for stable display. The user can edit keys/values via
    /// the inline editor below.
    pub replacements: Vec<(String, String)>,
    /// Set of original keys at load time, so save() can detect deletions.
    pub original_keys: Vec<String>,
    /// Unified `[vocabulary].terms` inline list.
    pub vocab_terms: Vec<String>,
    original_vocab_terms: Vec<String>,
    pub vocab_terms_edit: Option<TextInput>,
    /// Unified `[vocabulary].terms_file` path.
    pub vocab_terms_file: Option<String>,
    original_vocab_terms_file: Option<String>,
    pub vocab_file_edit: Option<TextInput>,
    pub cursor: usize,
    pub feedback: Option<(FeedbackLevel, String)>,
    pub dirty_since_load: bool,
    pub editing: Option<ListEdit>,
}

/// Which list the inline editor is working on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditList {
    /// `[output.auto_submit_apps]` entries.
    Apps,
    /// `[text.replacements]` entries.
    Replacements,
}

/// Editing state for either list. Users edit the key first, then the
/// value; commit on the value commits the whole pair. The value phase is
/// a free-text input for replacements and a yes/no toggle for app rules.
#[derive(Debug, Clone)]
pub struct ListEdit {
    pub list: EditList,
    pub target: EditTarget,
    pub phase: EditPhase,
    pub key_buffer: String,
    pub input: TextInput,
    /// Value for the Apps value phase (toggle with left/right).
    pub submit: bool,
}

#[derive(Debug, Clone, Copy)]
pub enum EditTarget {
    /// Editing the entry at this index in the target list.
    Existing(usize),
    /// Adding a new entry at the end of the list.
    New,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditPhase {
    Key,
    Value,
}

/// Row-position vocabulary. Position 0 is the first toggle, and the last
/// position is always the "+ Add a replacement" row.
fn toggle_count() -> usize {
    8
}

/// The declared dictation language, below the local model path.
fn language_row() -> usize {
    toggle_count() + 1
}

fn app_start() -> usize {
    toggle_count() + 2 // local model path and language follow the switches
}

fn app_row_index(i: usize) -> usize {
    app_start() + i
}

fn add_app_row(apps: &[AppRule]) -> usize {
    app_row_index(apps.len())
}

fn replacement_start(apps: &[AppRule]) -> usize {
    add_app_row(apps) + 1
}

fn replacement_row_index(apps: &[AppRule], i: usize) -> usize {
    replacement_start(apps) + i
}

fn add_row_index(apps: &[AppRule], replacements: &[(String, String)]) -> usize {
    replacement_row_index(apps, replacements.len())
}

fn vocab_terms_row(apps: &[AppRule], replacements: &[(String, String)]) -> usize {
    add_row_index(apps, replacements) + 1
}

fn vocab_file_row(apps: &[AppRule], replacements: &[(String, String)]) -> usize {
    add_row_index(apps, replacements) + 2
}

fn total_rows(apps: &[AppRule], replacements: &[(String, String)]) -> usize {
    vocab_file_row(apps, replacements) + 1
}

/// Cursor positions in the order the page draws them: the deterministic
/// stages, LARD with its model and language, the other switches, auto-submit
/// app rules, then the replacements and the Add row.
fn display_order(apps: &[AppRule], replacements: &[(String, String)]) -> Vec<usize> {
    let mut order = vec![0, 1, 2, 3, 4, 5, toggle_count(), language_row(), 6, 7];
    order.extend(app_start()..total_rows(apps, replacements));
    order
}

impl TextState {
    /// True while any of the page's fields is being typed into.
    pub fn is_editing(&self) -> bool {
        self.editing.is_some()
            || self.model_edit.is_some()
            || self.language_edit.is_some()
            || self.vocab_terms_edit.is_some()
            || self.vocab_file_edit.is_some()
    }

    pub fn load() -> Result<Self, EditorError> {
        let ed = ConfigEditor::load()?;
        Self::from_editor(&ed)
    }

    fn from_editor(ed: &ConfigEditor) -> Result<Self, EditorError> {
        let apps = read_apps(ed);
        let original_app_keys: Vec<String> = apps.iter().map(|(k, _)| k.clone()).collect();
        let replacements = read_replacements(ed);
        let original_keys: Vec<String> = replacements.iter().map(|(k, _)| k.clone()).collect();
        // Deserialize just the file layer. In particular, an absent [text] uses
        // TextConfig::default(), while a present table uses serde field defaults.
        // Never persist effective CLI/environment overrides into the file.
        let config: crate::config::TextConfig = match ed.raw_table("text") {
            Some(table) => toml::from_str(&table.to_string())
                .map_err(|e| EditorError::Validate(e.to_string()))?,
            None => crate::config::TextConfig::default(),
        };
        let original_switches = [
            config.spoken_punctuation,
            config.filter_filler_words,
            config.collapse_restarts,
            config.repair_sentence_breaks,
            config.format_numbers,
            config.lard_disfluency,
            config.punctuation_casing,
            config.smart_auto_submit,
        ];
        let candidate = ed.candidate_config().ok();
        let language = ed
            .get_string("text", "language")
            .map(|raw| crate::config::text::normalize_language(&raw))
            .unwrap_or_else(|| "auto".to_string());
        let vocab_terms = ed
            .get_string_list("vocabulary", "terms")
            .unwrap_or_default();
        let vocab_terms_file = ed.get_string("vocabulary", "terms_file");
        let mut state = Self {
            spoken_punctuation: config.spoken_punctuation,
            smart_auto_submit: config.smart_auto_submit,
            filter_filler_words: config.filter_filler_words,
            collapse_restarts: config.collapse_restarts,
            repair_sentence_breaks: config.repair_sentence_breaks,
            format_numbers: config.format_numbers,
            lard_disfluency: config.lard_disfluency,
            punctuation_casing: config.punctuation_casing,
            original_switches,
            lard_model_path: ed.get_string("text", "lard_model_path"),
            original_model_path: ed.get_string("text", "lard_model_path"),
            model_edit: None,
            original_language: language.clone(),
            language,
            language_edit: None,
            candidate,
            lard_problem: None,
            apps,
            original_app_keys,
            replacements,
            original_keys,
            original_vocab_terms: vocab_terms.clone(),
            vocab_terms,
            vocab_terms_edit: None,
            original_vocab_terms_file: vocab_terms_file.clone(),
            vocab_terms_file,
            vocab_file_edit: None,
            cursor: 0,
            feedback: None,
            dirty_since_load: false,
            editing: None,
        };
        state.refresh_lard_problem();
        Ok(state)
    }

    /// The file's configuration with this form's LARD switch, model path and
    /// dictation language applied, saved or not.
    fn form_config(&self) -> Option<crate::config::Config> {
        let mut config = self.candidate.clone()?;
        config.text.lard_disfluency = self.lard_disfluency;
        config.text.lard_model_path = self.lard_model_path.as_ref().map(Into::into);
        config.text.language = self.language.clone();
        Some(config)
    }

    /// Re-check whether LARD can run with the switch, model path and
    /// language as they stand in this form, saved or not.
    fn refresh_lard_problem(&mut self) {
        self.lard_problem = match self.form_config() {
            Some(config) => crate::setup::lard::problem(&config),
            // A file that does not load says nothing about the language.
            None => crate::setup::lard::problem_for(
                &crate::config::TextConfig {
                    lard_disfluency: self.lard_disfluency,
                    lard_model_path: self.lard_model_path.as_ref().map(Into::into),
                    ..Default::default()
                },
                None,
            ),
        };
    }

    /// The language row's value: what is declared, and what text cleanup
    /// makes of it next to the engine and the model.
    fn language_value(&self) -> String {
        use crate::config::TextLanguageSource::{Declared, Engine, Model};
        let Some(config) = self.form_config() else {
            return self.language.clone();
        };
        if config.text.language_is_malformed() {
            return format!("{} (not a language code, ignored)", self.language);
        }
        let key = config.engine_language_key();
        let declared = config.text.declared_language();
        match (declared, config.text_language_source()) {
            (None, Some((code, Engine))) => format!("Automatic ({code}, from {key})"),
            (None, Some((code, Model))) => {
                format!("Automatic ({code}, the model's only language)")
            }
            (None, _) => "Automatic (not known)".to_string(),
            (Some(language), Some((_, Declared))) => language.to_string(),
            (Some(language), Some((code, Engine))) => {
                format!("{language} (unused: {key} is {code})")
            }
            (Some(language), Some((code, Model))) => {
                format!("{language} (unused: the model only writes {code})")
            }
            (Some(language), None) => format!("{language} (unused: {key} leaves it out)"),
        }
    }

    /// Take the committed text of the language editor. Blank means `auto`.
    fn commit_language(&mut self, typed: &str) {
        let value = crate::config::text::normalize_language(typed);
        let value = if value.is_empty() {
            "auto".to_string()
        } else {
            value
        };
        if value != "auto" && !crate::config::text::is_language_tag(&value) {
            self.feedback = Some((
                FeedbackLevel::Err,
                format!(
                    "'{value}' is not a language code. Use one such as en, en-US or pt-BR, or auto."
                ),
            ));
            return;
        }
        self.language = value;
        self.dirty_since_load = true;
        self.feedback = None;
        self.warn_about_lard();
    }

    /// Say so on the feedback line when the form now has LARD on with nothing
    /// to run. The switch still flips: this is a warning, not a refusal. The
    /// feedback line is two rows, so it carries what is wrong and the help
    /// pane, which is showing this row, carries the fix.
    fn warn_about_lard(&mut self) {
        self.refresh_lard_problem();
        if let Some(problem) = &self.lard_problem {
            self.feedback = Some((
                FeedbackLevel::Warn,
                format!(
                    "{}. The explanation below says how to fix it.",
                    problem.message()
                ),
            ));
        }
    }

    pub fn save(&mut self) -> Action {
        let mut ed = match ConfigEditor::load() {
            Ok(e) => e,
            Err(e) => {
                self.feedback = Some((
                    FeedbackLevel::Err,
                    format!("Couldn't read the config: {}", e),
                ));
                return Action::None;
            }
        };
        self.save_with_editor(&mut ed)
    }

    fn save_with_editor(&mut self, ed: &mut ConfigEditor) -> Action {
        for ((key, value), original) in self.switches().into_iter().zip(self.original_switches) {
            if value != original {
                ed.set_bool("text", key, value);
            }
        }

        if self.lard_model_path != self.original_model_path {
            if let Some(path) = &self.lard_model_path {
                ed.set_string("text", "lard_model_path", path);
            } else {
                ed.unset("text", "lard_model_path");
            }
        }

        if self.language != self.original_language {
            if self.language == "auto" {
                ed.unset("text", "language");
            } else {
                ed.set_string("text", "language", &self.language);
            }
        }

        if self.vocab_terms != self.original_vocab_terms {
            if self.vocab_terms.is_empty() {
                ed.unset("vocabulary", "terms");
            } else {
                ed.set_string_list("vocabulary", "terms", &self.vocab_terms);
            }
        }

        if self.vocab_terms_file != self.original_vocab_terms_file {
            if let Some(path) = &self.vocab_terms_file {
                ed.set_string("vocabulary", "terms_file", path);
            } else {
                ed.unset("vocabulary", "terms_file");
            }
        }

        // Both maps: write every current entry that changed, then unset any
        // original keys that are no longer in the list (deletions).
        save_table(
            ed,
            "text.replacements",
            &self.replacements,
            &self.original_keys,
            |ed, k, v| {
                if ed.get_string("text.replacements", k).as_ref() != Some(v) {
                    ed.set_string("text.replacements", k, v);
                }
            },
        );
        save_table(
            ed,
            "output.auto_submit_apps",
            &self.apps,
            &self.original_app_keys,
            |ed, k, v| {
                if ed.get_bool("output.auto_submit_apps", k) != Some(*v) {
                    ed.set_bool("output.auto_submit_apps", k, *v);
                }
            },
        );

        match ed.save() {
            Ok(()) => {
                self.dirty_since_load = false;
                self.original_switches = self.switches().map(|(_, value)| value);
                self.original_model_path = self.lard_model_path.clone();
                self.original_language = self.language.clone();
                self.original_keys = self.replacements.iter().map(|(k, _)| k.clone()).collect();
                self.original_app_keys = self.apps.iter().map(|(k, _)| k.clone()).collect();
                self.original_vocab_terms = self.vocab_terms.clone();
                self.original_vocab_terms_file = self.vocab_terms_file.clone();
                self.feedback = Some((
                    FeedbackLevel::Ok,
                    format!("Saved to {}", ed.path().display()),
                ));
            }
            Err(e) => self.feedback = Some((FeedbackLevel::Err, format!("Not saved: {}", e))),
        }
        Action::None
    }

    pub fn reset(&mut self) {
        if let Ok(fresh) = Self::load() {
            let cursor = self
                .cursor
                .min(total_rows(&fresh.apps, &fresh.replacements).saturating_sub(1));
            *self = fresh;
            self.cursor = cursor;
            self.feedback = Some((FeedbackLevel::Ok, "Put back the saved settings".to_string()));
        }
    }

    /// ↑↓ follow the rows as drawn, which group the LARD model and the
    /// language with the LARD switch rather than in cursor order.
    fn move_field(&mut self, delta: i32) {
        let order = display_order(&self.apps, &self.replacements);
        let at = order.iter().position(|&c| c == self.cursor).unwrap_or(0) as i32;
        let next = (at + delta).rem_euclid(order.len() as i32) as usize;
        self.cursor = order[next];
    }

    fn switches(&self) -> [(&'static str, bool); 8] {
        [
            ("spoken_punctuation", self.spoken_punctuation),
            ("filter_filler_words", self.filter_filler_words),
            ("collapse_restarts", self.collapse_restarts),
            ("repair_sentence_breaks", self.repair_sentence_breaks),
            ("format_numbers", self.format_numbers),
            ("lard_disfluency", self.lard_disfluency),
            ("punctuation_casing", self.punctuation_casing),
            ("smart_auto_submit", self.smart_auto_submit),
        ]
    }

    fn cycle(&mut self) {
        match self.cursor {
            0 => self.spoken_punctuation = !self.spoken_punctuation,
            1 => self.filter_filler_words = !self.filter_filler_words,
            2 => self.collapse_restarts = !self.collapse_restarts,
            3 => self.repair_sentence_breaks = !self.repair_sentence_breaks,
            4 => self.format_numbers = !self.format_numbers,
            5 => self.lard_disfluency = !self.lard_disfluency,
            6 => self.punctuation_casing = !self.punctuation_casing,
            7 => self.smart_auto_submit = !self.smart_auto_submit,
            _ => return,
        }
        self.dirty_since_load = true;
        self.feedback = None;
        if self.cursor == 5 {
            self.warn_about_lard();
        }
    }

    fn start_edit(&mut self) {
        if self.cursor == toggle_count() {
            self.model_edit = Some(TextInput::new(
                self.lard_model_path.clone().unwrap_or_default(),
            ));
            return;
        }
        if self.cursor == language_row() {
            self.language_edit = Some(TextInput::new(self.language.clone()));
            return;
        }
        if self.cursor == vocab_terms_row(&self.apps, &self.replacements) {
            self.vocab_terms_edit = Some(TextInput::new(self.vocab_terms.join(", ")));
            return;
        }
        if self.cursor == vocab_file_row(&self.apps, &self.replacements) {
            self.vocab_file_edit = Some(TextInput::new(
                self.vocab_terms_file.clone().unwrap_or_default(),
            ));
            return;
        }
        let add_app = add_app_row(&self.apps);
        let first_repl = replacement_start(&self.apps);
        let (list, target, initial_key) = if self.cursor < app_start() {
            return; // toggles, not editable as text
        } else if self.cursor < add_app {
            let i = self.cursor - app_start();
            let (k, _) = self.apps[i].clone();
            (EditList::Apps, EditTarget::Existing(i), k)
        } else if self.cursor == add_app {
            (EditList::Apps, EditTarget::New, String::new())
        } else if self.cursor < add_row_index(&self.apps, &self.replacements) {
            let i = self.cursor - first_repl;
            let (k, _) = self.replacements[i].clone();
            (EditList::Replacements, EditTarget::Existing(i), k)
        } else {
            (EditList::Replacements, EditTarget::New, String::new())
        };

        self.editing = Some(ListEdit {
            list,
            target,
            phase: EditPhase::Key,
            key_buffer: String::new(),
            input: TextInput::new(initial_key),
            submit: false,
        });
    }

    fn delete_at_cursor(&mut self) {
        let add_app = add_app_row(&self.apps);
        let add_repl = add_row_index(&self.apps, &self.replacements);
        if self.cursor >= app_start() && self.cursor < add_app {
            let idx = self.cursor - app_start();
            self.apps.remove(idx);
            self.dirty_since_load = true;
            self.feedback = None;
        } else if self.cursor >= replacement_start(&self.apps) && self.cursor < add_repl {
            let idx = self.cursor - replacement_start(&self.apps);
            self.replacements.remove(idx);
            self.dirty_since_load = true;
            self.feedback = None;
        } else if self.cursor == vocab_terms_row(&self.apps, &self.replacements) {
            if !self.vocab_terms.is_empty() {
                self.vocab_terms.clear();
                self.dirty_since_load = true;
                self.feedback = None;
            }
            return;
        } else if self.cursor == vocab_file_row(&self.apps, &self.replacements) {
            if self.vocab_terms_file.is_some() {
                self.vocab_terms_file = None;
                self.dirty_since_load = true;
                self.feedback = None;
            }
            return;
        } else {
            return;
        }
        // Clamp cursor in case we removed the last entry of a list.
        let max = total_rows(&self.apps, &self.replacements).saturating_sub(1);
        if self.cursor > max {
            self.cursor = max;
        }
    }

    /// Called when the inline TextInput commits. Advances the edit phase or
    /// finalizes the entry.
    fn commit_edit(&mut self) {
        let Some(edit) = self.editing.take() else {
            return;
        };
        let buf = edit.input.buffer().to_string();
        match edit.phase {
            EditPhase::Key => {
                let trimmed = buf.trim().to_string();
                if trimmed.is_empty() {
                    // Empty key → cancel the whole flow.
                    self.feedback = None;
                    return;
                }
                let (initial_value, initial_submit) = match (edit.list, edit.target) {
                    (EditList::Apps, EditTarget::Existing(i)) => (String::new(), self.apps[i].1),
                    (EditList::Apps, EditTarget::New) => (String::new(), true),
                    (EditList::Replacements, EditTarget::Existing(i)) => {
                        (self.replacements[i].1.clone(), true)
                    }
                    (EditList::Replacements, EditTarget::New) => (String::new(), true),
                };
                self.editing = Some(ListEdit {
                    list: edit.list,
                    target: edit.target,
                    phase: EditPhase::Value,
                    key_buffer: trimmed,
                    input: TextInput::new(initial_value),
                    submit: initial_submit,
                });
            }
            EditPhase::Value => {
                let key = edit.key_buffer;
                match edit.list {
                    EditList::Apps => {
                        match edit.target {
                            EditTarget::Existing(i) => self.apps[i] = (key, edit.submit),
                            EditTarget::New => self.apps.push((key, edit.submit)),
                        }
                        self.apps.sort_by(|a, b| a.0.cmp(&b.0));
                        self.dirty_since_load = true;
                        self.feedback = None;
                    }
                    EditList::Replacements => {
                        let value = buf;
                        if value.is_empty() {
                            // Empty value is allowed but doesn't make much sense; treat
                            // as a cancel for the new-entry flow.
                            if let EditTarget::New = edit.target {
                                return;
                            }
                        }
                        match edit.target {
                            EditTarget::Existing(i) => {
                                // Key may have changed; rewrite the entry in place.
                                self.replacements[i] = (key, value);
                            }
                            EditTarget::New => {
                                self.replacements.push((key, value));
                            }
                        }
                        self.replacements.sort_by(|a, b| a.0.cmp(&b.0));
                        self.dirty_since_load = true;
                        self.feedback = None;
                    }
                }
            }
        }
    }
}

/// Write every current entry of a key/value table, then unset any original
/// key that is no longer present (deletions).
fn save_table<V>(
    ed: &mut ConfigEditor,
    table: &str,
    entries: &[(String, V)],
    original_keys: &[String],
    set: impl Fn(&mut ConfigEditor, &str, &V),
) {
    let current: std::collections::HashSet<&String> = entries.iter().map(|(k, _)| k).collect();
    for original in original_keys {
        if !current.contains(original) {
            ed.unset(table, original);
        }
    }
    for (k, v) in entries {
        set(ed, k, v);
    }
}

fn read_apps(ed: &ConfigEditor) -> Vec<AppRule> {
    ed.raw_table("output.auto_submit_apps")
        .as_ref()
        .map(apps_from_table)
        .unwrap_or_default()
}

fn apps_from_table(table: &toml_edit::Table) -> Vec<AppRule> {
    let mut out: Vec<AppRule> = table
        .iter()
        .filter_map(|(k, v)| {
            v.as_value()
                .and_then(|v| v.as_bool())
                .map(|b| (k.to_string(), b))
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn read_replacements(ed: &ConfigEditor) -> Vec<(String, String)> {
    // Walk the [text.replacements] table directly via toml_edit, since the
    // ConfigEditor accessor only returns single keyed values.
    let mut out: Vec<(String, String)> = Vec::new();
    if let Some(table) = ed.raw_table("text.replacements") {
        for (k, v) in table.iter() {
            if let Some(s) = v.as_value().and_then(|v| v.as_str()) {
                out.push((k.to_string(), s.to_string()));
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

pub fn render(f: &mut Frame, area: Rect, app: &App) {
    let Some(state) = &app.text else {
        common::render_load_error(f, area, app);
        return;
    };
    let feedback_pair = state
        .feedback
        .as_ref()
        .map(|(lvl, msg)| (*lvl, msg.as_str()));
    common::render_form_with_guidance(f, area, app, feedback_pair, &rows(state), guidance(state));
}

/// The page drawn on its own, for tests.
#[cfg(test)]
fn render_state(f: &mut Frame, area: Rect, state: &TextState) {
    let page = common::PageFrame {
        title: super::section::Section::Text.label(),
        focused: true,
        modified: Vec::new(),
        guidance_scroll: &std::cell::Cell::new(0),
    };
    common::render_page(f, area, page, &rows(state), guidance(state));
}

/// The switches' config keys, in the order of [`TextState::switches`].
const SWITCH_KEYS: [&str; 8] = [
    "text.spoken_punctuation",
    "text.filter_filler_words",
    "text.collapse_restarts",
    "text.repair_sentence_breaks",
    "text.format_numbers",
    "text.lard_disfluency",
    "text.punctuation_casing",
    "text.smart_auto_submit",
];

/// The page's rows, from its in-memory settings.
pub fn rows(state: &TextState) -> Vec<FormRowSpec> {
    let editing_row = state.editing.as_ref().map(|e| match (e.list, e.target) {
        (_, EditTarget::New) => add_target_row(state, e.list),
        (EditList::Apps, EditTarget::Existing(i)) => app_row_index(i),
        (EditList::Replacements, EditTarget::Existing(i)) => replacement_row_index(&state.apps, i),
    });
    let casing_compiled = true;

    let switches = state.switches();
    let switch_row = |i: usize| {
        let value = match (i, &state.lard_problem) {
            (5, Some(problem)) => {
                format!("{} ({})", common::on_off(switches[i].1), problem.label())
            }
            _ => common::on_off(switches[i].1),
        };
        FormRowSpec::setting(state.cursor == i, SWITCH_KEYS[i], value)
            .dimmed(i == 6 && !casing_compiled)
    };
    let model_value = match &state.model_edit {
        Some(input) => input.caret_string(),
        None => state.lard_model_path.clone().unwrap_or_else(|| {
            // Only checked while the switch is on: that is when it matters.
            match (state.lard_disfluency, &state.lard_problem) {
                (false, _) => "Default".into(),
                (true, None) => "Default (installed)".into(),
                (true, Some(problem)) => format!("Default ({})", problem.label()),
            }
        }),
    };
    let language_value = match &state.language_edit {
        Some(input) => input.caret_string(),
        None => state.language_value(),
    };

    // Drawn in display_order(): headings sit between the groups.
    let mut rows: Vec<FormRowSpec> = vec![FormRowSpec::heading("Clean up text")];
    rows.extend((0..5).map(switch_row));
    rows.push(FormRowSpec::heading("Model cleanup"));
    rows.push(switch_row(5));
    rows.push(FormRowSpec::setting(
        state.cursor == toggle_count(),
        "text.lard_model_path",
        model_value,
    ));
    rows.push(FormRowSpec::setting(
        state.cursor == language_row(),
        "text.language",
        language_value,
    ));
    rows.push(FormRowSpec::heading("Other"));
    rows.push(switch_row(6));
    rows.push(FormRowSpec::heading("Auto-submit"));
    rows.push(switch_row(7));

    for (i, (k, v)) in state.apps.iter().enumerate() {
        let row_idx = app_row_index(i);
        let value = if editing_row == Some(row_idx) {
            list_edit_value(state)
        } else if *v {
            "→ submit".to_string()
        } else {
            "→ don't submit".to_string()
        };
        rows.push(FormRowSpec::new(state.cursor == row_idx, k.clone(), value));
    }

    let add_app = add_app_row(&state.apps);
    let (add_app_label, add_app_value) = if editing_row == Some(add_app) {
        ("New app rule".to_string(), list_edit_value(state))
    } else {
        ("Add an app rule".to_string(), String::new())
    };
    rows.push(FormRowSpec::new(
        state.cursor == add_app,
        add_app_label,
        add_app_value,
    ));

    rows.push(FormRowSpec::heading("Replacements"));
    for (i, (k, v)) in state.replacements.iter().enumerate() {
        let row_idx = replacement_row_index(&state.apps, i);
        let value = if editing_row == Some(row_idx) {
            list_edit_value(state)
        } else {
            format!("→ {}", v)
        };
        rows.push(FormRowSpec::new(state.cursor == row_idx, k.clone(), value));
    }

    let add_idx = add_row_index(&state.apps, &state.replacements);
    let (add_label, add_value) = if editing_row == Some(add_idx) {
        ("New replacement".to_string(), list_edit_value(state))
    } else {
        ("Add a replacement".to_string(), String::new())
    };
    rows.push(FormRowSpec::new(
        state.cursor == add_idx,
        add_label,
        add_value,
    ));

    rows.push(FormRowSpec::heading("Vocabulary"));
    let vocab_terms_value = match &state.vocab_terms_edit {
        Some(input) => input.caret_string(),
        None if state.vocab_terms.is_empty() => common::NOT_SET.to_string(),
        None => state.vocab_terms.join(", "),
    };
    rows.push(FormRowSpec::setting(
        state.cursor == vocab_terms_row(&state.apps, &state.replacements),
        "vocabulary.terms",
        vocab_terms_value,
    ));
    let vocab_file_value = match &state.vocab_file_edit {
        Some(input) => input.caret_string(),
        None => state
            .vocab_terms_file
            .clone()
            .unwrap_or_else(|| common::NOT_SET.to_string()),
    };
    rows.push(FormRowSpec::setting(
        state.cursor == vocab_file_row(&state.apps, &state.replacements),
        "vocabulary.terms_file",
        vocab_file_value,
    ));
    rows
}

fn add_target_row(state: &TextState, list: EditList) -> usize {
    match list {
        EditList::Apps => add_app_row(&state.apps),
        EditList::Replacements => add_row_index(&state.apps, &state.replacements),
    }
}

fn list_edit_value(state: &TextState) -> String {
    let Some(edit) = state.editing.as_ref() else {
        return String::new();
    };
    match (edit.list, edit.phase) {
        (_, EditPhase::Key) => edit.input.caret_string(),
        (EditList::Apps, EditPhase::Value) => format!(
            "{} → {} (◂▸ to toggle, Enter)",
            edit.key_buffer,
            if edit.submit {
                "submit"
            } else {
                "don't submit"
            }
        ),
        (EditList::Replacements, EditPhase::Value) => {
            format!("{} → {}", edit.key_buffer, edit.input.caret_string())
        }
    }
}

/// Whether LARD is off, running, or on and skipped, with the fix.
fn lard_status(state: &TextState) -> Line<'static> {
    match (state.lard_disfluency, &state.lard_problem) {
        (false, _) => Line::from("Status: off."),
        (true, None) => Line::from("Status: on, model installed, running."),
        (true, Some(problem)) => Line::from(Span::styled(
            format!("Status: not running. {}", problem.summary()),
            theme::warn(),
        )),
    }
}

fn guidance(state: &TextState) -> Vec<Line<'static>> {
    let add_app = add_app_row(&state.apps);
    let add_repl = add_row_index(&state.apps, &state.replacements);
    let on_app_row = state.cursor >= app_start() && state.cursor < add_app;
    let on_add_app_row = state.cursor == add_app;
    let on_replacement_row =
        state.cursor >= replacement_start(&state.apps) && state.cursor < add_repl;
    let on_add_row = state.cursor == add_repl;
    let text = |s: &str| Line::from(s.to_string());
    let dim = |s: &str| Line::from(Span::styled(s.to_string(), theme::muted()));

    if let Some(edit) = state.editing.as_ref() {
        return match edit.list {
            EditList::Apps => vec![
                text(match edit.phase {
                    EditPhase::Key => "Type a window class or title pattern, then Enter.",
                    EditPhase::Value => "Use ◂▸ to choose submit or don't submit, then Enter.",
                }),
                dim("Case-insensitive substring match; longest pattern wins. Esc cancels."),
            ],
            EditList::Replacements => vec![
                text(match edit.phase {
                    EditPhase::Key => "Type the words as you say them, then Enter.",
                    EditPhase::Value => "Type what to write instead, then Enter.",
                }),
                dim("For example: vox type → voxtype, hyperland → Hyprland. Esc cancels."),
            ],
        };
    }

    match state.cursor {
        0 => vec![text(
            "Turns spoken words like \"period\", \"comma\" and \"new line\" into \
             the marks themselves. Helps smaller models that don't punctuate.",
        )],
        1 => vec![
            text("Removes fillers such as uh and um."),
            dim("The list of fillers is filler_words in the config file."),
        ],
        2 => vec![
            text("Collapses repeated phrases, stutters and \"no, I mean\" retractions."),
            dim("Off by default: it can remove words you meant."),
        ],
        3 => vec![text(
            "Joins sentences split at a pause and turns statement-shaped \
             questions back into questions.",
        )],
        4 => vec![text(
            "Writes spoken quantities, money and times as numbers.",
        )],
        5 => lard_guidance(state),
        6 => vec![
            text(
                "A separate model that adds punctuation and capitals to engines \
                 that write neither. Engines that already punctuate are left alone.",
            ),
            dim("Set its model up separately; this page doesn't check it."),
        ],
        7 => vec![
            text(
                "Ending a recording with \"submit\" removes the word and presses \
                 Enter, so you choose when to send.",
            ),
            dim("Pairs with Press Enter after set to Off on the Output page."),
        ],
        c if c == toggle_count() => lard_guidance(state),
        c if c == language_row() => {
            let mut lines = vec![
                text(
                    "The language you dictate in, for cleanup that depends on it \
                     (LARD is English only): en, en-US, pt-BR, or blank for \
                     automatic. It doesn't change transcription.",
                ),
                dim(
                    "An engine language that is set, or a model that writes only \
                     one language, wins over this.",
                ),
            ];
            // The LARD warning sends the reader here for the fix, so the
            // status belongs here whenever the stage is on.
            if state.lard_disfluency {
                lines.push(lard_status(state));
            }
            lines
        }
        _ if on_app_row => vec![
            text("Enter edits this app rule; d removes it."),
            dim("Overrides global auto_submit when the matched window is focused."),
        ],
        _ if on_add_app_row => vec![
            text("Override auto_submit for a specific app. Enter adds a rule."),
            dim("For example: slack → submit, kitty → don't submit."),
        ],
        _ if on_replacement_row => vec![
            text("Enter edits this replacement; d removes it."),
            dim("Replacements run before output and ignore case."),
        ],
        _ if on_add_row => vec![
            text("Fix words voxtype gets wrong, such as names. Enter adds one."),
            dim("For example: vox type → voxtype, github → GitHub."),
        ],
        c if c == vocab_terms_row(&state.apps, &state.replacements) => vec![
            text(
                "Unified [vocabulary] terms apply globally across all transcription \
                 engines and profiles (profile vocabularies merge on top).",
            ),
            dim(
                "Enter edits a comma-separated list (e.g. Voxtype, Hyprland, PipeWire) \
                 or JSON array; d clears.",
            ),
        ],
        c if c == vocab_file_row(&state.apps, &state.replacements) => vec![
            text(
                "Path to a JSON array of strings loaded at daemon startup. Unified \
                 [vocabulary] applies across every engine and profile.",
            ),
            dim("Example: ~/.config/voxtype/vocabulary.json. Enter edits; d clears."),
        ],
        _ => Vec::new(),
    }
}

/// The LARD switch and model path share their explanation.
fn lard_guidance(state: &TextState) -> Vec<Line<'static>> {
    let dim = |s: &str| Line::from(Span::styled(s.to_string(), theme::muted()));
    vec![
        lard_status(state),
        Line::from(
            "A small local model that removes disfluencies. English only, and \
             independent of the switches above.",
        ),
        Line::from("It needs its model: voxtype setup lard downloads and checks it."),
        dim(
            "Enter on LARD model types a path; blank uses the default. A path \
             doesn't turn LARD on or install the model.",
        ),
        dim("Model license: CC BY-SA 4.0, https://creativecommons.org/licenses/by-sa/4.0/"),
    ]
}

pub fn handle_key(app: &mut App, key: KeyEvent) -> Action {
    let state = match app.text.as_mut() {
        Some(s) => s,
        None => return Action::None,
    };

    handle_state_key(state, key)
}

fn handle_state_key(state: &mut TextState, key: KeyEvent) -> Action {
    if let Some(input) = state.model_edit.as_mut() {
        match input.handle_key(key) {
            TextInputResult::Continue => {}
            TextInputResult::Cancel => state.model_edit = None,
            TextInputResult::Commit => {
                let path = input.buffer().to_string();
                state.lard_model_path = if path.is_empty() { None } else { Some(path) };
                state.model_edit = None;
                state.dirty_since_load = true;
                state.feedback = None;
                state.warn_about_lard();
            }
        }
        return Action::None;
    }
    if let Some(input) = state.language_edit.as_mut() {
        match input.handle_key(key) {
            TextInputResult::Continue => {}
            TextInputResult::Cancel => state.language_edit = None,
            TextInputResult::Commit => {
                let typed = input.buffer().to_string();
                state.language_edit = None;
                state.commit_language(&typed);
            }
        }
        return Action::None;
    }
    if let Some(input) = state.vocab_terms_edit.as_mut() {
        match input.handle_key(key) {
            TextInputResult::Continue => {}
            TextInputResult::Cancel => state.vocab_terms_edit = None,
            TextInputResult::Commit => {
                let typed = input.buffer().trim().to_string();
                state.vocab_terms_edit = None;
                if typed.is_empty() {
                    state.vocab_terms.clear();
                    state.dirty_since_load = true;
                    state.feedback = None;
                } else if typed.starts_with('[') {
                    match serde_json::from_str::<Vec<String>>(&typed) {
                        Ok(list) => {
                            state.vocab_terms = list
                                .into_iter()
                                .map(|s| s.trim().to_string())
                                .filter(|s| !s.is_empty())
                                .collect();
                            state.dirty_since_load = true;
                            state.feedback = None;
                        }
                        Err(e) => {
                            state.feedback =
                                Some((FeedbackLevel::Err, format!("Invalid JSON term list: {e}")));
                        }
                    }
                } else {
                    state.vocab_terms = typed
                        .split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .collect();
                    state.dirty_since_load = true;
                    state.feedback = None;
                }
            }
        }
        return Action::None;
    }
    if let Some(input) = state.vocab_file_edit.as_mut() {
        match input.handle_key(key) {
            TextInputResult::Continue => {}
            TextInputResult::Cancel => state.vocab_file_edit = None,
            TextInputResult::Commit => {
                let typed = input.buffer().trim().to_string();
                state.vocab_file_edit = None;
                state.vocab_terms_file = (!typed.is_empty()).then_some(typed);
                state.dirty_since_load = true;
                state.feedback = None;
            }
        }
        return Action::None;
    }
    if state.editing.is_some() {
        return handle_edit_key(state, key);
    }

    match key.code {
        KeyCode::Up | KeyCode::Char('k') => {
            state.move_field(-1);
            Action::None
        }
        KeyCode::Down | KeyCode::Char('j') => {
            state.move_field(1);
            Action::None
        }
        KeyCode::Left
        | KeyCode::Right
        | KeyCode::Char('h')
        | KeyCode::Char('l')
        | KeyCode::Char(' ') => {
            state.cycle();
            Action::None
        }
        KeyCode::Enter | KeyCode::Char('i') => {
            // Enter on toggles flips them; on replacement rows starts edit.
            if state.cursor < toggle_count() {
                state.cycle();
            } else {
                state.start_edit();
            }
            Action::None
        }
        KeyCode::Char('d') | KeyCode::Delete => {
            state.delete_at_cursor();
            Action::None
        }
        KeyCode::Char('s') => state.save(),
        KeyCode::Char('r') => {
            state.reset();
            Action::None
        }
        _ => Action::None,
    }
}

fn handle_edit_key(state: &mut TextState, key: KeyEvent) -> Action {
    let Some(editing) = state.editing.as_mut() else {
        return Action::None;
    };

    // The app-rule value phase is a bool selector, not a text input.
    if editing.list == EditList::Apps && editing.phase == EditPhase::Value {
        match key.code {
            KeyCode::Enter => state.commit_edit(),
            KeyCode::Esc => state.editing = None,
            KeyCode::Left | KeyCode::Right | KeyCode::Char('h') | KeyCode::Char('l') => {
                editing.submit = !editing.submit;
            }
            _ => {}
        }
        return Action::None;
    }

    match editing.input.handle_key(key) {
        TextInputResult::Continue => Action::None,
        TextInputResult::Commit => {
            state.commit_edit();
            Action::None
        }
        TextInputResult::Cancel => {
            state.editing = None;
            Action::None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switches_persist_independently_without_rewriting_siblings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let source = "# keep top\nengine = 'cohere'\n[cohere]\nmodel = 'legacy-onnx'\n[text]\n# keep fillers\nfilter_filler_words = false # user choice\ncollapse_restarts = false\nrepair_sentence_breaks = false\nformat_numbers = false\nlard_disfluency = false\npunctuation_casing = false\nspoken_punctuation = false\nsmart_auto_submit = false\nlard_model_path = '/missing/model.vxdf'\n[text.replacements]\n'vox type' = 'VoxType'\n";
        let keys = [
            "spoken_punctuation",
            "filter_filler_words",
            "collapse_restarts",
            "repair_sentence_breaks",
            "format_numbers",
            "lard_disfluency",
            "punctuation_casing",
            "smart_auto_submit",
        ];
        for (row, changed) in keys.iter().enumerate() {
            std::fs::write(&path, source).unwrap();
            let mut ed = ConfigEditor::load_from_path(path.clone()).unwrap();
            let mut state = TextState::from_editor(&ed).unwrap();
            state.cursor = row;
            state.cycle();
            state.save_with_editor(&mut ed);
            let saved = std::fs::read_to_string(&path).unwrap();
            let doc: toml::Value = saved.parse().unwrap();
            for key in keys {
                let expected = key == *changed;
                assert_eq!(
                    doc["text"][key].as_bool(),
                    Some(expected),
                    "row {row}: {key}"
                );
            }
            assert!(saved.contains("# keep top"));
            assert!(saved.contains("# keep fillers"));
            assert_eq!(doc["cohere"]["model"].as_str(), Some("legacy-onnx"));
            assert_eq!(
                doc["text"]["lard_model_path"].as_str(),
                Some("/missing/model.vxdf")
            );
        }
    }

    #[test]
    fn model_path_keyboard_edit_is_not_a_replacement_or_activation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let source =
            "[text]\nlard_disfluency = false\n[text.replacements]\n'vox type' = 'VoxType'\n";
        std::fs::write(&path, source).unwrap();
        let mut ed = ConfigEditor::load_from_path(path.clone()).unwrap();
        let mut state = TextState::from_editor(&ed).unwrap();
        state.cursor = 8;
        handle_state_key(&mut state, KeyCode::Enter.into());
        handle_state_key(
            &mut state,
            KeyEvent::new(KeyCode::Char('u'), crossterm::event::KeyModifiers::CONTROL),
        );
        for ch in "/missing/new.vxdf".chars() {
            handle_state_key(&mut state, KeyCode::Char(ch).into());
        }
        handle_state_key(&mut state, KeyCode::Enter.into());
        state.save_with_editor(&mut ed);
        let saved: toml::Value = std::fs::read_to_string(&path).unwrap().parse().unwrap();
        assert_eq!(
            saved["text"]["lard_model_path"].as_str(),
            Some("/missing/new.vxdf")
        );
        assert_eq!(saved["text"]["lard_disfluency"].as_bool(), Some(false));
        assert_eq!(
            saved["text"]["replacements"]["vox type"].as_str(),
            Some("VoxType")
        );
    }

    #[test]
    fn inline_replacements_are_listed_and_kept_on_save() {
        // The TUI read `[text.replacements]` only as a standard table, so an
        // inline one showed as empty and the first save replaced it.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let source = "[text]\nreplacements = { \"cone ogres\" = \"CODEOWNERS\", \"vox type\" = \"Voxtype\" }\n";
        std::fs::write(&path, source).unwrap();
        let mut ed = ConfigEditor::load_from_path(path.clone()).unwrap();
        let mut state = TextState::from_editor(&ed).unwrap();
        assert_eq!(
            state.replacements,
            vec![
                ("cone ogres".to_string(), "CODEOWNERS".to_string()),
                ("vox type".to_string(), "Voxtype".to_string()),
            ]
        );

        state
            .replacements
            .push(("inovara".to_string(), "Enovara".to_string()));
        state.replacements.retain(|(k, _)| k != "cone ogres");
        state.save_with_editor(&mut ed);
        let saved = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            saved,
            "[text]\nreplacements = { \"vox type\" = \"Voxtype\", inovara = \"Enovara\" }\n"
        );
    }

    #[test]
    fn unchanged_save_preserves_omissions_and_file_bytes() {
        for source in ["# absent text\nengine = 'cohere'\n", "# old config\n[text]\nsmart_auto_submit = false # submit\n[text.replacements]\n'vox type' = 'VoxType' # keep spelling\n"] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("config.toml");
            std::fs::write(&path, source).unwrap();
            let mut ed = ConfigEditor::load_from_path(path.clone()).unwrap();
            let mut state = TextState::from_editor(&ed).unwrap();
            let expected: crate::config::Config = toml::from_str(source).unwrap();
            assert_eq!(state.filter_filler_words, expected.text.filter_filler_words);
            assert!(!state.collapse_restarts);
            assert!(!state.lard_disfluency);
            state.save_with_editor(&mut ed);
            assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
            state.cursor = 7;
            state.cycle();
            state.save_with_editor(&mut ed);
            let saved = std::fs::read_to_string(&path).unwrap();
            let doc: toml::Value = saved.parse().unwrap();
            assert_eq!(doc["text"].as_table().unwrap().len(), if source.contains("replacements") { 2 } else { 1 });
            assert!(!saved.contains("lard_disfluency"));
            assert!(!saved.contains("filter_filler_words"));
        }
    }

    #[test]
    fn changed_values_preserve_inline_comments() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            "[text]\nfilter_filler_words = false # keep user explanation\n",
        )
        .unwrap();
        let mut ed = ConfigEditor::load_from_path(path.clone()).unwrap();
        let mut state = TextState::from_editor(&ed).unwrap();
        state.cursor = 1;
        state.cycle();
        state.save_with_editor(&mut ed);
        assert!(std::fs::read_to_string(&path)
            .unwrap()
            .contains("true # keep user explanation"));
    }

    #[test]
    fn cleanup_title_and_opt_in_are_visible() {
        assert_eq!(super::super::section::Section::Text.label(), "Text cleanup");
        for spec in crate::config::schema::scalar_keys().filter(|s| s.key.starts_with("text.")) {
            assert_eq!(spec.section, "Text cleanup");
        }
        let dir = tempfile::tempdir().unwrap();
        let ed = ConfigEditor::load_from_path(dir.path().join("config.toml")).unwrap();
        let state = TextState::from_editor(&ed).unwrap();
        let backend = ratatui::backend::TestBackend::new(140, 30);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();
        terminal
            .draw(|f| render_state(f, f.area(), &state))
            .unwrap();
        let screen = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect::<String>();
        assert!(screen.contains("Text cleanup"));
        assert!(screen.contains("LARD disfluency cleanup"));
        assert!(screen.contains("Clean up text"));
    }

    fn screen_of(state: &TextState) -> String {
        let backend = ratatui::backend::TestBackend::new(160, 40);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();
        terminal.draw(|f| render_state(f, f.area(), state)).unwrap();
        terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect::<String>()
    }

    /// Turning LARD on with nothing to load still flips the switch, but the
    /// form says so at once: in the row, on the feedback line and in the help.
    #[test]
    fn enabling_lard_without_a_model_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            "engine = 'whisper'\n[whisper]\nlanguage = 'en'\n[text]\nlard_model_path = '/nonexistent/voxtype-test/lard.vxdf'\n",
        )
        .unwrap();
        let ed = ConfigEditor::load_from_path(path).unwrap();
        let mut state = TextState::from_editor(&ed).unwrap();
        assert_eq!(state.lard_problem, None, "off: nothing to report");
        assert!(!screen_of(&state).contains("model not installed"));

        state.cursor = 5;
        state.cycle();
        assert!(state.lard_disfluency);
        let (level, message) = state.feedback.clone().expect("a warning");
        assert_eq!(level, FeedbackLevel::Warn);
        assert!(message.contains("/nonexistent/voxtype-test/lard.vxdf"));
        let screen = screen_of(&state);
        assert!(screen.contains("On (model not installed)"), "{screen}");
        assert!(screen.contains("Status: not running."));

        // Off again: the report goes with it.
        state.cycle();
        assert_eq!(state.lard_problem, None);
        assert_eq!(state.feedback, None);
        assert!(!screen_of(&state).contains("model not installed"));
    }

    #[test]
    fn lard_status_follows_the_model_path_and_the_language() {
        let model = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(crate::setup::lard::SOURCE_TREE_PATH);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            format!(
                "engine = 'whisper'\n[whisper]\nlanguage = 'en'\n[text]\nlard_disfluency = true\nlard_model_path = {:?}\n",
                model.to_string_lossy()
            ),
        )
        .unwrap();
        let ed = ConfigEditor::load_from_path(path.clone()).unwrap();
        let mut state = TextState::from_editor(&ed).unwrap();
        assert_eq!(state.lard_problem, None);
        state.cursor = 5;
        assert!(screen_of(&state).contains("Status: on, model installed, running."));

        // Point the path somewhere empty through the inline editor.
        state.cursor = toggle_count();
        state.start_edit();
        let input = state.model_edit.as_mut().unwrap();
        *input = TextInput::new("/nonexistent/voxtype-test/lard.vxdf".to_string());
        handle_state_key(&mut state, KeyEvent::from(KeyCode::Enter));
        assert!(matches!(
            state.lard_problem,
            Some(crate::setup::lard::Problem::ModelMissing { custom: true, .. })
        ));
        assert_eq!(state.feedback.as_ref().unwrap().0, FeedbackLevel::Warn);

        // A multilingual model on automatic detection keeps the stage from
        // running whatever the LARD model, and the form reports that instead.
        std::fs::write(
            &path,
            format!(
                "engine = 'whisper'\n[whisper]\nmodel = 'large-v3'\nlanguage = 'auto'\n[text]\nlard_disfluency = true\nlard_model_path = {:?}\n",
                model.to_string_lossy()
            ),
        )
        .unwrap();
        let ed = ConfigEditor::load_from_path(path).unwrap();
        let state = TextState::from_editor(&ed).unwrap();
        assert!(matches!(
            state.lard_problem,
            Some(crate::setup::lard::Problem::NotEnglish(
                crate::setup::lard::NotEnglish::Undeclared { .. }
            ))
        ));
        assert!(screen_of(&state).contains("On (language not declared)"));
    }

    fn type_into_language_row(state: &mut TextState, text: &str) {
        state.cursor = language_row();
        handle_state_key(state, KeyCode::Enter.into());
        handle_state_key(
            state,
            KeyEvent::new(KeyCode::Char('u'), crossterm::event::KeyModifiers::CONTROL),
        );
        for ch in text.chars() {
            handle_state_key(state, KeyCode::Char(ch).into());
        }
        handle_state_key(state, KeyCode::Enter.into());
    }

    /// The form is where a Parakeet user says "I dictate in English": the
    /// row takes a code, LARD's status follows it before saving, and saving
    /// writes `text.language` and nothing else.
    #[test]
    fn declaring_the_dictation_language_gets_lard_running() {
        let model = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(crate::setup::lard::SOURCE_TREE_PATH);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let source = format!(
            "engine = 'parakeet' # keep\n[parakeet]\nmodel = 'parakeet-tdt-0.6b-v3'\n[text]\nlard_disfluency = true\nlard_model_path = {:?}\n",
            model.to_string_lossy()
        );
        std::fs::write(&path, &source).unwrap();
        let mut ed = ConfigEditor::load_from_path(path.clone()).unwrap();
        let mut state = TextState::from_editor(&ed).unwrap();
        assert_eq!(state.language, "auto");
        assert!(state.lard_problem.is_some());
        state.cursor = language_row();
        let screen = screen_of(&state);
        assert!(screen.contains("Automatic (not known)"), "{screen}");
        assert!(screen.contains("Status: not running."), "{screen}");
        // The help pane wraps, so read the fix from its lines.
        let help: String = guidance(&state)
            .iter()
            .flat_map(|line| line.spans.iter().map(|span| span.content.as_ref()))
            .collect();
        assert!(
            help.contains("declare it: voxtype config set text.language en"),
            "{help}"
        );

        // Not a language code: refused, nothing changes.
        type_into_language_row(&mut state, "english");
        assert_eq!(state.language, "auto");
        assert_eq!(state.feedback.as_ref().unwrap().0, FeedbackLevel::Err);
        assert!(!state.dirty_since_load);

        type_into_language_row(&mut state, "EN");
        assert_eq!(state.language, "en");
        assert_eq!(state.lard_problem, None);
        assert_eq!(state.feedback, None);
        let screen = screen_of(&state);
        assert!(screen.contains("Status: on, model installed, running."));

        state.save_with_editor(&mut ed);
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains("engine = 'parakeet' # keep"));
        let config: crate::config::Config = toml::from_str(&saved).unwrap();
        assert_eq!(config.text.language, "en");
        assert_eq!(config.text_language(), Some("en"));

        // Blank goes back to auto and takes the key out of the file again.
        type_into_language_row(&mut state, "");
        assert_eq!(state.language, "auto");
        assert!(state.lard_problem.is_some());
        state.save_with_editor(&mut ed);
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains("engine = 'parakeet' # keep"));
        let doc: toml::Value = saved.parse().unwrap();
        assert!(doc["text"].get("language").is_none(), "{saved}");
        assert_eq!(doc["text"]["lard_disfluency"].as_bool(), Some(true));
    }

    /// The row never shows a declaration as if it were in effect when the
    /// engine or the model already answers the question.
    #[test]
    fn language_row_says_what_cleanup_makes_of_it() {
        let value_for = |source: &str| {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("config.toml");
            std::fs::write(&path, source).unwrap();
            let ed = ConfigEditor::load_from_path(path).unwrap();
            TextState::from_editor(&ed).unwrap().language_value()
        };
        assert_eq!(
            value_for("[whisper]\nmodel = 'large-v3'\nlanguage = 'fr'\n"),
            "Automatic (fr, from whisper.language)"
        );
        assert_eq!(
            value_for("[whisper]\nmodel = 'base.en'\nlanguage = 'auto'\n"),
            "Automatic (en, the model's only language)"
        );
        assert_eq!(
            value_for("[whisper]\nmodel = 'large-v3'\nlanguage = 'auto'\n"),
            "Automatic (not known)"
        );
        assert_eq!(
            value_for(
                "[whisper]\nmodel = 'large-v3'\nlanguage = 'auto'\n[text]\nlanguage = 'en'\n"
            ),
            "en"
        );
        assert_eq!(
            value_for("[whisper]\nmodel = 'large-v3'\nlanguage = 'fr'\n[text]\nlanguage = 'en'\n"),
            "en (unused: whisper.language is fr)"
        );
        assert_eq!(
            value_for(
                "engine = 'moonshine'\n[moonshine]\nmodel = 'base-ja'\n[text]\nlanguage = 'en'\n"
            ),
            "en (unused: the model only writes ja)"
        );
        assert_eq!(
            value_for(
                "[whisper]\nmodel = 'large-v3'\nlanguage = ['fr', 'de']\n[text]\nlanguage = 'en'\n"
            ),
            "en (unused: whisper.language leaves it out)"
        );
        assert_eq!(
            value_for("[text]\nlanguage = 'english'\n"),
            "english (not a language code, ignored)"
        );
    }

    #[test]
    fn model_edit_swallows_global_shortcuts() {
        let dir = tempfile::tempdir().unwrap();
        let ed = ConfigEditor::load_from_path(dir.path().join("config.toml")).unwrap();
        let mut state = TextState::from_editor(&ed).unwrap();
        state.cursor = 8;
        state.start_edit();
        let mut app = App::new(false);
        app.current_section = super::super::section::Section::Text;
        app.text = Some(state);
        assert!(
            app.is_editing(),
            "q, Tab and Esc must reach the path input, not global navigation"
        );
    }

    #[test]
    fn navigation_scrolls_to_replacements_and_add_row() {
        let dir = tempfile::tempdir().unwrap();
        let ed = ConfigEditor::load_from_path(dir.path().join("config.toml")).unwrap();
        let mut state = TextState::from_editor(&ed).unwrap();
        state.replacements = (0..30)
            .map(|i| (format!("word{i}"), format!("Value{i}")))
            .collect();
        // Up from the first switch wraps to the last row (Vocabulary file).
        handle_state_key(&mut state, KeyCode::Up.into());
        assert_eq!(
            state.cursor,
            vocab_file_row(&state.apps, &state.replacements)
        );
        // Move to Add a replacement and verify it scrolls into view.
        state.cursor = add_row_index(&state.apps, &state.replacements);
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(110, 18)).unwrap();
        terminal
            .draw(|f| render_state(f, f.area(), &state))
            .unwrap();
        let screen = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect::<String>();
        assert!(
            screen.contains("Add a replacement"),
            "selected Add row scrolled out: {screen}"
        );
        handle_state_key(&mut state, KeyCode::Enter.into());
        for c in "new key".chars() {
            handle_state_key(&mut state, KeyCode::Char(c).into());
        }
        handle_state_key(&mut state, KeyCode::Enter.into());
        for c in "new value".chars() {
            handle_state_key(&mut state, KeyCode::Char(c).into());
        }
        handle_state_key(&mut state, KeyCode::Enter.into());
        assert!(state
            .replacements
            .contains(&("new key".into(), "new value".into())));
        state.cursor = replacement_start(&state.apps);
        let before = state.replacements.len();
        handle_state_key(&mut state, KeyCode::Delete.into());
        assert_eq!(state.replacements.len(), before - 1);
        state.cursor = vocab_file_row(&state.apps, &state.replacements);
        handle_state_key(&mut state, KeyCode::Down.into());
        assert_eq!(state.cursor, 0);
    }

    /// ↑↓ visit every row once, in the order they're drawn.
    #[test]
    fn arrows_follow_the_drawn_order() {
        let dir = tempfile::tempdir().unwrap();
        let ed = ConfigEditor::load_from_path(dir.path().join("config.toml")).unwrap();
        let mut state = TextState::from_editor(&ed).unwrap();
        state.replacements = vec![("vox".into(), "Vox".into())];
        let drawn: Vec<usize> = (0..total_rows(&state.apps, &state.replacements))
            .map(|_| {
                let at = state.cursor;
                state.move_field(1);
                at
            })
            .collect();
        assert_eq!(state.cursor, 0, "wraps back to the top");
        assert_eq!(drawn, display_order(&state.apps, &state.replacements));
        let focused: Vec<String> = drawn
            .iter()
            .map(|&c| {
                state.cursor = c;
                rows(&state)
                    .into_iter()
                    .find(|r| r.focused)
                    .map(|r| r.label)
                    .unwrap()
            })
            .collect();
        let mut drawn_labels: Vec<String> = rows(&state)
            .into_iter()
            .filter(|r| !r.heading)
            .map(|r| r.label)
            .collect();
        drawn_labels.dedup();
        assert_eq!(focused, drawn_labels);
    }

    #[test]
    fn switch_keys_follow_the_switch_order() {
        let dir = tempfile::tempdir().unwrap();
        let ed = ConfigEditor::load_from_path(dir.path().join("config.toml")).unwrap();
        let state = TextState::from_editor(&ed).unwrap();
        for ((field, _), key) in state.switches().into_iter().zip(SWITCH_KEYS) {
            assert_eq!(key, format!("text.{field}"));
        }
    }

    #[test]
    fn cleanup_controls_precede_model_path_and_replacements() {
        assert_eq!(
            toggle_count(),
            8,
            "five deterministic stages, LARD, learned casing, submit"
        );
        assert_eq!(
            add_app_row(&[]),
            10,
            "model path and dictation language are editable rows, not toggles"
        );
        assert_eq!(add_row_index(&[], &[]), 11);
        // +2 for unified [vocabulary] (terms and terms_file)
        assert_eq!(total_rows(&[], &[("vox".into(), "Vox".into())]), 15);
        assert_eq!(
            total_rows(&[("slack".into(), true)], &[("vox".into(), "Vox".into())]),
            16
        );
    }

    #[test]
    fn unified_vocabulary_terms_and_file_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "[text]\nspoken_punctuation = false\n").unwrap();
        let mut ed = ConfigEditor::load_from_path(path.clone()).unwrap();
        let mut state = TextState::from_editor(&ed).unwrap();

        // Edit vocabulary.terms via keyboard
        state.cursor = vocab_terms_row(&state.apps, &state.replacements);
        assert!(line_text(&guidance(&state)).contains("all transcription engines and profiles"));
        handle_state_key(&mut state, KeyCode::Enter.into());
        for ch in "Voxtype, Hyprland, PipeWire".chars() {
            handle_state_key(&mut state, KeyCode::Char(ch).into());
        }
        handle_state_key(&mut state, KeyCode::Enter.into());
        assert_eq!(state.vocab_terms, vec!["Voxtype", "Hyprland", "PipeWire"]);

        // Edit vocabulary.terms_file via keyboard
        state.cursor = vocab_file_row(&state.apps, &state.replacements);
        handle_state_key(&mut state, KeyCode::Enter.into());
        for ch in "~/.config/voxtype/vocab.json".chars() {
            handle_state_key(&mut state, KeyCode::Char(ch).into());
        }
        handle_state_key(&mut state, KeyCode::Enter.into());
        assert_eq!(
            state.vocab_terms_file.as_deref(),
            Some("~/.config/voxtype/vocab.json")
        );

        state.save_with_editor(&mut ed);
        let saved = std::fs::read_to_string(&path).unwrap();
        let cfg: crate::config::Config = toml::from_str(&saved).unwrap();
        assert_eq!(
            cfg.vocabulary.terms,
            vec!["Voxtype", "Hyprland", "PipeWire"]
        );
        assert_eq!(
            cfg.vocabulary.terms_file.as_deref(),
            Some(std::path::Path::new("~/.config/voxtype/vocab.json"))
        );

        // Delete terms_file with 'd' and save -> unsets key
        state.cursor = vocab_file_row(&state.apps, &state.replacements);
        handle_state_key(&mut state, KeyCode::Char('d').into());
        state.save_with_editor(&mut ed);
        let doc: toml::Value = std::fs::read_to_string(&path).unwrap().parse().unwrap();
        assert!(doc["vocabulary"].get("terms_file").is_none());
    }

    fn line_text(lines: &[Line<'_>]) -> String {
        lines
            .iter()
            .flat_map(|line| line.spans.iter())
            .map(|span| span.content.as_ref())
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn test_apps_from_table_parses_bools_and_sorts() {
        let toml = "[output.auto_submit_apps]\nslack = true\nkitty = false\nbad = \"x\"\n";
        let doc: toml_edit::DocumentMut = toml.parse().unwrap();
        let table = doc["output"]["auto_submit_apps"].as_table().unwrap();
        assert_eq!(
            apps_from_table(table),
            vec![("kitty".to_string(), false), ("slack".to_string(), true)]
        );
    }
}
