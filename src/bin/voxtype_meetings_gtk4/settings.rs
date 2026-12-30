//! The settings window, for desktops without the Omarchy shell.
//!
//! A third renderer of the config schema, beside `voxtype configure` and the
//! Omarchy panel. It reads `voxtype config schema --json` from the voxtype
//! CLI and writes every change through `voxtype config set|unset`, so a new
//! setting appears here without work in this file. What each key becomes is
//! worked out in `voxtype::settings_view`; this file only draws it.
//!
//! Plain GTK4 widgets, no libadwaita: colours and fonts come from the
//! system theme, and every control is reachable with the keyboard and
//! labelled for screen readers.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::{BufRead, BufReader, Write as _};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

use gtk4::accessible::{Property, Relation};
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use serde_json::Value as Json;
use voxtype::settings_view::{
    self as sv, Binding, Control, Desktop, Dictation, FirstRun, KeyEntry, Progress, Provider,
    ProviderKind, Schema, SetupView, Write,
};

const APP_ID: &str = "io.voxtype.Settings";
/// Overrides the voxtype CLI the window runs, for tests.
const CLI_ENV: &str = "VOXTYPE_SETTINGS_CLI";
/// How long a number must stay put before it is written.
const SPIN_SETTLE: Duration = Duration::from_millis(600);
/// How often the window asks which setup the running voxtype uses.
const IN_USE_POLL: Duration = Duration::from_secs(5);

const CSS: &str = "
.settings-sidebar row { padding: 6px 12px; }
.settings-page { padding: 18px 24px 24px 24px; }
.settings-page-title { font-size: 140%; font-weight: bold; }
.settings-row { padding: 10px 0; border-bottom: 1px solid alpha(currentColor, 0.08); }
.settings-label { font-weight: bold; }
.settings-dim { opacity: 0.7; font-size: 92%; }
.settings-error { color: @error_color; font-size: 92%; }
.settings-urgent { color: @error_color; }
.settings-notice { color: @warning_color; font-size: 92%; }
.settings-card { border: 1px solid alpha(currentColor, 0.15); border-radius: 8px; padding: 14px; background-color: alpha(currentColor, 0.03); }
.settings-card.accent { border-color: alpha(@theme_selected_bg_color, 0.6); }
.settings-heading { font-size: 85%; font-weight: bold; letter-spacing: 1px; opacity: 0.8; }
.settings-badge { color: @theme_selected_bg_color; font-size: 85%; font-weight: bold; }
.settings-banner { padding: 8px 16px; background-color: alpha(@theme_selected_bg_color, 0.18); border-bottom: 1px solid alpha(@theme_selected_bg_color, 0.4); }
.settings-code { font-family: monospace; font-size: 92%; padding: 6px; border-radius: 4px; background-color: alpha(currentColor, 0.06); }
.settings-tile { padding: 10px; }
.settings-first-run-title { font-size: 180%; font-weight: bold; }
";

// ------------------------------------------------------------ the CLI

#[derive(Clone, Debug)]
struct Cli {
    exe: PathBuf,
    config: Option<PathBuf>,
}

#[derive(Debug, Default)]
struct Output {
    ok: bool,
    stdout: String,
    stderr: String,
}

impl Output {
    /// The first thing worth showing from a failed command.
    fn error_line(&self) -> String {
        let pick = |s: &str| {
            s.lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .map(|l| l.trim_start_matches("error:").trim().to_string())
        };
        pick(&self.stderr)
            .or_else(|| pick(&self.stdout))
            .unwrap_or_else(|| "voxtype reported an error.".into())
    }
}

impl Cli {
    fn find(config: Option<PathBuf>) -> Self {
        use voxtype::osd::frontend::{OsdProbe, SystemProbe};
        let exe = std::env::var_os(CLI_ENV)
            .map(PathBuf::from)
            .or_else(|| SystemProbe.find_voxtype_binary("voxtype"))
            .unwrap_or_else(|| PathBuf::from("voxtype"));
        Cli { exe, config }
    }

    fn command(&self, args: &[String]) -> Command {
        let mut command = Command::new(&self.exe);
        if let Some(path) = &self.config {
            command.arg("--config").arg(path);
        }
        command.args(args).stdin(Stdio::null());
        command
    }

    fn run_blocking(&self, args: &[String], stdin: Option<&str>) -> Output {
        let mut command = self.command(args);
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        if stdin.is_some() {
            command.stdin(Stdio::piped());
        }
        let child = match command.spawn() {
            Ok(child) => child,
            Err(e) => {
                return Output {
                    ok: false,
                    stdout: String::new(),
                    stderr: format!("Could not run {}: {e}", self.exe.display()),
                }
            }
        };
        let mut child = child;
        if let (Some(text), Some(mut pipe)) = (stdin, child.stdin.take()) {
            let _ = pipe.write_all(text.as_bytes());
        }
        match child.wait_with_output() {
            Ok(out) => Output {
                ok: out.status.success(),
                stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
                stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
            },
            Err(e) => Output {
                ok: false,
                stdout: String::new(),
                stderr: e.to_string(),
            },
        }
    }

    /// Run off the GTK main loop.
    async fn run(&self, args: Vec<String>, stdin: Option<String>) -> Output {
        let cli = self.clone();
        gio::spawn_blocking(move || cli.run_blocking(&args, stdin.as_deref()))
            .await
            .unwrap_or_default()
    }

    async fn json(&self, args: &[&str]) -> Option<Json> {
        let out = self
            .run(args.iter().map(|s| s.to_string()).collect(), None)
            .await;
        if !out.ok {
            return None;
        }
        serde_json::from_str(out.stdout.trim()).ok()
    }
}

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|s| s.to_string()).collect()
}

// ------------------------------------------------------------ launch

#[derive(Debug, Default, Clone)]
struct Launch {
    config: Option<PathBuf>,
    section: Option<String>,
    setup: Option<SetupView>,
}

fn parse_launch(args: &[String], cwd: Option<PathBuf>) -> Result<Launch, String> {
    let mut l = Launch::default();
    let mut it = args.iter().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--config" => {
                let p = PathBuf::from(it.next().ok_or("--config needs a path")?);
                l.config = Some(if p.is_absolute() {
                    p
                } else {
                    cwd.clone()
                        .ok_or("Cannot resolve relative --config: invocation working directory is unavailable")?
                        .join(p)
                });
            }
            "--section" => l.section = it.next().cloned(),
            "--setup" => {
                l.setup = match it.next().map(String::as_str) {
                    Some("cloud") => Some(SetupView::Cloud),
                    Some("local") => Some(SetupView::Local),
                    _ => return Err("--setup takes local or cloud".into()),
                }
            }
            _ => {}
        }
    }
    Ok(l)
}

// ------------------------------------------------------------ state

#[derive(Default)]
struct Data {
    schema: Option<Schema>,
    schema_error: String,
    secrets: Vec<Json>,
    baseline: Option<BTreeMap<String, Json>>,
    compiled: HashMap<String, bool>,
    credentials: HashMap<String, String>,
    /// `info engines --json`, in the CLI's order.
    engines: Vec<sv::EngineDetails>,
    /// Engines `voxtype keys set` accepts (`keys status --json` ids).
    key_file_engines: Vec<String>,
    /// Unified VoxASR local model catalog parsed from `info models --json`.
    catalog: sv::LocalModelCatalog,
    /// Optional `setup migrate --json` payload for retired 1.x migration notice.
    upgrade_status: Option<Json>,
    devices: Vec<String>,
    styles: Vec<String>,
    first_run: Option<FirstRun>,
    first_run_dismissed: bool,
    first_run_language: String,
    first_run_loading: bool,
    recommend: Option<sv::RecommendInfo>,
    health: Option<sv::HealthView>,
    health_reviews: HashMap<String, Json>,
    health_notice: String,
    health_error: String,
    health_busy: bool,
    binary_cleanup_result: Option<Json>,
    bindings: BTreeMap<String, Vec<Binding>>,
    hypr_lua: bool,
    daemon_running: bool,
    /// The setup a running voxtype dictates with now, per `status`.
    active: Option<sv::ActiveSetup>,
    /// Hosted Voxtype Cloud status (gated on `cloud-trial` CLI feature).
    hosted_status: Option<sv::HostedCloudStatus>,
    hosted_error: String,
    hosted_busy: bool,
    hosted_restart_required: bool,
}

struct View {
    section: String,
    setup: SetupView,
    query: String,
    /// Selected model family filter on the Local page (`None` defaults to the
    /// configured model's family, or `"all"` when none/retired).
    selected_family: Option<String>,
    pending_cloud_flip: bool,
    source_notice: String,
    copy_notice: String,
    /// Until the first schema read: open the Engine page on the setup
    /// dictation uses, unless the launch asked for one.
    setup_from_source: bool,
    /// Providers whose key help or settings are open.
    open_keys: std::collections::HashSet<String>,
    open_settings: std::collections::HashSet<String>,
    /// Providers whose key help was closed by hand (the current provider
    /// with a missing key opens it by default).
    closed_keys: std::collections::HashSet<String>,
}

struct Job {
    /// The key an error is shown under.
    tag: String,
    args: Vec<String>,
    stdin: Option<String>,
}

struct Download {
    child: std::process::Child,
    pct: Option<f64>,
    file: String,
    first_run: bool,
    model: String,
    error: Option<String>,
}

struct App {
    window: gtk4::ApplicationWindow,
    cli: Cli,
    desktop: Desktop,
    stack: gtk4::Stack,
    sidebar: gtk4::ListBox,
    content: gtk4::Box,
    scroller: gtk4::ScrolledWindow,
    first_run_box: gtk4::Box,
    search: gtk4::SearchEntry,
    banner: gtk4::Box,
    banner_label: gtk4::Label,
    banner_restart: gtk4::Button,
    status: gtk4::Label,
    /// The window header's line saying which setup dictation uses now.
    header_in_use: gtk4::Label,
    data: RefCell<Data>,
    view: RefCell<View>,
    errors: RefCell<HashMap<String, String>>,
    /// Warnings from writes that succeeded, by key.
    notices: RefCell<HashMap<String, String>>,
    queue: RefCell<VecDeque<Job>>,
    writing: Cell<bool>,
    restarting: Cell<bool>,
    restart_message: RefCell<String>,
    download: RefCell<Option<Download>>,
    /// Bumped on every edit, so a spin button's delayed write knows it is
    /// still the latest.
    edit_serial: Cell<u64>,
    /// Set once the first full read has drawn the window.
    loaded: Cell<bool>,
    /// The `key:<id>` tag of a key being saved, for the Saving label.
    saving_key: RefCell<Option<String>>,
    sections_shown: RefCell<Vec<String>>,
}

type Shared = Rc<App>;

// ------------------------------------------------------------ small widgets

fn text(s: &str) -> gtk4::Label {
    let l = gtk4::Label::new(Some(s));
    l.set_xalign(0.0);
    l.set_wrap(true);
    l.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
    l
}

fn dim(s: &str) -> gtk4::Label {
    let l = text(s);
    l.add_css_class("settings-dim");
    l
}

fn heading(s: &str) -> gtk4::Label {
    let l = text(&s.to_uppercase());
    l.add_css_class("settings-heading");
    l
}

fn vbox(spacing: i32) -> gtk4::Box {
    gtk4::Box::new(gtk4::Orientation::Vertical, spacing)
}

fn hbox(spacing: i32) -> gtk4::Box {
    gtk4::Box::new(gtk4::Orientation::Horizontal, spacing)
}

fn card() -> gtk4::Box {
    let b = vbox(10);
    b.add_css_class("settings-card");
    b
}

fn labelled(widget: &impl IsA<gtk4::Accessible>, label: &gtk4::Label, help: Option<&gtk4::Label>) {
    widget.update_relation(&[Relation::LabelledBy(&[label.upcast_ref()])]);
    if let Some(help) = help {
        widget.update_relation(&[Relation::DescribedBy(&[help.upcast_ref()])]);
    }
}

/// A read-only text to copy, with a Copy button.
fn copy_block(app: &Shared, code: &str, what: &str) -> gtk4::Box {
    let row = hbox(8);
    let label = gtk4::Label::new(Some(code));
    label.set_selectable(true);
    label.set_xalign(0.0);
    label.set_hexpand(true);
    label.set_wrap(true);
    label.set_wrap_mode(gtk4::pango::WrapMode::Char);
    label.add_css_class("settings-code");
    // A command broken mid-word must not gain a hyphen that isn't in it.
    let attrs = gtk4::pango::AttrList::new();
    attrs.insert(gtk4::pango::AttrInt::new_insert_hyphens(false));
    label.set_attributes(Some(&attrs));
    let button = gtk4::Button::with_label("Copy");
    button.set_valign(gtk4::Align::Start);
    button.update_property(&[Property::Label(&format!("Copy {what}"))]);
    let (app, code) = (app.clone(), code.to_string());
    button.connect_clicked(move |b| {
        b.clipboard().set_text(&code);
        app.view.borrow_mut().copy_notice = "Copied.".into();
        app.status.set_text("Copied.");
    });
    row.append(&label);
    row.append(&button);
    row
}

// ------------------------------------------------------------ App

impl App {
    fn schema(&self) -> Option<Schema> {
        self.data.borrow().schema.clone()
    }

    fn compiled_fn(&self) -> impl Fn(&str) -> Option<bool> + '_ {
        move |n| self.data.borrow().compiled.get(n).copied()
    }

    fn enqueue(self: &Rc<Self>, tag: &str, args: Vec<String>, stdin: Option<String>) {
        self.errors.borrow_mut().remove(tag);
        self.queue.borrow_mut().push_back(Job {
            tag: tag.to_string(),
            args,
            stdin,
        });
        self.pump();
    }

    /// Whether the CLI accepts an option an older voxtype would reject, by
    /// the schema's `cli_features`.
    fn cli_has(&self, feature: &str) -> bool {
        self.data
            .borrow()
            .schema
            .as_ref()
            .is_some_and(|s| s.cli_has(feature))
    }

    fn set(self: &Rc<Self>, key: &str, value: &str) {
        let mut args = strings(&["config", "set", key, value]);
        if self.cli_has("config-set-json") {
            args.push("--json".into());
        }
        self.enqueue(key, args, None);
    }

    fn set_secret(self: &Rc<Self>, key: &str, value: &str) {
        if self.cli_has("config-set-stdin") {
            let mut args = strings(&["config", "set", key, "--stdin"]);
            if self.cli_has("config-set-json") {
                args.push("--json".into());
            }
            self.enqueue(key, args, Some(format!("{value}\n")));
        } else {
            self.set(key, value);
        }
    }

    fn unset(self: &Rc<Self>, key: &str) {
        let mut args = strings(&["config", "unset", key]);
        if self.cli_has("config-unset-json") {
            args.push("--json".into());
        }
        self.enqueue(key, args, None);
    }

    fn write(self: &Rc<Self>, key: &str, w: Write) {
        match w {
            Write::Set(v) if key == "gguf.model" => self.select_gguf_model(&v),
            Write::Set(v) => self.set(key, &v),
            Write::Unset => self.unset(key),
        }
    }

    /// Activate any local model across families transparently, writing the
    /// right underlying engine + model section while keeping `config.toml`
    /// backwards compatible and never flipping Cloud dictation to Local.
    fn select_local_model(self: &Rc<Self>, entry: &sv::LocalModelEntry) {
        let Some(schema) = self.schema() else {
            return;
        };
        let dictation = Dictation::from_schema(&schema);
        let active_engine = dictation.local_setup_engine();
        let model_key = schema.model_key_for(&active_engine).map(|k| k.key.clone());
        let saved_language = schema
            .key(&format!("{}.language", entry.engine))
            .map(|k| sv::json_text(&k.file_value))
            .unwrap_or_default();
        let keep_source_supported = self.cli_has("select-model-keep-source");
        let args = sv::LocalModelCatalog::select_model_args(
            entry,
            &active_engine,
            model_key.as_deref(),
            dictation.setup_mode,
            keep_source_supported,
            &saved_language,
        );
        let is_select_model = args.get(1).map(String::as_str) == Some("select-model");
        if is_select_model {
            let keep_cloud =
                dictation.setup_mode && dictation.source == "cloud" && !keep_source_supported;
            if keep_cloud && !dictation.table_written {
                self.set("dictation.source", "cloud");
            }
            self.enqueue("engine", args, None);
            if keep_cloud {
                self.set("dictation.source", "cloud");
            }
        } else {
            let tag = model_key.as_deref().unwrap_or("engine");
            let mut full_args = args;
            if self.cli_has("config-set-json") {
                full_args.push("--json".into());
            }
            self.enqueue(tag, full_args, None);
        }
    }

    /// A GGUF model goes through `config select-model`, which also records
    /// its architecture. Editing a setup never switches to it, so it runs
    /// with `--keep-source`. An older CLI moves dictation to Local when the
    /// file has a `[dictation]` table, so while Cloud is in use the source is
    /// put back; without a table the first write fills both setups from the
    /// legacy engine key, so the source is written first or the cloud engine
    /// would be lost.
    fn select_gguf_model(self: &Rc<Self>, model: &str) {
        if self.cli_has("select-model-keep-source") {
            self.enqueue(
                "gguf.model",
                strings(&["config", "select-model", "gguf", model, "--keep-source"]),
                None,
            );
            return;
        }
        let dictation = self.schema().map(|s| Dictation::from_schema(&s));
        let keep_cloud = dictation
            .as_ref()
            .is_some_and(|d| d.setup_mode && d.source == "cloud");
        if keep_cloud && !dictation.as_ref().is_some_and(|d| d.table_written) {
            self.set("dictation.source", "cloud");
        }
        self.enqueue(
            "gguf.model",
            strings(&["config", "select-model", "gguf", model]),
            None,
        );
        if keep_cloud {
            self.set("dictation.source", "cloud");
        }
    }

    /// Run queued writes one at a time, then read the schema again.
    fn pump(self: &Rc<Self>) {
        if self.writing.get() {
            return;
        }
        let Some(job) = self.queue.borrow_mut().pop_front() else {
            return;
        };
        self.writing.set(true);
        self.status.set_text("Saving...");
        let app = self.clone();
        glib::spawn_future_local(async move {
            let out = app.cli.run(job.args.clone(), job.stdin.clone()).await;
            app.notices.borrow_mut().remove(&job.tag);
            if job.tag.starts_with("key:") {
                // What keys set said: its last line, and a warning that an
                // environment variable still wins over the saved file.
                let last = |t: &str| {
                    t.lines()
                        .map(str::trim)
                        .rfind(|l| !l.is_empty())
                        .map(|l| l.trim_start_matches("error:").trim().to_string())
                };
                if out.ok {
                    let mut said = last(&out.stdout).unwrap_or_else(|| "Saved.".into());
                    if let Some(w) = stderr_warning(&out.stderr) {
                        said = format!("{said} {w}");
                    }
                    app.notices.borrow_mut().insert(job.tag.clone(), said);
                    app.errors.borrow_mut().remove(&job.tag);
                } else {
                    let why = last(&out.stderr).unwrap_or_else(|| out.error_line());
                    app.errors.borrow_mut().insert(job.tag.clone(), why);
                }
                app.saving_key.borrow_mut().take();
            } else if !out.ok {
                app.errors
                    .borrow_mut()
                    .insert(job.tag.clone(), out.error_line());
            } else if let Some(warning) = write_warning(&out.stdout) {
                // Saved, with something to know: a profile on Cloud before
                // a cloud engine is set up, say.
                app.notices.borrow_mut().insert(job.tag.clone(), warning);
            } else if let Some(warning) = stderr_warning(&out.stderr) {
                // `keys set`: a variable or key file still wins over the file.
                app.notices.borrow_mut().insert(job.tag.clone(), warning);
            }
            // A saved key changes the providers' key status and readiness.
            let refresh_lists = job.tag.starts_with("key:");
            if app.queue.borrow().is_empty() {
                let failed = !out.ok;
                // Still writing until the window shows the result.
                app.reload(refresh_lists).await;
                app.writing.set(false);
                app.render_banner();
                app.status
                    .set_text(if failed { "Not saved." } else { "Saved." });
                // A write queued while reading goes out now.
                app.pump();
            } else {
                app.writing.set(false);
                app.pump();
            }
        });
    }

    /// Read everything the window shows. `full` also reads the slow,
    /// rarely changing lists (models, devices, engines, bindings).
    async fn reload(self: &Rc<Self>, full: bool) {
        let doc = self.cli.json(&["config", "schema", "--json"]).await;
        {
            let mut d = self.data.borrow_mut();
            match doc.as_ref().map(Schema::parse) {
                Some(Ok(schema)) => {
                    if d.baseline.is_none() {
                        d.baseline = Some(sv::restart_baseline(&schema));
                    }
                    d.daemon_running = doc
                        .as_ref()
                        .and_then(|v| v.get("daemon_version"))
                        .is_some_and(|v| !v.is_null());
                    d.secrets = doc
                        .as_ref()
                        .and_then(|v| v.get("secrets"))
                        .and_then(Json::as_array)
                        .cloned()
                        .unwrap_or_default();
                    let mut v = self.view.borrow_mut();
                    if std::mem::take(&mut v.setup_from_source)
                        && Dictation::from_schema(&schema).source == "cloud"
                    {
                        v.setup = SetupView::Cloud;
                    }
                    drop(v);
                    d.schema = Some(schema);
                    d.schema_error.clear();
                }
                Some(Err(e)) => d.schema_error = e,
                None => {
                    d.schema_error = format!(
                        "Could not read the settings from {}. Is voxtype installed?",
                        self.cli.exe.display()
                    )
                }
            }
        }
        // A CLI that does not list setup-first-run has no first-run choice.
        let first_run = if self.cli_has("setup-first-run") {
            let lang = self.data.borrow().first_run_language.clone();
            if lang.is_empty() {
                self.cli
                    .json(&["setup", "first-run", "--json"])
                    .await
                    .as_ref()
                    .and_then(FirstRun::parse)
            } else {
                self.cli
                    .json(&["setup", "first-run", "--language", &lang, "--json"])
                    .await
                    .as_ref()
                    .and_then(FirstRun::parse)
            }
        } else {
            None
        };
        {
            let mut d = self.data.borrow_mut();
            d.first_run = first_run;
            d.first_run_loading = false;
        }
        self.read_active().await;
        if full {
            self.reload_lists().await;
        } else {
            self.reload_health().await;
        }
        self.render();
        if full {
            self.loaded.set(true);
        }
    }

    async fn reload_health(self: &Rc<Self>) {
        if let Some(doc) = self.cli.json(&["advise", "--json"]).await {
            if let Ok(view) = sv::HealthView::parse(&doc) {
                self.data.borrow_mut().health = Some(view);
            }
        }
    }

    /// Ask the running voxtype which setup it dictates with.
    async fn read_active(self: &Rc<Self>) {
        let doc = self
            .cli
            .json(&["status", "--format", "json", "--extended"])
            .await;
        let active = doc.as_ref().and_then(sv::ActiveSetup::parse);
        self.data.borrow_mut().active = active;
        self.render_in_use();
    }

    /// "Dictating: Cloud (ElevenLabs)" while voxtype runs, else `None`.
    fn in_use_text(&self) -> Option<String> {
        let d = self.data.borrow();
        let active = d.active.as_ref()?;
        let remote = d.schema.as_ref().map(sv::remote_label).unwrap_or_default();
        Some(sv::in_use_text(active, &remote))
    }

    /// The daemon says it cannot dictate: the line is a warning.
    fn not_ready(&self) -> bool {
        self.data
            .borrow()
            .active
            .as_ref()
            .is_some_and(sv::ActiveSetup::not_ready)
    }

    /// The header line. The flipper card's copy is drawn with the page.
    fn render_in_use(&self) {
        if self.not_ready() {
            self.header_in_use.add_css_class("settings-error");
        } else {
            self.header_in_use.remove_css_class("settings-error");
        }
        match self.in_use_text() {
            Some(line) => {
                self.header_in_use.set_text(&line);
                self.header_in_use.set_visible(true);
            }
            None => self.header_in_use.set_visible(false),
        }
    }

    async fn reload_lists(self: &Rc<Self>) {
        if let Some(doc) = self.cli.json(&["info", "engines", "--json"]).await {
            let parsed = sv::parse_engines(&doc);
            let mut d = self.data.borrow_mut();
            d.engines = parsed;
            if let Some(list) = doc.as_array() {
                let names = list
                    .iter()
                    .filter_map(|e| {
                        Some((
                            e.get("name")?.as_str()?.to_string(),
                            e.get("display_name")?.as_str()?.to_string(),
                        ))
                    })
                    .collect();
                sv::set_engine_display_names(names);
                for e in list {
                    let Some(name) = e.get("name").and_then(Json::as_str) else {
                        continue;
                    };
                    if let Some(c) = e.get("compiled").and_then(Json::as_bool) {
                        d.compiled.insert(name.into(), c);
                    }
                    if let Some(c) = e.get("credentials").and_then(Json::as_str) {
                        d.credentials.insert(name.into(), c.into());
                    }
                }
            }
        }
        if self.cli_has("keys-set") {
            let ids: Vec<String> = self
                .cli
                .json(&["keys", "status", "--json"])
                .await
                .and_then(|v| v.as_array().cloned())
                .unwrap_or_default()
                .iter()
                .filter_map(|e| e.get("id").and_then(Json::as_str).map(str::to_string))
                .collect();
            self.data.borrow_mut().key_file_engines = ids;
        }
        if let Some(doc) = self.cli.json(&["info", "models", "--json"]).await {
            self.data.borrow_mut().catalog = sv::LocalModelCatalog::parse(&doc);
        }
        self.data.borrow_mut().upgrade_status =
            self.cli.json(&["setup", "migrate", "--json"]).await;
        let names = |v: Option<Json>| -> Vec<String> {
            v.and_then(|v| v.as_array().cloned())
                .unwrap_or_default()
                .iter()
                .filter_map(|d| d.get("name").and_then(Json::as_str).map(str::to_string))
                .collect()
        };
        let devices = names(self.cli.json(&["info", "devices", "--json"]).await);
        let styles = names(self.cli.json(&["info", "styles", "--json"]).await);
        {
            let mut d = self.data.borrow_mut();
            d.devices = devices;
            d.styles = styles;
        }
        if self.desktop == Desktop::Hyprland {
            let dir = hypr_dir();
            // Omarchy configures Hyprland in Lua; backups such as
            // bindings.lua.bak.* are neither .lua nor .conf, so skipped.
            let lua = dir.join("bindings.lua").is_file() || dir.join("hyprland.lua").is_file();
            let grep = gio::spawn_blocking({
                let dir = dir.clone();
                move || {
                    Command::new("grep")
                        .args([
                            "-rsHnE",
                            "--include=*.lua",
                            "--include=*.conf",
                            "--",
                            "--profile[ =]",
                        ])
                        .arg(&dir)
                        .stdin(Stdio::null())
                        .output()
                        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
                        .unwrap_or_default()
                }
            })
            .await
            .unwrap_or_default();
            let mut d = self.data.borrow_mut();
            d.bindings = sv::profile_bindings(&grep, &dir.to_string_lossy());
            d.hypr_lua = lua;
        }
        let lang = self.data.borrow().first_run_language.clone();
        let rec_doc = if lang.is_empty() {
            self.cli.json(&["info", "recommend", "--json"]).await
        } else {
            self.cli
                .json(&["info", "recommend", "--language", &lang, "--json"])
                .await
        };
        if let Some(rec) = rec_doc.as_ref().and_then(sv::RecommendInfo::parse) {
            self.data.borrow_mut().recommend = Some(rec);
        }
        self.reload_health().await;
        if self.cli_has("cloud-trial") {
            let status = self
                .cli
                .json(&["cloud", "status", "--json"])
                .await
                .as_ref()
                .and_then(sv::HostedCloudStatus::parse);
            let started = status.as_ref().is_some_and(sv::HostedCloudStatus::started);
            self.data.borrow_mut().hosted_status = status;
            if started {
                self.refresh_hosted_online();
            }
        }
    }

    /// One-shot online usage fetch on open/refresh (never on a timer).
    fn refresh_hosted_online(self: &Rc<Self>) {
        let app = self.clone();
        glib::spawn_future_local(async move {
            if let Some(status) = app
                .cli
                .json(&["cloud", "status", "--online", "--json"])
                .await
                .as_ref()
                .and_then(sv::HostedCloudStatus::parse)
            {
                app.data.borrow_mut().hosted_status = Some(status);
                app.render();
            }
        });
    }

    // -------------------------------------------------------- drawing

    /// Redraw the visible page, keeping the focus, the scroll position and
    /// any text being typed.
    fn render(self: &Rc<Self>) {
        self.render_banner();
        let show_first_run = {
            let d = self.data.borrow();
            self.download
                .borrow()
                .as_ref()
                .is_some_and(|dl| dl.first_run)
                || (d.first_run.as_ref().is_some_and(|f| f.needs_choice) && !d.first_run_dismissed)
        };
        if self.data.borrow().schema.is_none() {
            self.stack.set_visible_child_name("settings");
            self.render_sidebar(&[]);
            clear(&self.content);
            let msg = self.data.borrow().schema_error.clone();
            let page = vbox(12);
            page.add_css_class("settings-page");
            page.append(&text(if msg.is_empty() {
                "Reading settings..."
            } else {
                &msg
            }));
            self.content.append(&page);
            return;
        }
        if show_first_run {
            self.render_first_run();
            self.stack.set_visible_child_name("first-run");
            return;
        }
        self.stack.set_visible_child_name("settings");
        let schema = self.schema().unwrap();
        let mut sections = schema.sections();
        if self.data.borrow().health.is_some() && !sections.iter().any(|s| s == sv::HEALTH_SECTION)
        {
            let insert_at = sections
                .iter()
                .position(|s| s == sv::PROFILES_SECTION)
                .map(|i| i + 1)
                .unwrap_or(sections.len());
            sections.insert(insert_at, sv::HEALTH_SECTION.into());
        }
        if !sections.contains(&self.view.borrow().section) {
            self.view.borrow_mut().section = sections.first().cloned().unwrap_or_default();
        }
        self.render_sidebar(&sections);

        let focus = gtk4::prelude::GtkWindowExt::focus(&self.window);
        let focus_name = focus
            .as_ref()
            .filter(|w| w.is_ancestor(&self.content))
            .map(|w| w.widget_name().to_string())
            .filter(|n| !n.is_empty() && !n.starts_with("Gtk"));
        let typing = focus.as_ref().and_then(|w| {
            let e = w.downcast_ref::<gtk4::Text>()?;
            Some((e.text().to_string(), e.position()))
        });
        let scroll = self.scroller.vadjustment().value();

        clear(&self.content);
        let page = vbox(14);
        page.add_css_class("settings-page");
        self.build_page(&page, &schema);
        self.content.append(&page);

        if let Some(name) = focus_name {
            if let Some(w) = find_named(self.content.upcast_ref(), &name) {
                w.grab_focus();
                if let (Some((t, pos)), Some(e)) = (typing, w.downcast_ref::<gtk4::Entry>()) {
                    if e.text() != t {
                        e.set_text(&t);
                    }
                    e.set_position(pos);
                }
            }
        }
        let adj = self.scroller.vadjustment();
        glib::idle_add_local_once(move || adj.set_value(scroll));
    }

    fn render_sidebar(self: &Rc<Self>, sections: &[String]) {
        let query = self.view.borrow().query.clone();
        let current = self.view.borrow().section.clone();
        if *self.sections_shown.borrow() != sections {
            clear_list(&self.sidebar);
            for s in sections {
                let row = gtk4::ListBoxRow::new();
                row.set_widget_name(s);
                let l = gtk4::Label::new(Some(s));
                l.set_xalign(0.0);
                row.set_child(Some(&l));
                self.sidebar.append(&row);
            }
            *self.sections_shown.borrow_mut() = sections.to_vec();
        }
        let mut child = self.sidebar.first_child();
        while let Some(c) = child {
            if let Some(row) = c.downcast_ref::<gtk4::ListBoxRow>() {
                if row.widget_name() == current.as_str() && query.is_empty() {
                    if !row.is_selected() {
                        self.sidebar.select_row(Some(row));
                    }
                } else if row.is_selected() && !query.is_empty() {
                    self.sidebar.unselect_row(row);
                }
            }
            child = c.next_sibling();
        }
    }

    fn render_banner(self: &Rc<Self>) {
        let d = self.data.borrow();
        let (Some(schema), Some(baseline)) = (&d.schema, &d.baseline) else {
            self.banner.set_visible(false);
            return;
        };
        let mut changes = sv::restart_changes(baseline, schema);
        if d.hosted_restart_required && !changes.iter().any(|c| c == sv::HOSTED_LABEL) {
            changes.push(sv::HOSTED_LABEL.into());
        }
        let message = self.restart_message.borrow().clone();
        if changes.is_empty() && message.is_empty() {
            self.banner.set_visible(false);
            return;
        }
        self.banner.set_visible(true);
        let default = voxtype::config::Config::default_path();
        let other_file =
            default.is_some_and(|p| p.as_path() != std::path::Path::new(&schema.config_path));
        let mut line = sv::restart_banner(&changes);
        let can_restart = !changes.is_empty() && d.daemon_running && !other_file;
        let can_start = !d.daemon_running && !other_file;
        if !changes.is_empty() {
            if other_file {
                line.push_str(&format!(
                    " voxtype reads {} only when started with --config.",
                    schema.config_path
                ));
            } else if !d.daemon_running {
                line.push_str(" voxtype isn't running; start it to apply these settings.");
            }
        } else if can_start && line.is_empty() {
            line.push_str("Voxtype daemon is stopped.");
        }
        if !message.is_empty() {
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(&message);
        }
        self.banner_label.set_text(&line);
        self.banner
            .set_visible(!line.is_empty() || can_restart || can_start);
        self.banner_restart.set_visible(can_restart || can_start);
        self.banner_restart
            .set_sensitive(!self.restarting.get() && !self.writing.get());
        self.banner_restart.set_label(if self.restarting.get() {
            "Restarting..."
        } else if can_start {
            "Start voxtype"
        } else {
            "Restart to apply"
        });
    }

    fn build_page(self: &Rc<Self>, page: &gtk4::Box, schema: &Schema) {
        let (section, query) = {
            let v = self.view.borrow();
            (v.section.clone(), v.query.trim().to_string())
        };
        let dictation = Dictation::from_schema(schema);
        if !query.is_empty() {
            let title = text(&format!("Settings matching \u{201c}{query}\u{201d}"));
            title.add_css_class("settings-page-title");
            page.append(&title);
            let keys = sv::visible_keys(schema, &dictation, &section, None, &query);
            if keys.is_empty() {
                page.append(&dim("No setting matches."));
            }
            for k in keys {
                page.append(&self.key_row(schema, &dictation, k, true));
            }
            return;
        }
        let section = sv::canonical_section(&section).to_string();
        let title = text(&section);
        title.add_css_class("settings-page-title");
        title.set_accessible_role(gtk4::AccessibleRole::Heading);
        page.append(&title);

        if section == sv::HEALTH_SECTION {
            self.build_health(page);
            return;
        }
        if section == sv::PROFILES_SECTION {
            self.build_profiles(page, schema, &dictation);
            return;
        }
        if section == sv::BASICS_SECTION && dictation.setup_mode {
            page.append(&self.basics_dictation_card(schema, &dictation));
            if let Some(health) = self.data.borrow().health.clone() {
                if !health.report.healthy {
                    page.append(&self.basics_health_card(&health));
                }
            }
            for k in sv::visible_keys(schema, &dictation, sv::BASICS_SECTION, None, "") {
                page.append(&self.key_row(schema, &dictation, k, false));
            }
            return;
        }
        if section == sv::CLOUD_SECTION && dictation.setup_mode {
            page.append(&self.cloud_page_status_card(schema, &dictation));
            if sv::has_hosted_cloud(schema) {
                page.append(&self.hosted_cloud_card(schema, &dictation));
            }
            page.append(&self.provider_card(schema, &dictation));
            return;
        }
        let local_page = section == sv::LOCAL_SECTION && dictation.setup_mode;
        if local_page {
            if dictation.source == "cloud" && !dictation.cloud_falls_back() {
                page.append(&self.local_page_status_card(schema, &dictation));
            }
            if let Some(banner) = self.local_migration_banner(&dictation) {
                page.append(&banner);
            }
            page.append(&self.local_models_card(schema, &dictation));
        }
        if section == "Audio" {
            page.append(&self.calibration_card());
        }
        if section == "Text cleanup" {
            let vc = card();
            vc.append(&heading("Vocabulary"));
            vc.append(&dim(
                "Unified [vocabulary] terms bias every speech engine and correct final text; \
                 per-profile vocabulary adds on top.",
            ));
            page.append(&vc);
        }
        let view = local_page.then_some(SetupView::Local);
        let active_model_key = local_page
            .then(|| schema.model_key_for(&dictation.local_setup_engine()))
            .flatten()
            .map(|k| k.key.clone());
        let keys: Vec<&KeyEntry> = sv::visible_keys(schema, &dictation, &section, view, "")
            .into_iter()
            .filter(|k| active_model_key.as_deref() != Some(k.key.as_str()))
            .collect();
        if keys.is_empty() && !local_page {
            page.append(&dim("This section has no settings for the current engine."));
        }
        for k in keys {
            page.append(&self.key_row(schema, &dictation, k, false));
        }
        for secret in self.data.borrow().secrets.iter() {
            if secret.get("section").and_then(Json::as_str) == Some(section.as_str()) {
                page.append(&self.secret_row(secret));
            }
        }
    }

    // -------------------------------------------------------- rows

    fn key_row(
        self: &Rc<Self>,
        schema: &Schema,
        dictation: &Dictation,
        k: &KeyEntry,
        show_section: bool,
    ) -> gtk4::Widget {
        let row = hbox(16);
        row.add_css_class("settings-row");
        let left = vbox(3);
        left.set_hexpand(true);
        let label = text(if k.label.is_empty() { &k.key } else { &k.label });
        label.add_css_class("settings-label");
        left.append(&label);
        let mut help = k.description.clone();
        if k.restart_required {
            help.push_str(" Applies after a restart.");
        }
        if show_section {
            help = format!("{}. {help}", k.section);
        }
        let help = dim(help.trim());
        left.append(&help);
        if let Some(n) = &k.notice {
            let l = text(n);
            l.add_css_class("settings-notice");
            left.append(&l);
        }
        if let Some(n) = self.notices.borrow().get(&k.key) {
            let l = text(n);
            l.add_css_class("settings-notice");
            left.append(&l);
        }
        if let Some(e) = self.errors.borrow().get(&k.key) {
            let l = text(e);
            l.add_css_class("settings-error");
            l.set_accessible_role(gtk4::AccessibleRole::Alert);
            left.append(&l);
        }
        row.append(&left);

        let control = self.control(schema, dictation, k, &left);
        control.set_valign(gtk4::Align::Center);
        // An entry with a suggestion menu is laid out in a box: label the
        // entry, which is what takes the focus.
        let target = control
            .downcast_ref::<gtk4::Box>()
            .filter(|b| b.has_css_class("linked"))
            .and_then(|b| b.first_child())
            .unwrap_or_else(|| control.clone());
        labelled(&target, &label, Some(&help));
        row.append(&control);

        let reset = gtk4::Button::from_icon_name("edit-undo-symbolic");
        reset.set_valign(gtk4::Align::Center);
        reset.set_tooltip_text(Some("Use the default"));
        reset.update_property(&[Property::Label(&format!(
            "Reset {} to its default",
            if k.label.is_empty() { &k.key } else { &k.label }
        ))]);
        reset.set_widget_name(&format!("reset:{}", k.key));
        // Keep the column even when there is nothing to reset.
        reset.set_opacity(if k.file_value.is_null() { 0.0 } else { 1.0 });
        reset.set_sensitive(!k.file_value.is_null());
        let (app, key) = (self.clone(), k.key.clone());
        reset.connect_clicked(move |_| app.unset(&key));
        row.append(&reset);
        row.upcast()
    }

    fn control(
        self: &Rc<Self>,
        schema: &Schema,
        dictation: &Dictation,
        k: &KeyEntry,
        left: &gtk4::Box,
    ) -> gtk4::Widget {
        let key = k.key.clone();
        let value = if k.ty == "string_list" {
            k.value
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Json::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        } else {
            sv::json_text(&k.value)
        };
        let control = sv::control_for(k);
        match &control {
            Control::Switch => {
                let s = gtk4::Switch::new();
                s.set_widget_name(&key);
                s.set_active(k.value == Json::Bool(true));
                let app = self.clone();
                s.connect_state_set(move |_, on| {
                    app.set(&key, if on { "true" } else { "false" });
                    glib::Propagation::Proceed
                });
                s.upcast()
            }
            Control::Int { .. } | Control::Float { .. } if !k.value.is_null() => {
                let (min, max, step, digits) = match control {
                    Control::Int { min, max } => {
                        ((min as f64).max(-1e9), (max as f64).min(1e12), 1.0, 0)
                    }
                    Control::Float { min, max, digits } => {
                        (min, max, 10f64.powi(-(digits as i32)), digits)
                    }
                    _ => unreachable!(),
                };
                let spin = gtk4::SpinButton::with_range(min, max, step);
                spin.set_digits(digits);
                spin.set_widget_name(&key);
                spin.set_value(k.value.as_f64().unwrap_or(min));
                let app = self.clone();
                spin.connect_value_changed(move |spin| {
                    let serial = app.edit_serial.get() + 1;
                    app.edit_serial.set(serial);
                    let (app, key, control, raw) = (
                        app.clone(),
                        key.clone(),
                        control.clone(),
                        sv::format_float(spin.value(), spin.digits()),
                    );
                    glib::timeout_add_local_once(SPIN_SETTLE, move || {
                        if app.edit_serial.get() != serial {
                            return;
                        }
                        match sv::write_for(&control, &raw) {
                            Ok(w) => app.write(&key, w),
                            Err(e) => app.status.set_text(&e),
                        }
                    });
                });
                spin.upcast()
            }
            Control::Choice {
                choices,
                open: false,
            } => {
                let mut items: Vec<String> = choices.clone();
                let unset = k.value.is_null();
                if unset {
                    items.insert(0, String::new());
                } else if !items.contains(&value) {
                    items.push(value.clone());
                }
                let shown: Vec<String> = items.iter().map(|c| choice_label(&key, c)).collect();
                let refs: Vec<&str> = shown.iter().map(String::as_str).collect();
                let dd = gtk4::DropDown::from_strings(&refs);
                dd.set_widget_name(&key);
                let at = items.iter().position(|c| *c == value).unwrap_or(0);
                dd.set_selected(at as u32);
                let app = self.clone();
                dd.connect_selected_notify(move |dd| {
                    let Some(choice) = items.get(dd.selected() as usize) else {
                        return;
                    };
                    if *choice == value {
                        return;
                    }
                    match sv::write_for(&control, choice) {
                        Ok(w) => app.write(&key, w),
                        Err(e) => app.status.set_text(&e),
                    }
                });
                dd.upcast()
            }
            Control::Choice {
                choices,
                open: true,
            } => {
                let options: Vec<(String, String)> =
                    choices.iter().map(|c| (c.clone(), c.clone())).collect();
                self.entry_with_options(&key, &value, options, control.clone(), false)
            }
            Control::Dynamic { source } => {
                let options = self.dynamic_options(schema, dictation, k, source);
                let model_key = source == "models";
                let w = self.entry_with_options(&key, &value, options, control.clone(), false);
                if model_key {
                    self.model_extras(k, &value, left);
                }
                w
            }
            Control::Text { secret } => {
                if *secret {
                    let e = gtk4::PasswordEntry::new();
                    e.set_widget_name(&key);
                    e.set_show_peek_icon(true);
                    e.set_width_chars(24);
                    e.set_placeholder_text(Some(if value.is_empty() {
                        "Not set"
                    } else {
                        "Set. Type a new one to replace it."
                    }));
                    let app = self.clone();
                    e.connect_activate(move |e| {
                        let raw = e.text().to_string();
                        if raw.trim().is_empty() {
                            return;
                        }
                        e.set_text("");
                        app.set_secret(&key, raw.trim());
                    });
                    e.upcast()
                } else if key == "output.driver_order" {
                    let options: Vec<(String, String)> = sv::driver_order_presets(self.desktop)
                        .into_iter()
                        .map(|(v, l)| (v.to_string(), l.to_string()))
                        .collect();
                    self.entry_with_options(&key, &value, options, control.clone(), true)
                } else {
                    self.entry_with_options(&key, &value, Vec::new(), control.clone(), false)
                }
            }
            // Ints and floats with no value yet, and anything unusual.
            _ => self.entry_with_options(&key, &value, Vec::new(), control.clone(), true),
        }
    }

    /// An entry that writes on Enter or when focus leaves, with a menu of
    /// suggestions when there are any.
    fn entry_with_options(
        self: &Rc<Self>,
        key: &str,
        value: &str,
        options: Vec<(String, String)>,
        control: Control,
        default_placeholder: bool,
    ) -> gtk4::Widget {
        let entry = gtk4::Entry::new();
        entry.set_widget_name(key);
        entry.set_text(value);
        entry.set_width_chars(22);
        if default_placeholder || value.is_empty() {
            let ph = match key {
                "output.driver_order" => "Default (auto)",
                "vocabulary.terms" => "e.g. Voxtype, PipeWire, Hyprland",
                "vocabulary.terms_file" => "~/.config/voxtype/vocab.json",
                _ => "Default",
            };
            entry.set_placeholder_text(Some(ph));
        }
        let commit = {
            let (app, key, committed, control) = (
                self.clone(),
                key.to_string(),
                value.to_string(),
                control.clone(),
            );
            move |raw: &str| {
                if raw.trim() == committed.trim() {
                    return;
                }
                match sv::write_for(&control, raw) {
                    Ok(w) => app.write(&key, w),
                    Err(e) => {
                        app.errors.borrow_mut().insert(key.clone(), e);
                        app.render();
                    }
                }
            }
        };
        let commit = Rc::new(commit);
        {
            let commit = commit.clone();
            entry.connect_activate(move |e| commit(&e.text()));
        }
        {
            let (commit, e) = (commit.clone(), entry.clone());
            let focus = gtk4::EventControllerFocus::new();
            focus.connect_leave(move |_| {
                // A redraw may already have replaced this entry.
                if e.root().is_some() {
                    commit(&e.text());
                }
            });
            entry.add_controller(focus);
        }
        if options.is_empty() {
            return entry.upcast();
        }
        let row = hbox(0);
        row.add_css_class("linked");
        row.append(&entry);
        let menu = gtk4::MenuButton::new();
        menu.set_icon_name("pan-down-symbolic");
        menu.set_tooltip_text(Some("Choose"));
        menu.update_property(&[Property::Label("Choose a value")]);
        let list = gtk4::ListBox::new();
        list.set_selection_mode(gtk4::SelectionMode::None);
        for (val, label) in &options {
            let r = gtk4::ListBoxRow::new();
            let l = gtk4::Label::new(Some(label));
            l.set_xalign(0.0);
            l.set_margin_start(6);
            l.set_margin_end(6);
            r.set_child(Some(&l));
            r.set_widget_name(val);
            list.append(&r);
        }
        let scroll = gtk4::ScrolledWindow::new();
        scroll.set_child(Some(&list));
        scroll.set_propagate_natural_height(true);
        scroll.set_max_content_height(320);
        scroll.set_hscrollbar_policy(gtk4::PolicyType::Never);
        let pop = gtk4::Popover::new();
        pop.set_child(Some(&scroll));
        menu.set_popover(Some(&pop));
        {
            let (entry, pop) = (entry.clone(), pop.clone());
            list.connect_row_activated(move |_, r| {
                let v = r.widget_name().to_string();
                pop.popdown();
                entry.set_text(&v);
                commit(&v);
            });
        }
        row.append(&menu);
        // The entry carries the name and the label; the box is only layout.
        row.upcast()
    }

    fn dynamic_options(
        &self,
        schema: &Schema,
        dictation: &Dictation,
        k: &KeyEntry,
        source: &str,
    ) -> Vec<(String, String)> {
        let d = self.data.borrow();
        match source {
            "models" => {
                let engine = k
                    .engine
                    .clone()
                    .unwrap_or_else(|| dictation.local_setup_engine());
                let _ = schema;
                d.catalog
                    .by_engine
                    .get(&engine)
                    .map(|list| {
                        list.iter()
                            .map(|m| {
                                let label = if m.installed {
                                    m.name.clone()
                                } else {
                                    format!("{} (not downloaded)", m.name)
                                };
                                (m.name.clone(), label)
                            })
                            .collect()
                    })
                    .unwrap_or_default()
            }
            "devices" => std::iter::once("default".to_string())
                .chain(d.devices.iter().cloned())
                .map(|n| (n.clone(), n))
                .collect(),
            "styles" => d.styles.iter().map(|n| (n.clone(), n.clone())).collect(),
            _ => Vec::new(),
        }
    }

    /// Under a model row: a Download button when the chosen model is not on
    /// disk, or the download's progress.
    fn model_extras(self: &Rc<Self>, k: &KeyEntry, value: &str, left: &gtk4::Box) {
        let engine = k.engine.clone().unwrap_or_default();
        let model = {
            let d = self.data.borrow();
            d.catalog
                .by_engine
                .get(&engine)
                .and_then(|l| l.iter().find(|m| m.name == value).cloned())
        };
        if let Some(dl) = self.download.borrow().as_ref() {
            if !dl.first_run && dl.model == value {
                left.append(&progress_line(dl));
                return;
            }
        }
        let Some(model) = model.filter(|m| !m.installed) else {
            return;
        };
        let row = hbox(8);
        let l = text("This model is not downloaded yet.");
        l.add_css_class("settings-notice");
        l.set_hexpand(true);
        row.append(&l);
        if let Some(arg) = model.download_arg.clone() {
            let b = gtk4::Button::with_label("Download");
            b.set_widget_name(&format!("download:{}", k.key));
            b.update_property(&[Property::Label(&format!("Download {}", model.name))]);
            b.set_sensitive(self.download.borrow().is_none());
            let (app, name) = (self.clone(), model.name.clone());
            b.connect_clicked(move |_| {
                app.start_download(
                    name.clone(),
                    strings(&[
                        "setup",
                        "--download",
                        "--no-post-install",
                        "--model",
                        &arg,
                        "--progress-format",
                        "json",
                    ]),
                    false,
                )
            });
            row.append(&b);
        }
        left.append(&row);
    }

    fn secret_row(self: &Rc<Self>, secret: &Json) -> gtk4::Widget {
        let s = |k: &str| secret.get(k).and_then(Json::as_str).unwrap_or_default();
        let cmd = |k: &str| -> Vec<String> {
            secret
                .get(k)
                .and_then(Json::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default()
        };
        let key = s("key").to_string();
        let is_set = secret.get("set").and_then(Json::as_bool).unwrap_or(false);
        let row = hbox(16);
        row.add_css_class("settings-row");
        let left = vbox(3);
        left.set_hexpand(true);
        let label = text(s("label"));
        label.add_css_class("settings-label");
        left.append(&label);
        let help = dim(&format!(
            "{} {}",
            s("description"),
            if is_set {
                "It is set."
            } else {
                "It is not set."
            }
        ));
        left.append(&help);
        if let Some(e) = self.errors.borrow().get(&key) {
            let l = text(e);
            l.add_css_class("settings-error");
            left.append(&l);
        }
        row.append(&left);
        let entry = gtk4::PasswordEntry::new();
        entry.set_widget_name(&key);
        entry.set_width_chars(22);
        entry.set_placeholder_text(Some(if is_set { "Replace" } else { "Paste it here" }));
        labelled(&entry, &label, Some(&help));
        let set_cmd = cmd("set_command");
        let app = self.clone();
        let k2 = key.clone();
        entry.connect_activate(move |e| {
            let v = e.text().to_string();
            if v.trim().is_empty() || set_cmd.is_empty() {
                return;
            }
            e.set_text("");
            app.enqueue(&k2, set_cmd.clone(), Some(v.trim().to_string()));
        });
        entry.set_valign(gtk4::Align::Center);
        row.append(&entry);
        let clear_cmd = cmd("clear_command");
        let clear = gtk4::Button::with_label("Clear");
        clear.set_valign(gtk4::Align::Center);
        clear.set_sensitive(is_set && !clear_cmd.is_empty());
        clear.update_property(&[Property::Label(&format!("Clear {}", s("label")))]);
        let app = self.clone();
        clear.connect_clicked(move |_| app.enqueue(&key, clear_cmd.clone(), None));
        row.append(&clear);
        row.upcast()
    }

    // -------------------------------------------------------- the setups

    fn local_title(schema: &Schema, d: &Dictation) -> (String, String) {
        let engine = d.local_setup_engine();
        let model = schema
            .model_key_for(&engine)
            .map(|k| sv::json_text(&k.value))
            .unwrap_or_default();
        (sv::engine_label(&engine), model)
    }

    fn providers(&self, schema: &Schema) -> Vec<Provider> {
        sv::cloud_providers(schema, &self.data.borrow().engines)
    }

    /// Option B Basics card: one "Dictation" switch whose halves name what each
    /// side runs ("Local · Parakeet" / "Cloud · ElevenLabs"), plus Row 2
    /// following the selected side (Model when Local, Provider when Cloud).
    fn basics_dictation_card(self: &Rc<Self>, schema: &Schema, d: &Dictation) -> gtk4::Widget {
        let c = card();
        c.add_css_class("accent");
        let providers = self.providers(schema);
        let (local_lbl, cloud_lbl) = sv::switch_labels(d, &providers);
        let configured = providers.iter().find(|p| p.configured);

        let top = hbox(12);
        let label_box = vbox(4);
        label_box.set_hexpand(true);
        label_box.append(&heading("Dictation"));
        label_box.append(&dim(
            "Where speech becomes text. A profile can use the other one from its own shortcut.",
        ));
        top.append(&label_box);

        let flipper = hbox(0);
        flipper.add_css_class("linked");
        flipper.set_valign(gtk4::Align::Center);
        let local = gtk4::ToggleButton::with_label(&local_lbl);
        let cloud = gtk4::ToggleButton::with_label(&cloud_lbl);
        cloud.set_group(Some(&local));
        local.set_widget_name("source:local");
        cloud.set_widget_name("source:cloud");
        local.set_active(d.source == "local");
        cloud.set_active(d.source == "cloud");
        for (b, v) in [(&local, "local"), (&cloud, "cloud")] {
            let app = self.clone();
            let current = d.source.clone();
            b.connect_toggled(move |b| {
                if b.is_active() && current != v {
                    app.flip_source(v);
                }
            });
            flipper.append(b);
        }
        top.append(&flipper);
        c.append(&top);

        // Row 2: follows the selected side (Model when Local, Provider when Cloud).
        let follow = hbox(12);
        let follow_box = vbox(2);
        follow_box.set_hexpand(true);
        let (follow_title, follow_val, btn_label, target_section) = if d.source == "cloud" {
            let hosted_selected = d.cloud_engine == sv::HOSTED_ENGINE;
            let name = if hosted_selected {
                sv::HOSTED_LABEL.to_string()
            } else {
                configured
                    .map(|p| p.label.clone())
                    .unwrap_or_else(|| "Not set up".into())
            };
            let action = if configured.is_some() || hosted_selected {
                "Change ›"
            } else {
                "Choose ›"
            };
            ("Provider", name, action, sv::CLOUD_SECTION)
        } else {
            let (local_title, local_detail) = Self::local_title(schema, d);
            let name = if local_detail.is_empty() {
                local_title
            } else {
                local_detail
            };
            ("Model", name, "Change ›", sv::LOCAL_SECTION)
        };
        let ft = text(follow_title);
        ft.add_css_class("settings-label");
        follow_box.append(&ft);
        follow_box.append(&dim(&follow_val));
        follow.append(&follow_box);

        let jump = gtk4::Button::with_label(btn_label);
        jump.set_valign(gtk4::Align::Center);
        let app = self.clone();
        jump.connect_clicked(move |_| {
            app.view.borrow_mut().section = target_section.into();
            app.render();
        });
        follow.append(&jump);
        c.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        c.append(&follow);
        c.upcast()
    }

    /// Top status line on the Local page when Cloud is currently dictating,
    /// with ONE explicit "Dictate with Local" button.
    fn local_page_status_card(self: &Rc<Self>, schema: &Schema, d: &Dictation) -> gtk4::Widget {
        let c = card();
        let providers = self.providers(schema);
        let cloud_name = providers
            .iter()
            .find(|p| p.configured)
            .map(|p| p.label.clone())
            .unwrap_or_else(|| sv::engine_label(&d.cloud_engine));
        let row = hbox(12);
        let msg = text(&format!("Not in use. Dictation uses Cloud ({cloud_name})."));
        msg.set_hexpand(true);
        row.append(&msg);
        let btn = gtk4::Button::with_label("Dictate with Local");
        btn.add_css_class("suggested-action");
        btn.set_widget_name("dictateWithLocal");
        let app = self.clone();
        btn.connect_clicked(move |_| app.flip_source("local"));
        row.append(&btn);
        c.append(&row);
        c.upcast()
    }

    /// Top status line on the Cloud page with ONE explicit "Dictate with Cloud"
    /// button (the only control on the Cloud page that flips dictation.source).
    fn cloud_page_status_card(self: &Rc<Self>, schema: &Schema, d: &Dictation) -> gtk4::Widget {
        let c = card();
        let providers = self.providers(schema);
        let configured = providers.iter().find(|p| p.configured);
        let hosted_selected = d.cloud_engine == sv::HOSTED_ENGINE;
        let hosted_started = self
            .data
            .borrow()
            .hosted_status
            .as_ref()
            .is_some_and(sv::HostedCloudStatus::started);
        let local_name = sv::engine_label(&d.local_setup_engine());
        let row = hbox(12);
        let msg_text = if d.source == "cloud" && !d.cloud_falls_back() {
            if hosted_selected {
                if hosted_started {
                    format!("Dictating with Cloud ({}).", sv::HOSTED_LABEL)
                } else {
                    format!("Cloud ({}) is selected (Not started).", sv::HOSTED_LABEL)
                }
            } else if let Some(p) = configured {
                if p.key_ok {
                    format!("Dictating with Cloud ({}).", p.label)
                } else {
                    format!(
                        "Cloud ({}) is selected ({}).",
                        p.label,
                        sv::provider_state_word(p)
                    )
                }
            } else {
                "Cloud isn't set up, dictating locally.".into()
            }
        } else if hosted_selected {
            if hosted_started {
                format!(
                    "Not in use. Dictation uses Local ({local_name}). {} is ready.",
                    sv::HOSTED_LABEL
                )
            } else {
                format!("Not in use. Dictation uses Local ({local_name}).")
            }
        } else if let Some(p) = configured {
            if p.key_ok {
                format!(
                    "Not in use. Dictation uses Local ({local_name}). {} is ready.",
                    p.label
                )
            } else {
                format!("Not in use. Dictation uses Local ({local_name}).")
            }
        } else {
            format!("Not in use. Dictation uses Local ({local_name}).")
        };
        let msg = text(&msg_text);
        msg.set_hexpand(true);
        row.append(&msg);
        if d.source != "cloud" || d.cloud_falls_back() {
            let btn = gtk4::Button::with_label("Dictate with Cloud");
            btn.add_css_class("suggested-action");
            btn.set_widget_name("dictateWithCloud");
            btn.set_sensitive(configured.is_some() || hosted_selected);
            let app = self.clone();
            btn.connect_clicked(move |_| app.flip_source("cloud"));
            row.append(&btn);
        }
        c.append(&row);
        c.upcast()
    }

    #[allow(dead_code)]
    fn source_card(self: &Rc<Self>, schema: &Schema, d: &Dictation) -> gtk4::Widget {
        let c = card();
        c.add_css_class("accent");
        let providers = self.providers(schema);
        let configured = providers.iter().find(|p| p.configured);
        let (local_title, local_detail) = Self::local_title(schema, d);
        let cloud_title = configured.map(|p| p.label.clone()).unwrap_or_default();
        let cloud_detail = configured.map(|p| p.key_text.clone()).unwrap_or_default();

        let top = hbox(12);
        let head = vbox(4);
        head.set_hexpand(true);
        let h = heading("Dictation source");
        head.append(&h);
        let live = self.in_use_text();
        if let Some(line) = &live {
            // What the running voxtype uses right now, which can differ from
            // the flipper (Cloud with nothing set up dictates locally).
            let l = text(line);
            l.set_widget_name("inUseNow");
            // "Not ready (...)" is a warning, not a fact.
            // "Not ready (...)" in the urgent colour, not bold; the
            // Dictating line bold.
            l.add_css_class(if self.not_ready() {
                "settings-urgent"
            } else {
                "settings-label"
            });
            l.set_accessible_role(gtk4::AccessibleRole::Status);
            head.append(&l);
        }
        let status = text(&d.status_text(&local_title, &cloud_title, live.is_some()));
        status.set_widget_name("sourceStatus");
        status.add_css_class(if d.cloud_falls_back() {
            "settings-error"
        } else {
            "settings-dim"
        });
        head.append(&status);
        top.append(&head);

        let flipper = hbox(0);
        flipper.add_css_class("linked");
        flipper.set_valign(gtk4::Align::Center);
        flipper.set_accessible_role(gtk4::AccessibleRole::Group);
        flipper.update_property(&[Property::Label("Dictation source")]);
        let local = gtk4::ToggleButton::with_label("Local");
        let cloud = gtk4::ToggleButton::with_label("Cloud");
        cloud.set_group(Some(&local));
        local.set_widget_name("source:local");
        cloud.set_widget_name("source:cloud");
        local.set_tooltip_text(Some("Dictate with the model on this computer"));
        cloud.set_tooltip_text(Some("Dictate with the cloud provider you set up"));
        local.set_active(d.source == "local");
        cloud.set_active(d.source == "cloud");
        for (b, v) in [(&local, "local"), (&cloud, "cloud")] {
            let app = self.clone();
            let current = d.source.clone();
            b.connect_toggled(move |b| {
                if b.is_active() && current != v {
                    app.flip_source(v);
                }
            });
            flipper.append(b);
        }
        // A compact provider switcher beside the flipper: changes the cloud
        // provider without opening the cloud setup.
        if !providers.is_empty() {
            let current = providers.iter().position(|p| p.configured);
            let mut ids: Vec<Option<String>> = Vec::new();
            let mut labels: Vec<String> = Vec::new();
            if current.is_none() {
                ids.push(None);
                labels.push("Pick a cloud provider".into());
            }
            for p in &providers {
                ids.push(Some(p.id.clone()));
                labels.push(p.label.clone());
            }
            let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
            let switcher = gtk4::DropDown::from_strings(&refs);
            switcher.set_widget_name("providerSwitcher");
            switcher.set_valign(gtk4::Align::Center);
            switcher.update_property(&[Property::Label("Cloud provider")]);
            switcher.set_selected(current.unwrap_or(0) as u32);
            let (app, all) = (self.clone(), providers.clone());
            switcher.connect_selected_notify(move |dd| {
                let Some(Some(id)) = ids.get(dd.selected() as usize) else {
                    return;
                };
                if let Some(p) = all.iter().find(|p| &p.id == id && !p.configured) {
                    app.use_provider(p);
                }
            });
            top.append(&switcher);
        }
        top.append(&flipper);
        c.append(&top);

        let notice = self.view.borrow().source_notice.clone();
        if !notice.is_empty() {
            c.append(&text(&notice));
        }
        if let Some(n) = self.notices.borrow().get("dictation.source") {
            let l = text(n);
            l.set_widget_name("sourceNotice");
            c.append(&l);
        }
        if let Some(e) = self.errors.borrow().get("dictation.source") {
            let l = text(e);
            l.add_css_class("settings-error");
            c.append(&l);
        }

        let tiles = hbox(10);
        tiles.set_homogeneous(true);
        let editing = self.view.borrow().setup;
        let mut first: Option<gtk4::ToggleButton> = None;
        for (view, head_text, title, detail) in [
            (SetupView::Local, "Local setup", local_title, local_detail),
            (SetupView::Cloud, "Cloud setup", cloud_title, cloud_detail),
        ] {
            let tile = gtk4::ToggleButton::new();
            tile.set_widget_name(&format!("setupTile:{}", view.name()));
            if let Some(f) = &first {
                tile.set_group(Some(f));
            }
            tile.set_active(editing == view);
            let body = vbox(2);
            body.add_css_class("settings-tile");
            let top = hbox(6);
            let h = heading(head_text);
            h.set_hexpand(true);
            top.append(&h);
            if d.in_use(view) {
                let badge = gtk4::Label::new(Some("IN USE"));
                badge.add_css_class("settings-badge");
                top.append(&badge);
            }
            body.append(&top);
            let t = text(if title.is_empty() {
                "Not set up"
            } else {
                &title
            });
            t.set_wrap(false);
            t.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            if title.is_empty() {
                t.add_css_class("settings-dim");
            } else {
                t.add_css_class("settings-label");
            }
            body.append(&t);
            if !detail.is_empty() {
                let dl = dim(&detail);
                dl.set_wrap(false);
                dl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                body.append(&dl);
            }
            tile.set_child(Some(&body));
            tile.update_property(&[Property::Label(&format!(
                "Edit the {}{}: {}",
                head_text.to_lowercase(),
                if d.in_use(view) { ", in use" } else { "" },
                if title.is_empty() {
                    "not set up"
                } else {
                    &title
                }
            ))]);
            let app = self.clone();
            tile.connect_toggled(move |b| {
                if b.is_active() && app.view.borrow().setup != view {
                    app.view.borrow_mut().setup = view;
                    let app = app.clone();
                    glib::idle_add_local_once(move || app.render());
                }
            });
            tiles.append(&tile);
            if first.is_none() {
                first = Some(tile);
            }
        }
        c.append(&tiles);
        c.upcast()
    }

    fn flip_source(self: &Rc<Self>, next: &str) {
        let schema = match self.schema() {
            Some(s) => s,
            None => return,
        };
        let d = Dictation::from_schema(&schema);
        {
            let mut v = self.view.borrow_mut();
            v.source_notice.clear();
            if next == "cloud" && d.cloud_engine.is_empty() {
                // Nothing to dictate with yet: show the providers, and flip
                // once one is picked, rather than writing a source that
                // would stay local.
                v.setup = SetupView::Cloud;
                v.section = sv::CLOUD_SECTION.into();
                v.pending_cloud_flip = true;
                drop(v);
                let app = self.clone();
                glib::idle_add_local_once(move || app.render());
                return;
            }
            v.pending_cloud_flip = false;
            v.setup = if next == "cloud" {
                SetupView::Cloud
            } else {
                SetupView::Local
            };
        }
        self.set("dictation.source", next);
    }

    fn use_provider(self: &Rc<Self>, p: &Provider) {
        let schema = self.schema();
        self.set("dictation.cloud_engine", &p.engine);
        match p.kind {
            ProviderKind::Preset => self.set("whisper.remote_provider", &p.preset),
            ProviderKind::Custom => {
                let written = schema
                    .as_ref()
                    .and_then(|s| s.key("whisper.remote_provider"))
                    .is_some_and(|k| !k.file_value.is_null());
                if written {
                    self.unset("whisper.remote_provider");
                }
            }
            ProviderKind::Engine => {}
        }
        if std::mem::take(&mut self.view.borrow_mut().pending_cloud_flip) {
            self.set("dictation.source", "cloud");
        }
    }

    fn local_migration_banner(self: &Rc<Self>, d: &Dictation) -> Option<gtk4::Widget> {
        let current = d.local_setup_engine();
        let (retired, offer_titles) = {
            let data = self.data.borrow();
            let retired = sv::is_retired_local_engine(&current, &data.engines);
            let offers: Vec<String> = data
                .upgrade_status
                .as_ref()
                .and_then(|u| u.get("offers"))
                .and_then(Json::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|o| {
                            o.get("title")
                                .or_else(|| o.get("model"))
                                .and_then(Json::as_str)
                                .map(str::to_string)
                        })
                        .collect()
                })
                .unwrap_or_default();
            (retired, offers)
        };
        if !retired && offer_titles.is_empty() {
            return None;
        }
        let c = card();
        c.add_css_class("accent");
        c.set_widget_name("localMigrationBanner");
        c.append(&heading(if retired {
            "1.x engine migration required"
        } else {
            "Model update available"
        }));
        if retired {
            let msg = text(&format!(
                "Your config uses the retired 1.x ONNX engine \u{201c}{}\u{201d}. \
                 Select a VoxASR GGUF model below or run `voxtype setup migrate` to migrate.",
                sv::engine_label(&current)
            ));
            msg.add_css_class("settings-urgent");
            c.append(&msg);
        }
        if !offer_titles.is_empty() {
            c.append(&dim(&format!(
                "Recommended updates: {}. Run `voxtype setup migrate` to apply automatically.",
                offer_titles.join(", ")
            )));
        }
        Some(c.upcast())
    }

    fn local_models_card(self: &Rc<Self>, schema: &Schema, d: &Dictation) -> gtk4::Widget {
        let c = card();
        c.add_css_class("accent");
        c.set_widget_name("localModelsCard");

        let active_engine = d.local_setup_engine();
        let active_model = schema
            .model_key_for(&active_engine)
            .map(|k| sv::json_text(&k.value))
            .unwrap_or_default();
        let (catalog, engines_meta) = {
            let data = self.data.borrow();
            (data.catalog.clone(), data.engines.clone())
        };
        let retired = sv::is_retired_local_engine(&active_engine, &engines_meta);
        let filter_options = catalog.family_filter_options();
        let default_family = catalog.default_family(&active_engine, &active_model, &engines_meta);
        let selected_family = {
            let stored = self.view.borrow().selected_family.clone();
            match stored {
                Some(ref f) if filter_options.iter().any(|opt| opt.id == *f) => f.clone(),
                _ => default_family,
            }
        };

        // Header: passive VoxASR backend info on the left, Model family filter on the right.
        let top = hbox(12);
        let left = vbox(3);
        left.set_hexpand(true);
        left.append(&heading("Local models"));
        let backend_line = text(&catalog.backend.display_line());
        backend_line.set_widget_name("localBackendInfo");
        backend_line.add_css_class("settings-label");
        left.append(&backend_line);
        if !retired && !active_model.is_empty() {
            let active_lbl = dim(&format!("Active model: {active_model}"));
            active_lbl.set_widget_name("localActiveModel");
            left.append(&active_lbl);
        }
        left.append(&dim(
            "Filter local models by family. Download fetches weights only; Use switches your \
             local model transparently without changing Cloud dictation.",
        ));
        top.append(&left);

        let filter_box = vbox(4);
        filter_box.set_valign(gtk4::Align::Center);
        let filter_label = heading("Model family");
        filter_box.append(&filter_label);
        let family_ids: Vec<String> = filter_options.iter().map(|f| f.id.clone()).collect();
        let family_labels: Vec<&str> = filter_options.iter().map(|f| f.label.as_str()).collect();
        let dd = gtk4::DropDown::from_strings(&family_labels);
        dd.set_widget_name("localModelFamilyFilter");
        let selected_idx = family_ids
            .iter()
            .position(|id| *id == selected_family)
            .unwrap_or(0);
        dd.set_selected(selected_idx as u32);
        labelled(&dd, &filter_label, None);
        {
            let app = self.clone();
            let current_family = selected_family.clone();
            dd.connect_selected_notify(move |dd| {
                if let Some(next) = family_ids.get(dd.selected() as usize) {
                    if *next != current_family {
                        app.view.borrow_mut().selected_family = Some(next.clone());
                        let app = app.clone();
                        glib::idle_add_local_once(move || app.render());
                    }
                }
            });
        }
        filter_box.append(&dd);
        top.append(&filter_box);
        c.append(&top);

        for tag in ["engine", "download"] {
            if let Some(e) = self.errors.borrow().get(tag) {
                let l = text(e);
                l.add_css_class("settings-error");
                l.set_accessible_role(gtk4::AccessibleRole::Alert);
                c.append(&l);
            }
        }

        let filtered = catalog.filtered_models(&selected_family, &active_engine, &active_model);
        if filtered.is_empty() {
            c.append(&dim(if catalog.models.is_empty() {
                "Model list unavailable \u{2014} voxtype info models --json returned nothing."
            } else {
                "No downloadable models in this family."
            }));
            return c.upcast();
        }

        let list = gtk4::ListBox::new();
        list.set_selection_mode(gtk4::SelectionMode::None);
        list.add_css_class("boxed-list");
        list.update_property(&[Property::Label("Local models")]);

        let active_dl = self
            .download
            .borrow()
            .as_ref()
            .map(|dl| (dl.first_run, dl.model.clone(), dl.pct, dl.file.clone()));
        let download_busy = active_dl.is_some();

        for entry in filtered {
            let is_configured =
                !retired && entry.engine == active_engine && entry.name == active_model;
            let row = gtk4::ListBoxRow::new();
            row.set_activatable(false);
            row.set_widget_name(&format!("modelRow:{}", entry.name));

            let outer = hbox(10);
            outer.set_margin_top(8);
            outer.set_margin_bottom(8);
            outer.set_margin_start(10);
            outer.set_margin_end(10);

            let info = vbox(2);
            info.set_hexpand(true);
            let title_row = hbox(8);
            let name_lbl = text(&entry.name);
            if is_configured {
                name_lbl.add_css_class("settings-label");
            }
            title_row.append(&name_lbl);
            if selected_family == "all" && !entry.family_label.is_empty() {
                let fam = gtk4::Label::new(Some(&entry.family_label));
                fam.add_css_class("settings-dim");
                title_row.append(&fam);
            }
            info.append(&title_row);

            let mut meta_parts = vec![if entry.installed {
                "installed".to_string()
            } else {
                "not downloaded".to_string()
            }];
            if let Some(lic) = &entry.license {
                meta_parts.push(format!("License: {lic}"));
            }
            info.append(&dim(&meta_parts.join("  \u{b7}  ")));
            outer.append(&info);

            let is_downloading = active_dl
                .as_ref()
                .is_some_and(|(first_run, m, _, _)| !first_run && m == &entry.name);
            if is_downloading {
                let dl_box = hbox(8);
                dl_box.set_valign(gtk4::Align::Center);
                if let Some(dl) = self.download.borrow().as_ref() {
                    dl_box.append(&progress_line(dl));
                }
                let cancel = gtk4::Button::with_label("Cancel");
                let app = self.clone();
                cancel.connect_clicked(move |_| app.cancel_download());
                dl_box.append(&cancel);
                outer.append(&dl_box);
            } else if is_configured {
                let badge = gtk4::Label::new(Some("configured"));
                badge.add_css_class("settings-badge");
                badge.set_valign(gtk4::Align::Center);
                outer.append(&badge);
            } else if entry.installed {
                let use_btn = gtk4::Button::with_label("Use");
                use_btn.set_widget_name(&format!("useModel:{}", entry.name));
                use_btn.set_valign(gtk4::Align::Center);
                use_btn.set_sensitive(!self.writing.get());
                use_btn.update_property(&[Property::Label(&format!("Use {}", entry.name))]);
                let app = self.clone();
                let owned = entry.clone();
                use_btn.connect_clicked(move |_| app.select_local_model(&owned));
                outer.append(&use_btn);
            } else {
                let dl_btn = gtk4::Button::with_label("Download");
                dl_btn.set_widget_name(&format!("downloadModel:{}", entry.name));
                dl_btn.set_valign(gtk4::Align::Center);
                dl_btn.set_sensitive(!download_busy);
                dl_btn.update_property(&[Property::Label(&format!("Download {}", entry.name))]);
                let app = self.clone();
                let name = entry.name.clone();
                let arg = entry
                    .download_arg
                    .clone()
                    .unwrap_or_else(|| entry.name.clone());
                dl_btn.connect_clicked(move |_| {
                    app.start_download(
                        name.clone(),
                        strings(&[
                            "setup",
                            "--download",
                            "--no-post-install",
                            "--model",
                            &arg,
                            "--progress-format",
                            "json",
                        ]),
                        false,
                    )
                });
                outer.append(&dl_btn);
            }

            row.set_child(Some(&outer));
            list.append(&row);
        }
        c.append(&list);
        c.upcast()
    }

    fn hosted_cloud_card(self: &Rc<Self>, schema: &Schema, d: &Dictation) -> gtk4::Widget {
        let c = card();
        c.set_widget_name("hostedCloudCard");
        c.append(&heading("HOSTED"));

        let (status, err_msg, busy) = {
            let data = self.data.borrow();
            (
                data.hosted_status.clone(),
                data.hosted_error.clone(),
                data.hosted_busy,
            )
        };
        let started = status.as_ref().is_some_and(sv::HostedCloudStatus::started);
        let device_error = status.as_ref().and_then(|s| s.device_error.clone());
        let selected = d.cloud_engine == sv::HOSTED_ENGINE;

        let line = hbox(10);
        let left = vbox(2);
        left.set_hexpand(true);
        let title = text(sv::HOSTED_LABEL);
        title.add_css_class("settings-label");
        left.append(&title);
        let subtitle_text = if started {
            status
                .as_ref()
                .map(sv::HostedCloudStatus::usage_line)
                .unwrap_or_else(|| "Free tier: started on this computer".into())
        } else {
            sv::HOSTED_SUBTITLE.into()
        };
        let subtitle = dim(&subtitle_text);
        subtitle.set_widget_name("hostedCloudSubtitle");
        left.append(&subtitle);
        line.append(&left);

        if !started {
            let start = gtk4::Button::with_label(if busy {
                "Starting..."
            } else {
                "Start free tier"
            });
            start.set_widget_name("hostedStartFreeTier");
            start.add_css_class("suggested-action");
            start.set_valign(gtk4::Align::Center);
            start.set_sensitive(!busy && device_error.is_none());
            let app = self.clone();
            start.connect_clicked(move |_| app.open_hosted_consent(false));
            line.append(&start);
        } else if selected {
            let cur = gtk4::Label::new(Some("current"));
            cur.set_widget_name("hostedCloudCurrent");
            cur.add_css_class("settings-badge");
            cur.set_valign(gtk4::Align::Center);
            line.append(&cur);
        } else {
            let use_btn = gtk4::Button::with_label("Use");
            use_btn.set_widget_name("hostedCloudUse");
            use_btn.set_valign(gtk4::Align::Center);
            use_btn.set_sensitive(!self.writing.get());
            let app = self.clone();
            use_btn.connect_clicked(move |_| {
                app.set("dictation.cloud_engine", sv::HOSTED_ENGINE);
                if std::mem::take(&mut app.view.borrow_mut().pending_cloud_flip) {
                    app.set("dictation.source", "cloud");
                }
            });
            line.append(&use_btn);
        }
        c.append(&line);

        let privacy = dim(sv::HOSTED_PRIVACY);
        privacy.set_widget_name("hostedCloudPrivacy");
        c.append(&privacy);

        if let Some(err) = device_error.as_deref() {
            let l = text(err);
            l.add_css_class("settings-error");
            l.set_accessible_role(gtk4::AccessibleRole::Alert);
            c.append(&l);
        }
        if !err_msg.is_empty() {
            let l = text(&err_msg);
            l.set_widget_name("hostedCloudError");
            l.add_css_class("settings-error");
            l.set_accessible_role(gtk4::AccessibleRole::Alert);
            c.append(&l);
        }

        if started || selected {
            c.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
            // Model radio: voxtype-cloud.model
            let current_model = {
                let v = schema.value_text("voxtype-cloud.model");
                if v.is_empty() {
                    sv::HOSTED_MODELS[0].0.to_string()
                } else {
                    v
                }
            };
            let model_box = vbox(4);
            let ml = text("Model");
            ml.add_css_class("settings-label");
            model_box.append(&ml);
            let mut group: Option<gtk4::CheckButton> = None;
            for (id, label) in sv::HOSTED_MODELS {
                let radio = gtk4::CheckButton::with_label(label);
                radio.set_widget_name(&format!("hostedModel:{id}"));
                if let Some(g) = &group {
                    radio.set_group(Some(g));
                }
                radio.set_active(current_model == id);
                let app = self.clone();
                let current = current_model.clone();
                radio.connect_toggled(move |b| {
                    if b.is_active() && current != id {
                        app.set("voxtype-cloud.model", id);
                    }
                });
                model_box.append(&radio);
                if group.is_none() {
                    group = Some(radio);
                }
            }
            c.append(&model_box);

            // Bridge toggle: voxtype-cloud.bridge
            let bridge_on = schema
                .key("voxtype-cloud.bridge")
                .is_some_and(|k| k.value == Json::Bool(true));
            let bridge_row = hbox(12);
            let bl = text("Cloud while downloading");
            bl.add_css_class("settings-label");
            bl.set_hexpand(true);
            let sw = gtk4::Switch::new();
            sw.set_widget_name("voxtype-cloud.bridge");
            sw.set_active(bridge_on);
            sw.set_valign(gtk4::Align::Center);
            labelled(&sw, &bl, None);
            let app = self.clone();
            sw.connect_state_set(move |_, active| {
                app.set(
                    "voxtype-cloud.bridge",
                    if active { "true" } else { "false" },
                );
                glib::Propagation::Proceed
            });
            bridge_row.append(&bl);
            bridge_row.append(&sw);
            c.append(&bridge_row);
        }

        c.upcast()
    }

    fn open_hosted_consent(self: &Rc<Self>, activate: bool) {
        if self.data.borrow().hosted_busy {
            return;
        }
        {
            let mut d = self.data.borrow_mut();
            d.hosted_busy = true;
            d.hosted_error.clear();
        }
        self.render();
        let app = self.clone();
        glib::spawn_future_local(async move {
            let doc = app.cli.json(&["cloud", "device-id", "--json"]).await;
            app.data.borrow_mut().hosted_busy = false;
            let Some(info) = doc.as_ref().and_then(sv::HostedDeviceInfo::parse) else {
                app.data.borrow_mut().hosted_error =
                    "Could not read this computer's device ID.".into();
                app.render();
                return;
            };
            app.render();

            let dialog = gtk4::Window::builder()
                .title(sv::HOSTED_CONSENT_TITLE)
                .transient_for(&app.window)
                .modal(true)
                .resizable(false)
                .default_width(440)
                .build();
            let body = vbox(12);
            body.set_margin_top(18);
            body.set_margin_bottom(18);
            body.set_margin_start(18);
            body.set_margin_end(18);
            let h = heading(sv::HOSTED_CONSENT_TITLE);
            body.append(&h);
            body.append(&text(&info.consent_body()));

            let actions = hbox(8);
            actions.set_halign(gtk4::Align::End);
            let cancel = gtk4::Button::with_label("Not now");
            {
                let d = dialog.clone();
                cancel.connect_clicked(move |_| d.close());
            }
            let confirm = gtk4::Button::with_label("Start free tier");
            confirm.add_css_class("suggested-action");
            {
                let d = dialog.clone();
                let app2 = app.clone();
                confirm.connect_clicked(move |_| {
                    d.close();
                    app2.start_hosted_trial(activate);
                });
            }
            actions.append(&cancel);
            actions.append(&confirm);
            body.append(&actions);
            dialog.set_child(Some(&body));
            dialog.present();
        });
    }

    fn start_hosted_trial(self: &Rc<Self>, activate: bool) {
        {
            let mut d = self.data.borrow_mut();
            d.hosted_busy = true;
            d.hosted_error.clear();
        }
        self.render();
        let app = self.clone();
        glib::spawn_future_local(async move {
            let mut args = strings(&["cloud", "trial", "--yes", "--json"]);
            if !activate {
                args.push("--no-activate".into());
            }
            let out = app.cli.run(args, None).await;
            let parsed = serde_json::from_str::<Json>(out.stdout.trim())
                .ok()
                .and_then(|v| sv::HostedTrialResult::parse(&v));
            let mut restart_needed = false;
            match parsed {
                Some(res) if res.ok => {
                    restart_needed = res.restart_required;
                }
                Some(res) => {
                    let msg = res.error.unwrap_or_else(|| out.error_line());
                    let mut d = app.data.borrow_mut();
                    d.hosted_error = msg;
                    d.hosted_busy = false;
                    drop(d);
                    app.render();
                    return;
                }
                None if !out.ok => {
                    let mut d = app.data.borrow_mut();
                    d.hosted_error = out.error_line();
                    d.hosted_busy = false;
                    drop(d);
                    app.render();
                    return;
                }
                None => {}
            }
            if restart_needed {
                app.data.borrow_mut().hosted_restart_required = true;
            }
            if activate {
                app.data.borrow_mut().first_run_dismissed = true;
            }
            if let Some(status) = app
                .cli
                .json(&["cloud", "status", "--json"])
                .await
                .as_ref()
                .and_then(sv::HostedCloudStatus::parse)
            {
                app.data.borrow_mut().hosted_status = Some(status);
            }
            app.data.borrow_mut().hosted_busy = false;
            app.reload(false).await;
            app.refresh_hosted_online();
        });
    }

    fn provider_card(self: &Rc<Self>, schema: &Schema, d: &Dictation) -> gtk4::Widget {
        let c = card();
        c.append(&heading(if sv::has_hosted_cloud(schema) {
            "Your own account"
        } else {
            "Cloud provider"
        }));
        c.append(&dim(
            "Click a provider to dictate with it when Cloud is on. Cloud dictation sends your \
             audio to that provider, billed to your account there. Each provider keeps its own \
             settings, and your local setup stays as it is.",
        ));
        if self.view.borrow().pending_cloud_flip {
            let l = text("Pick a provider to dictate with Cloud.");
            l.add_css_class("settings-label");
            l.set_widget_name("cloudPendingFlip");
            c.append(&l);
        }
        let providers = self.providers(schema);
        if providers.is_empty() {
            c.append(&dim("This voxtype build reports no cloud providers."));
        }
        for k in ["dictation.cloud_engine", "whisper.remote_provider"] {
            if let Some(e) = self.errors.borrow().get(k) {
                let l = text(e);
                l.add_css_class("settings-error");
                l.set_accessible_role(gtk4::AccessibleRole::Alert);
                c.append(&l);
            }
        }
        let list = gtk4::ListBox::new();
        list.set_selection_mode(gtk4::SelectionMode::None);
        list.add_css_class("boxed-list");
        list.update_property(&[Property::Label("Cloud providers")]);
        for p in &providers {
            let row = gtk4::ListBoxRow::new();
            row.set_widget_name(&format!("provider:{}", p.id));
            // The whole row is the switch: click, Enter or Space.
            row.set_activatable(!p.configured);
            row.update_property(&[Property::Label(&if p.configured {
                format!("{}, current", p.label)
            } else {
                format!("Use {} for Cloud", p.label)
            })]);
            row.set_child(Some(&self.provider_row(schema, d, p)));
            list.append(&row);
        }
        {
            let (app, providers) = (self.clone(), providers.clone());
            list.connect_row_activated(move |_, row| {
                let id = row.widget_name();
                if let Some(p) = providers
                    .iter()
                    .find(|p| format!("provider:{}", p.id) == id.as_str())
                {
                    if !p.configured && !app.writing.get() {
                        app.use_provider(p);
                    }
                }
            });
        }
        c.append(&list);
        c.upcast()
    }

    /// One provider: name, facts and key status, its buttons, and under it
    /// the key help and its settings when open (always for the current one).
    fn provider_row(self: &Rc<Self>, schema: &Schema, d: &Dictation, p: &Provider) -> gtk4::Box {
        let outer = vbox(6);
        outer.set_margin_top(8);
        outer.set_margin_bottom(8);
        outer.set_margin_start(10);
        outer.set_margin_end(10);
        let line = hbox(10);
        let left = vbox(1);
        left.set_hexpand(true);
        let name = text(&p.label);
        if p.configured {
            name.add_css_class("settings-label");
        }
        left.append(&name);
        let facts = p.facts();
        if !facts.is_empty() {
            let f = dim(&facts);
            f.set_widget_name(&format!("providerFacts:{}", p.id));
            left.append(&f);
        }
        if !p.key_text.is_empty() {
            let k = dim(&p.key_text);
            k.set_widget_name(&format!("providerKey:{}", p.id));
            if p.key_missing {
                k.add_css_class("settings-error");
            }
            left.append(&k);
        }
        line.append(&left);

        let (key_open, settings_open) = {
            let v = self.view.borrow();
            (
                v.open_keys.contains(&p.id)
                    || (p.configured && p.key_missing && !v.closed_keys.contains(&p.id)),
                v.open_settings.contains(&p.id),
            )
        };
        if !p.key_ok {
            let b = gtk4::ToggleButton::with_label(if p.key_missing { "Add key" } else { "Key" });
            b.set_widget_name(&format!("addKey:{}", p.id));
            b.set_valign(gtk4::Align::Center);
            b.set_active(key_open);
            b.set_tooltip_text(Some(&format!("Where the API key for {} goes", p.label)));
            let (app, id) = (self.clone(), p.id.clone());
            b.connect_toggled(move |b| {
                let mut v = app.view.borrow_mut();
                if b.is_active() {
                    v.open_keys.insert(id.clone());
                    v.closed_keys.remove(&id);
                } else {
                    v.open_keys.remove(&id);
                    v.closed_keys.insert(id.clone());
                }
                drop(v);
                let app = app.clone();
                glib::idle_add_local_once(move || app.render());
            });
            line.append(&b);
        }
        let settings = sv::provider_settings(schema, p);
        if !p.configured && !settings.is_empty() {
            let b = gtk4::ToggleButton::with_label("Settings");
            b.set_widget_name(&format!("providerSettings:{}", p.id));
            b.set_valign(gtk4::Align::Center);
            b.set_active(settings_open);
            b.set_tooltip_text(Some(&format!(
                "Change {}'s settings without switching to it",
                p.label
            )));
            let (app, id) = (self.clone(), p.id.clone());
            b.connect_toggled(move |b| {
                let mut v = app.view.borrow_mut();
                if b.is_active() {
                    v.open_settings.insert(id.clone());
                } else {
                    v.open_settings.remove(&id);
                }
                drop(v);
                let app = app.clone();
                glib::idle_add_local_once(move || app.render());
            });
            line.append(&b);
        }
        if p.configured {
            let cur = gtk4::Label::new(Some("current"));
            cur.set_widget_name(&format!("providerCurrent:{}", p.id));
            cur.add_css_class("settings-badge");
            line.append(&cur);
        }
        outer.append(&line);

        // Stays open after a save, to show what voxtype said about it.
        if key_open {
            outer.append(&self.key_box(p));
        }
        if p.configured || settings_open {
            for k in settings {
                outer.append(&self.key_row(schema, d, k, false));
            }
        }
        outer
    }

    /// Where a provider's key goes. With a CLI that has `voxtype keys set`
    /// and an engine it accepts, a password entry saves the key through it
    /// (on stdin, never the command line); otherwise the window says where
    /// voxtype looks and offers a command to copy.
    fn key_box(self: &Rc<Self>, p: &Provider) -> gtk4::Box {
        let b = vbox(6);
        b.set_widget_name(&format!("keyHelp:{}", p.id));
        let id = sv::key_id(p).to_string();
        let settable = p.kind != ProviderKind::Custom
            && self.cli_has("keys-set")
            && self.data.borrow().key_file_engines.contains(&id);
        let tag = format!("key:{id}");
        let help = sv::key_help(p, settable);
        b.append(&dim(&help.text));
        if settable {
            let row = hbox(8);
            let entry = gtk4::PasswordEntry::new();
            entry.set_widget_name(&format!("keyEntry:{}", p.id));
            entry.set_show_peek_icon(true);
            entry.set_hexpand(true);
            entry.set_placeholder_text(Some(&format!("Paste the {} API key", p.label)));
            entry.update_property(&[Property::Label(&format!("API key for {}", p.label))]);
            let saving = self.queue.borrow().iter().any(|j| j.tag == tag)
                || (self.writing.get() && self.saving_key.borrow().as_deref() == Some(&tag));
            let save = gtk4::Button::with_label(if saving { "Saving" } else { "Save key" });
            save.set_widget_name(&format!("saveKey:{}", p.id));
            save.add_css_class("suggested-action");
            // Off while the entry is empty or any key is being saved.
            let busy = self.saving_key.borrow().is_some();
            save.set_sensitive(false);
            {
                let save = save.clone();
                entry.connect_changed(move |e| {
                    save.set_sensitive(!busy && !e.text().trim().is_empty());
                });
            }
            {
                // Escape clears the field.
                let keys = gtk4::EventControllerKey::new();
                let e = entry.clone();
                keys.connect_key_pressed(move |_, key, _, _| {
                    if key == gdk::Key::Escape {
                        e.set_text("");
                        return glib::Propagation::Stop;
                    }
                    glib::Propagation::Proceed
                });
                entry.add_controller(keys);
            }
            let submit = {
                let (app, entry, id, tag) = (self.clone(), entry.clone(), id.clone(), tag.clone());
                Rc::new(move || {
                    let key = entry.text().trim().to_string();
                    if key.is_empty() || app.saving_key.borrow().is_some() {
                        return;
                    }
                    // Out of the widget at once; it lives only in the
                    // write's stdin from here, never a command line or log.
                    entry.set_text("");
                    *app.saving_key.borrow_mut() = Some(tag.clone());
                    app.enqueue(&tag, strings(&["keys", "set", &id]), Some(key + "\n"));
                })
            };
            {
                let f = submit.clone();
                save.connect_clicked(move |_| f());
            }
            entry.connect_activate(move |_| submit());
            row.append(&entry);
            row.append(&save);
            b.append(&row);
        } else if let Some(cmd) = help.command {
            b.append(&copy_block(self, &cmd, "the key command"));
        }
        if let Some(n) = self.notices.borrow().get(&tag) {
            let l = text(n);
            l.add_css_class("settings-dim");
            l.set_widget_name(&format!("keyNotice:{}", p.id));
            b.append(&l);
        }
        if let Some(e) = self.errors.borrow().get(&tag) {
            let l = text(e);
            l.add_css_class("settings-error");
            l.set_accessible_role(gtk4::AccessibleRole::Alert);
            b.append(&l);
        }
        b
    }

    // -------------------------------------------------------- profiles

    fn build_profiles(self: &Rc<Self>, page: &gtk4::Box, schema: &Schema, d: &Dictation) {
        page.append(&dim(
            "A profile is a second way to dictate, started from its own shortcut. It can use \
             the other setup (Cloud while plain dictation is Local, or the reverse) or one \
             engine, with its own model, language and streaming.",
        ));
        let providers = self.providers(schema);
        let cloud_label = providers
            .iter()
            .find(|p| p.configured)
            .map(|p| p.label.clone());
        let compiled = self.compiled_fn();
        let options = sv::profile_engine_options(schema, d, cloud_label.as_deref(), &compiled);
        // A voxtype from before 1.4.0's profile commands lists no
        // profile_keys and cannot write profiles: show them, read-only.
        let editable = schema.cli_has("profile-keys") && !schema.profile_keys.is_empty();
        if !editable {
            let l = text(
                "This voxtype can't edit profiles yet. Edit [profiles] in config.toml, or \
                 update voxtype.",
            );
            l.add_css_class("settings-notice");
            l.set_widget_name("profilesReadOnly");
            page.append(&l);
            for (pname, profile) in &schema.profiles {
                let card = self.profile_card(schema, d, pname, profile, &options);
                card.set_sensitive(false);
                page.append(&card);
            }
            return;
        }

        // New profile.
        let create = card();
        let row = hbox(8);
        let name = gtk4::Entry::new();
        name.set_widget_name("newProfileName");
        name.set_hexpand(true);
        name.set_placeholder_text(Some("New profile name, such as code or meeting"));
        name.update_property(&[Property::Label("New profile name")]);
        let engines: Vec<(String, String)> = options
            .iter()
            .filter(|(v, _)| !v.is_empty())
            .cloned()
            .collect();
        let labels: Vec<&str> = engines.iter().map(|(_, l)| l.as_str()).collect();
        let engine = gtk4::DropDown::from_strings(&labels);
        engine.set_widget_name("newProfileEngine");
        engine.update_property(&[Property::Label("New profile's engine")]);
        let default = d.new_profile_engine();
        engine.set_selected(engines.iter().position(|(v, _)| v == default).unwrap_or(0) as u32);
        let add = gtk4::Button::with_label("Add profile");
        add.set_widget_name("addProfile");
        let problem = text("");
        problem.add_css_class("settings-error");
        problem.set_visible(false);
        let add_fn = {
            let (app, name, engine, problem, profiles) = (
                self.clone(),
                name.clone(),
                engine.clone(),
                problem.clone(),
                schema.profiles.clone(),
            );
            move || {
                let n = name.text().trim().to_string();
                if let Some(why) = sv::profile_name_problem(&n, &profiles, "") {
                    problem.set_text(&why);
                    problem.set_visible(true);
                    return;
                }
                let Some((value, _)) = engines.get(engine.selected() as usize) else {
                    return;
                };
                name.set_text("");
                app.set(&sv::profile_key(&n, "engine"), value);
            }
        };
        let add_fn = Rc::new(add_fn);
        {
            let f = add_fn.clone();
            add.connect_clicked(move |_| f());
        }
        name.connect_activate(move |_| add_fn());
        row.append(&name);
        row.append(&engine);
        row.append(&add);
        create.append(&row);
        create.append(&problem);
        // A failed create has no card of its own to show its error on.
        for (key, error) in self.errors.borrow().iter() {
            let name = key
                .strip_prefix("profiles.")
                .and_then(|rest| rest.split('.').next());
            if name.is_some_and(|n| !schema.profiles.contains_key(n)) {
                let l = text(error);
                l.add_css_class("settings-error");
                l.set_accessible_role(gtk4::AccessibleRole::Alert);
                create.append(&l);
            }
        }
        page.append(&create);

        if schema.profiles.is_empty() {
            page.append(&dim("No profiles yet."));
        }
        for (pname, profile) in &schema.profiles {
            page.append(&self.profile_card(schema, d, pname, profile, &options));
        }
    }

    fn profile_card(
        self: &Rc<Self>,
        schema: &Schema,
        d: &Dictation,
        name: &str,
        profile: &sv::Profile,
        options: &[(String, String)],
    ) -> gtk4::Widget {
        let c = card();
        c.set_accessible_role(gtk4::AccessibleRole::Group);
        c.update_property(&[Property::Label(&format!("Profile {name}"))]);
        // Name, Rename, Delete.
        let top = hbox(8);
        let title = text(name);
        title.add_css_class("settings-page-title");
        title.set_hexpand(true);
        top.append(&title);
        let rename_box = hbox(6);
        rename_box.set_visible(false);
        let rename_entry = gtk4::Entry::new();
        rename_entry.set_text(name);
        rename_entry.set_widget_name(&format!("rename:{name}"));
        rename_entry.update_property(&[Property::Label(&format!("New name for {name}"))]);
        let rename_save = gtk4::Button::with_label("Save");
        let rename_cancel = gtk4::Button::with_label("Cancel");
        rename_box.append(&rename_entry);
        rename_box.append(&rename_save);
        rename_box.append(&rename_cancel);
        top.append(&rename_box);
        let rename = gtk4::Button::with_label("Rename");
        rename.update_property(&[Property::Label(&format!("Rename {name}"))]);
        let delete = gtk4::Button::with_label("Delete");
        delete.update_property(&[Property::Label(&format!("Delete {name}"))]);
        let confirm = gtk4::Button::with_label(&format!("Delete {name}?"));
        rename.set_widget_name(&format!("renameButton:{name}"));
        delete.set_widget_name(&format!("deleteButton:{name}"));
        confirm.set_widget_name(&format!("deleteConfirm:{name}"));
        confirm.add_css_class("destructive-action");
        confirm.set_visible(false);
        let keep = gtk4::Button::with_label("Keep");
        keep.set_visible(false);
        // Renaming needs a CLI with rename-profile.
        let can_rename = schema.cli_has("config-rename-profile");
        rename.set_visible(can_rename);
        for b in [&rename, &delete, &confirm, &keep] {
            top.append(b);
        }
        c.append(&top);
        let problem = text("");
        problem.add_css_class("settings-error");
        problem.set_visible(false);
        c.append(&problem);
        {
            let (rb, re, rn, dl) = (
                rename_box.clone(),
                rename_entry.clone(),
                rename.clone(),
                delete.clone(),
            );
            rename.connect_clicked(move |_| {
                rb.set_visible(true);
                rn.set_visible(false);
                dl.set_visible(false);
                re.grab_focus();
            });
        }
        {
            let (rb, rn, dl, pr) = (
                rename_box.clone(),
                rename.clone(),
                delete.clone(),
                problem.clone(),
            );
            rename_cancel.connect_clicked(move |_| {
                rb.set_visible(false);
                rn.set_visible(can_rename);
                dl.set_visible(true);
                pr.set_visible(false);
            });
        }
        let save = {
            let (app, from, entry, problem, profiles) = (
                self.clone(),
                name.to_string(),
                rename_entry.clone(),
                problem.clone(),
                schema.profiles.clone(),
            );
            Rc::new(move || {
                let to = entry.text().trim().to_string();
                if to == from {
                    return;
                }
                if let Some(why) = sv::profile_name_problem(&to, &profiles, &from) {
                    problem.set_text(&why);
                    problem.set_visible(true);
                    return;
                }
                app.enqueue(
                    &format!("profiles.{from}"),
                    strings(&["config", "rename-profile", &from, &to]),
                    None,
                );
            })
        };
        {
            let s = save.clone();
            rename_save.connect_clicked(move |_| s());
        }
        rename_entry.connect_activate(move |_| save());
        {
            let (rn, dl, cf, kp) = (
                rename.clone(),
                delete.clone(),
                confirm.clone(),
                keep.clone(),
            );
            delete.connect_clicked(move |_| {
                rn.set_visible(false);
                dl.set_visible(false);
                cf.set_visible(true);
                kp.set_visible(true);
                kp.grab_focus();
            });
        }
        {
            let (rn, dl, cf, kp) = (
                rename.clone(),
                delete.clone(),
                confirm.clone(),
                keep.clone(),
            );
            keep.connect_clicked(move |_| {
                rn.set_visible(can_rename);
                dl.set_visible(true);
                cf.set_visible(false);
                kp.set_visible(false);
            });
        }
        {
            let (app, n) = (self.clone(), name.to_string());
            confirm.connect_clicked(move |_| {
                let key = format!("profiles.{n}");
                app.enqueue(&key, strings(&["config", "unset", &key]), None);
            });
        }

        let grid = gtk4::Grid::new();
        grid.set_row_spacing(8);
        grid.set_column_spacing(12);
        let mut line = 0;
        let mut field = |label: &str, help: &str, widget: &gtk4::Widget| {
            let l = text(label);
            l.add_css_class("settings-label");
            let h = dim(help);
            h.set_hexpand(true);
            let target = widget
                .downcast_ref::<gtk4::Box>()
                .filter(|b| {
                    b.has_css_class("linked")
                        && b.first_child().is_some_and(|c| c.is::<gtk4::Entry>())
                })
                .and_then(|b| b.first_child())
                .unwrap_or_else(|| widget.clone());
            labelled(&target, &l, Some(&h));
            grid.attach(&l, 0, line, 1, 1);
            grid.attach(widget, 1, line, 1, 1);
            grid.attach(&h, 2, line, 1, 1);
            line += 1;
        };

        // Engine.
        let engine_value = profile.engine.clone().unwrap_or_default();
        let mut engine_opts = options.to_vec();
        if !engine_opts.iter().any(|(v, _)| *v == engine_value) {
            engine_opts.push((engine_value.clone(), sv::engine_label(&engine_value)));
        }
        let labels: Vec<&str> = engine_opts.iter().map(|(_, l)| l.as_str()).collect();
        let engine = gtk4::DropDown::from_strings(&labels);
        engine.set_widget_name(&sv::profile_key(name, "engine"));
        engine.set_selected(
            engine_opts
                .iter()
                .position(|(v, _)| *v == engine_value)
                .unwrap_or(0) as u32,
        );
        {
            let (app, key, current) = (
                self.clone(),
                sv::profile_key(name, "engine"),
                engine_value.clone(),
            );
            engine.connect_selected_notify(move |dd| {
                let Some((v, _)) = engine_opts.get(dd.selected() as usize) else {
                    return;
                };
                if *v == current {
                    return;
                }
                if v.is_empty() {
                    app.unset(&key)
                } else {
                    app.set(&key, v)
                }
            });
        }
        field(
            "Engine",
            "Local or Cloud follows that setup, so changing the setup changes this profile too. \
             An engine name pins that engine.",
            engine.upcast_ref(),
        );

        // Model.
        let model_engine = sv::profile_model_engine(d, &engine_value);
        let installed: Vec<(String, String)> = self
            .data
            .borrow()
            .catalog
            .by_engine
            .get(&model_engine)
            .map(|l| {
                l.iter()
                    .filter(|m| m.installed)
                    .map(|m| (m.name.clone(), m.name.clone()))
                    .collect()
            })
            .unwrap_or_default();
        let model_value = profile.model.clone().unwrap_or_default();
        let has_catalog = !installed.is_empty();
        let model = self.entry_with_options(
            &sv::profile_key(name, "model"),
            &model_value,
            installed,
            Control::Text { secret: false },
            true,
        );
        field(
            "Model",
            if has_catalog {
                "Default uses the model the engine is set up with."
            } else {
                "Default uses the model the engine is set up with. Type a model name to override it."
            },
            &model,
        );

        // Language.
        let language = self.entry_with_options(
            &sv::profile_key(name, "language"),
            profile.language.as_deref().unwrap_or_default(),
            Vec::new(),
            Control::Text { secret: false },
            true,
        );
        field(
            "Language",
            "A language code such as en or cs, or auto. Default uses the engine's language.",
            &language,
        );

        // Streaming.
        let streaming = hbox(0);
        streaming.add_css_class("linked");
        streaming.set_accessible_role(gtk4::AccessibleRole::Group);
        let current = match profile.streaming {
            Some(true) => "on",
            Some(false) => "off",
            None => "",
        };
        let mut group: Option<gtk4::ToggleButton> = None;
        for (value, label) in [("", "Default"), ("on", "On"), ("off", "Off")] {
            let b = gtk4::ToggleButton::with_label(label);
            b.set_widget_name(&format!("{}:{value}", sv::profile_key(name, "streaming")));
            if let Some(g) = &group {
                b.set_group(Some(g));
            }
            b.set_active(current == value);
            let (app, key) = (self.clone(), sv::profile_key(name, "streaming"));
            b.connect_toggled(move |b| {
                if !b.is_active() || current == value {
                    return;
                }
                match value {
                    "" => app.unset(&key),
                    "on" => app.set(&key, "true"),
                    _ => app.set(&key, "false"),
                }
            });
            streaming.append(&b);
            if group.is_none() {
                group = Some(b);
            }
        }
        field(
            "Streaming",
            "Types text while you speak, on engines that stream. Default uses the engine's setting.",
            streaming.upcast_ref(),
        );
        c.append(&grid);

        // Messages for the card's own fields and the profile itself; the
        // rows below show their own.
        let prefix = format!("profiles.{name}");
        let own = |k: &str| {
            k == prefix
                || sv::PROFILE_CARD_FIELDS
                    .iter()
                    .any(|f| k == sv::profile_key(name, f))
        };
        for (k, n) in self.notices.borrow().iter() {
            if own(k) {
                let l = text(n);
                l.add_css_class("settings-notice");
                c.append(&l);
            }
        }
        for (k, e) in self.errors.borrow().iter() {
            if own(k) {
                let l = text(e);
                l.add_css_class("settings-error");
                l.set_accessible_role(gtk4::AccessibleRole::Alert);
                c.append(&l);
            }
        }
        // The rest of the profile's fields, from the schema, so a field the
        // CLI adds appears here without work.
        let dictation = Dictation::from_schema(schema);
        for spec in &schema.profile_keys {
            if sv::PROFILE_CARD_FIELDS.contains(&spec.key.as_str()) {
                continue;
            }
            let row = sv::profile_field(spec, name, profile);
            c.append(&self.key_row(schema, &dictation, &row, false));
        }

        // How it is started.
        c.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        c.append(&heading("Shortcut"));
        let bound = self
            .data
            .borrow()
            .bindings
            .get(name)
            .cloned()
            .unwrap_or_default();
        if self.desktop == Desktop::Hyprland {
            c.append(&dim(&if bound.is_empty() {
                "No Hyprland binding starts this profile yet.".to_string()
            } else {
                format!(
                    "Started by {}",
                    bound
                        .iter()
                        .map(|b| format!("{}  ({})", b.keys, b.place))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }));
        }
        let help = sv::shortcut_help(self.desktop, name, self.data.borrow().hypr_lua);
        c.append(&dim(&help.text));
        c.append(&copy_block(
            self,
            &help.example,
            &format!("the {name} shortcut"),
        ));
        if let Some((label, argv)) = help.open_settings {
            let b = gtk4::Button::with_label(&label);
            b.set_halign(gtk4::Align::Start);
            let app = self.clone();
            b.connect_clicked(move |_| {
                if Command::new(&argv[0])
                    .args(&argv[1..])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .is_err()
                {
                    app.status.set_text(&format!("Could not open {}.", argv[0]));
                }
            });
            c.append(&b);
        }
        c.upcast()
    }

    // -------------------------------------------------------- health & advisor

    fn basics_health_card(self: &Rc<Self>, health: &sv::HealthView) -> gtk4::Widget {
        let c = card();
        c.set_widget_name("basicsHealthCard");
        let row = hbox(12);
        let left = vbox(2);
        left.set_hexpand(true);
        left.append(&heading("Configuration health"));
        left.append(&dim(&health.summary_banner()));
        row.append(&left);
        let open = gtk4::Button::with_label("Review ›");
        open.set_widget_name("basicsOpenHealth");
        open.set_valign(gtk4::Align::Center);
        let app = self.clone();
        open.connect_clicked(move |_| {
            app.view.borrow_mut().section = sv::HEALTH_SECTION.into();
            app.render();
        });
        row.append(&open);
        c.append(&row);
        c.upcast()
    }

    fn calibration_card(self: &Rc<Self>) -> gtk4::Widget {
        let c = card();
        c.set_widget_name("calibrationCard");
        let row = hbox(12);
        let left = vbox(3);
        left.set_hexpand(true);
        left.append(&heading("Guided Voice Calibration"));
        left.append(&dim(
            "Compare shortlisted local models using short phrases read into your microphone. \
             Recordings stay local and are deleted when calibration ends.",
        ));
        row.append(&left);
        let btn = gtk4::Button::with_label("Calibrate voice");
        btn.set_widget_name("runCalibrateButton");
        btn.set_valign(gtk4::Align::Center);
        let app = self.clone();
        btn.connect_clicked(move |_| app.launch_calibrate());
        row.append(&btn);
        c.append(&row);
        if let Some(msg) = self.notices.borrow().get("calibrate") {
            c.append(&dim(msg));
            c.append(&copy_block(
                self,
                "voxtype setup calibrate",
                "calibration command",
            ));
        }
        c.upcast()
    }

    fn launch_calibrate(self: &Rc<Self>) {
        if !launch_in_terminal(&self.cli, &sv::HealthView::calibrate_args()) {
            self.notices.borrow_mut().insert(
                "calibrate".into(),
                "No terminal emulator found; run this command in your terminal:".into(),
            );
            self.status
                .set_text("Run `voxtype setup calibrate` in a terminal.");
            self.render();
        } else {
            self.status
                .set_text("Launched Guided Voice Calibration in a terminal.");
        }
    }

    fn run_health_cli(self: &Rc<Self>, tag: String, args: Vec<String>, reload_schema: bool) {
        if self.data.borrow().health_busy {
            return;
        }
        {
            let mut d = self.data.borrow_mut();
            d.health_busy = true;
            d.health_error.clear();
            d.health_notice.clear();
        }
        self.render();
        let app = self.clone();
        glib::spawn_future_local(async move {
            let out = app.cli.run(args, None).await;
            let parsed: Option<Json> = serde_json::from_str(out.stdout.trim()).ok();
            {
                let mut d = app.data.borrow_mut();
                d.health_busy = false;
                if !out.ok {
                    d.health_error = out.error_line();
                } else if tag.starts_with("review:") {
                    if let (Some(id), Some(doc)) = (tag.strip_prefix("review:"), parsed) {
                        d.health_reviews.insert(id.to_string(), doc);
                    }
                } else if tag == "cleanup-binaries" {
                    d.binary_cleanup_result = parsed;
                    d.health_notice = "Cleaned up 1.x artifacts.".into();
                } else if tag == "benchmark" {
                    d.health_notice = "Local residency benchmark completed.".into();
                } else if tag == "undo" {
                    d.health_notice = "Restored previous configuration.".into();
                } else if tag.starts_with("apply:") {
                    d.health_notice = "Suggestion applied.".into();
                } else if tag.starts_with("dismiss:") {
                    d.health_notice = "Suggestion dismissed.".into();
                }
            }
            if out.ok && reload_schema {
                app.reload(true).await;
            } else {
                app.reload_health().await;
                app.render();
            }
        });
    }

    fn build_health(self: &Rc<Self>, page: &gtk4::Box) {
        let (health_opt, reviews, busy, notice, err, cleanup_res, legacy_artifacts) = {
            let d = self.data.borrow();
            let legacy_artifacts = d
                .upgrade_status
                .as_ref()
                .and_then(|u| u.get("legacy_artifacts"))
                .and_then(Json::as_array)
                .cloned()
                .unwrap_or_default();
            (
                d.health.clone(),
                d.health_reviews.clone(),
                d.health_busy,
                d.health_notice.clone(),
                d.health_error.clone(),
                d.binary_cleanup_result.clone(),
                legacy_artifacts,
            )
        };
        let Some(health) = health_opt else {
            page.append(&dim(
                "Configuration advisor data is unavailable from this CLI.",
            ));
            return;
        };
        let report = &health.report;

        let summary = text(&health.summary_banner());
        summary.set_widget_name("healthSummary");
        summary.add_css_class(if report.healthy {
            "settings-dim"
        } else {
            "settings-label"
        });
        page.append(&summary);

        if !notice.is_empty() {
            let l = text(&notice);
            l.add_css_class("settings-notice");
            page.append(&l);
        }
        if !err.is_empty() {
            let l = text(&err);
            l.add_css_class("settings-error");
            l.set_accessible_role(gtk4::AccessibleRole::Alert);
            page.append(&l);
        }

        // System & verified acceleration overview
        let env_card = card();
        env_card.set_widget_name("healthEnvironmentCard");
        env_card.append(&heading("System & verified acceleration"));
        let session = format!(
            "Session: {}  \u{b7}  Engine: {} / {} ({})",
            match &report.detected.desktop {
                Some(d) => format!("{} ({d})", report.detected.display_server),
                None => report.detected.display_server.clone(),
            },
            report.configured.engine,
            report.configured.model,
            report.configured.language,
        );
        env_card.append(&dim(&session));
        let accel = format!(
            "Runtime acceleration: {} — {}",
            report.verified_acceleration.state, report.verified_acceleration.explanation
        );
        env_card.append(&dim(&accel));
        if let Some(bench) = &report.benchmark {
            let rss = match (bench.resident_rss_mb, bench.isolated_idle_rss_mb) {
                (Some(r), Some(i)) => format!(" ({r} MiB resident vs {i} MiB idle)"),
                _ => String::new(),
            };
            env_card.append(&dim(&format!(
                "Benchmark ({}): {} ms resident vs {} ms isolated{rss}",
                bench.model, bench.resident_ms, bench.isolated_ms
            )));
        }
        let actions = hbox(8);
        let refresh_btn = gtk4::Button::with_label("Refresh");
        refresh_btn.set_widget_name("healthRefresh");
        refresh_btn.set_sensitive(!busy);
        {
            let app = self.clone();
            refresh_btn.connect_clicked(move |_| {
                let app = app.clone();
                glib::spawn_future_local(async move {
                    app.reload_health().await;
                    app.render();
                });
            });
        }
        let calibrate_btn = gtk4::Button::with_label("Guided voice calibration");
        calibrate_btn.set_widget_name("healthCalibrate");
        calibrate_btn.set_sensitive(!busy);
        {
            let app = self.clone();
            calibrate_btn.connect_clicked(move |_| app.launch_calibrate());
        }
        let bench_btn = gtk4::Button::with_label("Benchmark residency");
        bench_btn.set_widget_name("healthBenchmark");
        bench_btn.set_sensitive(!busy);
        {
            let app = self.clone();
            bench_btn.connect_clicked(move |_| {
                app.run_health_cli("benchmark".into(), sv::HealthView::benchmark_args(), false);
            });
        }
        actions.append(&refresh_btn);
        actions.append(&calibrate_btn);
        actions.append(&bench_btn);
        if let Some(undo) = &report.undo_available {
            let undo_btn = gtk4::Button::with_label(&format!("Undo '{}'", undo.suggestion_id));
            undo_btn.set_widget_name("healthUndo");
            undo_btn.set_sensitive(!busy);
            let app = self.clone();
            undo_btn.connect_clicked(move |_| {
                app.run_health_cli("undo".into(), sv::HealthView::undo_args(), true);
            });
            actions.append(&undo_btn);
        }
        env_card.append(&actions);
        page.append(&env_card);

        if let Some(res) = &cleanup_res {
            let cr = card();
            cr.append(&heading("1.x artifact cleanup result"));
            let removed = res
                .get("removed_paths")
                .and_then(Json::as_array)
                .map(|a| a.len())
                .unwrap_or(0);
            let updated = res
                .get("updated_paths")
                .and_then(Json::as_array)
                .map(|a| a.len())
                .unwrap_or(0);
            cr.append(&dim(&format!(
                "Removed {removed} stale path(s), updated {updated} systemd unit/drop-in(s)."
            )));
            if let Some(errs) = res.get("errors").and_then(Json::as_array) {
                for err_val in errs {
                    if let Some(msg) = err_val.as_str() {
                        let l = text(msg);
                        l.add_css_class("settings-notice");
                        cr.append(&l);
                    }
                }
            }
            if let Some(manual) = res.get("skipped_manual").and_then(Json::as_array) {
                for item in manual {
                    if let Some(pkg) = item.get("owned_by_package").and_then(Json::as_str) {
                        let pkg_note = text(&format!(
                            "Owned by package {pkg} — upgrade or remove with your package manager instead of deleting files directly."
                        ));
                        pkg_note.add_css_class("settings-notice");
                        cr.append(&pkg_note);
                    }
                    if let Some(detail) = item.get("detail").and_then(Json::as_str) {
                        cr.append(&dim(detail));
                    }
                    if let Some(cmd) = item.get("remediation_command").and_then(Json::as_str) {
                        cr.append(&copy_block(self, cmd, "remediation command"));
                    }
                }
            }
            page.append(&cr);
        }

        if report.suggestions.is_empty() {
            let ok_card = card();
            ok_card.append(&text("No configuration suggestions right now."));
            page.append(&ok_card);
            return;
        }

        for s in &report.suggestions {
            let c = card();
            c.set_widget_name(&format!("suggestion:{}", s.id));
            let top = hbox(8);
            let title = text(&s.title);
            title.add_css_class("settings-label");
            title.set_hexpand(true);
            top.append(&title);
            let tag = gtk4::Label::new(Some(&format!(
                "{} · {} confidence · {}",
                s.category.label(),
                s.confidence.label(),
                if s.is_estimate {
                    "estimate"
                } else {
                    "measured"
                }
            )));
            tag.add_css_class("settings-dim");
            top.append(&tag);
            c.append(&top);

            c.append(&text(&s.summary));
            c.append(&dim(&format!("Benefit: {}", s.benefit)));
            c.append(&dim(&format!("Downside: {}", s.downside)));

            if !s.evidence.is_empty() {
                let ev_lines: Vec<String> = s
                    .evidence
                    .iter()
                    .map(|e| format!("• [{}] {}", e.source, e.detail))
                    .collect();
                c.append(&dim(&ev_lines.join("\n")));
            }
            for p in &s.prerequisites {
                let mark = if p.met { "✓" } else { "✗" };
                c.append(&dim(&format!("{mark} {}", p.description)));
                if let Some(cmd) = &p.command {
                    c.append(&copy_block(self, cmd, "prerequisite command"));
                }
            }
            if let Some(preview) = reviews.get(&s.id) {
                if let Some(changes) = preview.get("changes").and_then(Json::as_array) {
                    let lines: Vec<String> = changes
                        .iter()
                        .filter_map(|ch| {
                            Some(format!(
                                "{} : {} → {}",
                                ch.get("key")?.as_str()?,
                                sv::json_text(ch.get("from").unwrap_or(&Json::Null)),
                                sv::json_text(ch.get("to").unwrap_or(&Json::Null)),
                            ))
                        })
                        .collect();
                    if !lines.is_empty() {
                        c.append(&copy_block(self, &lines.join("\n"), "preview changes"));
                    }
                }
            }
            if let Some(reason) = &s.unavailable_reason {
                if !s.applicable {
                    c.append(&dim(reason));
                }
            }

            let row = hbox(8);
            if s.id == "binary.legacy-1x-artifacts" {
                let mut seen_pkgs = std::collections::BTreeSet::new();
                for item in &legacy_artifacts {
                    if let Some(pkg) = item.get("owned_by_package").and_then(Json::as_str) {
                        if seen_pkgs.insert(pkg.to_string()) {
                            let pkg_note = text(&format!(
                                "Some 1.x files are owned by installed package {pkg} — upgrade to voxtype 2.0 or remove that package via your package manager."
                            ));
                            pkg_note.add_css_class("settings-notice");
                            c.append(&pkg_note);
                            if let Some(cmd) =
                                item.get("remediation_command").and_then(Json::as_str)
                            {
                                c.append(&copy_block(self, cmd, "package remediation"));
                            }
                        }
                    }
                }
                let has_cleanable = legacy_artifacts.is_empty()
                    || legacy_artifacts.iter().any(|item| {
                        item.get("safe_auto_fix").and_then(Json::as_bool) == Some(true)
                            && item
                                .get("owned_by_package")
                                .and_then(Json::as_str)
                                .is_none()
                    });
                if has_cleanable {
                    let clean_btn = gtk4::Button::with_label("Clean up 1.x artifacts");
                    clean_btn.set_widget_name("healthCleanupBinaries");
                    clean_btn.add_css_class("suggested-action");
                    clean_btn.set_sensitive(!busy);
                    let app = self.clone();
                    clean_btn.connect_clicked(move |_| {
                        app.run_health_cli(
                            "cleanup-binaries".into(),
                            sv::HealthView::cleanup_binaries_args(),
                            true,
                        );
                    });
                    row.append(&clean_btn);
                }
            }
            if s.applicable {
                let review_btn = gtk4::Button::with_label("Preview");
                review_btn.set_widget_name(&format!("healthReview:{}", s.id));
                review_btn.set_sensitive(!busy);
                {
                    let (app, id) = (self.clone(), s.id.clone());
                    review_btn.connect_clicked(move |_| {
                        app.run_health_cli(
                            format!("review:{id}"),
                            sv::HealthView::review_args(&id),
                            false,
                        );
                    });
                }
                let apply_btn = gtk4::Button::with_label("Apply");
                apply_btn.set_widget_name(&format!("healthApply:{}", s.id));
                apply_btn.add_css_class("suggested-action");
                apply_btn.set_sensitive(!busy);
                {
                    let (app, id) = (self.clone(), s.id.clone());
                    apply_btn.connect_clicked(move |_| {
                        app.run_health_cli(
                            format!("apply:{id}"),
                            sv::HealthView::apply_args(&id),
                            true,
                        );
                    });
                }
                row.append(&review_btn);
                row.append(&apply_btn);
            }
            let dismiss_btn = gtk4::Button::with_label("Dismiss");
            dismiss_btn.set_widget_name(&format!("healthDismiss:{}", s.id));
            dismiss_btn.set_sensitive(!busy);
            {
                let (app, id) = (self.clone(), s.id.clone());
                dismiss_btn.connect_clicked(move |_| {
                    app.run_health_cli(
                        format!("dismiss:{id}"),
                        sv::HealthView::dismiss_args(&id, None),
                        false,
                    );
                });
            }
            let snooze_btn = gtk4::Button::with_label("Snooze 7d");
            snooze_btn.set_widget_name(&format!("healthSnooze:{}", s.id));
            snooze_btn.set_sensitive(!busy);
            {
                let (app, id) = (self.clone(), s.id.clone());
                snooze_btn.connect_clicked(move |_| {
                    app.run_health_cli(
                        format!("dismiss:{id}"),
                        sv::HealthView::dismiss_args(&id, Some(7)),
                        false,
                    );
                });
            }
            row.append(&dismiss_btn);
            row.append(&snooze_btn);
            c.append(&row);
            page.append(&c);
        }
    }

    // -------------------------------------------------------- first run

    fn select_first_run_language(self: &Rc<Self>, lang: String) {
        {
            let mut d = self.data.borrow_mut();
            if d.first_run_language == lang {
                return;
            }
            d.first_run_language = lang.clone();
            d.first_run_loading = true;
        }
        self.render();
        let app = self.clone();
        glib::spawn_future_local(async move {
            let fr = if lang.is_empty() {
                app.cli.json(&["setup", "first-run", "--json"]).await
            } else {
                app.cli
                    .json(&["setup", "first-run", "--language", &lang, "--json"])
                    .await
            }
            .as_ref()
            .and_then(FirstRun::parse);
            let rec = if lang.is_empty() {
                app.cli.json(&["info", "recommend", "--json"]).await
            } else {
                app.cli
                    .json(&["info", "recommend", "--language", &lang, "--json"])
                    .await
            }
            .as_ref()
            .and_then(sv::RecommendInfo::parse);
            {
                let mut d = app.data.borrow_mut();
                if let Some(fr) = fr {
                    d.first_run = Some(fr);
                }
                if let Some(rec) = rec {
                    d.recommend = Some(rec);
                }
                d.first_run_loading = false;
            }
            app.render();
        });
    }

    fn render_first_run(self: &Rc<Self>) {
        clear(&self.first_run_box);
        let (fr, rec_info, selected_lang, lang_loading) = {
            let d = self.data.borrow();
            (
                d.first_run.clone().unwrap_or_default(),
                d.recommend.clone(),
                d.first_run_language.clone(),
                d.first_run_loading,
            )
        };
        let page = vbox(16);
        page.set_widget_name("firstRunPage");
        page.add_css_class("settings-page");
        page.set_halign(gtk4::Align::Center);
        page.set_size_request(520, -1);
        let title = text("Set up dictation");
        title.add_css_class("settings-first-run-title");
        title.set_accessible_role(gtk4::AccessibleRole::Heading);
        page.append(&title);
        page.append(&dim(
            "Voxtype needs a speech model on this computer or a cloud provider before it can \
             dictate. You can set up the other one later, and switch between them at any time.",
        ));

        // Language-first recommendation selector
        if let Some(rec) = &rec_info {
            if !rec.languages.is_empty() {
                let lang_card = card();
                lang_card.set_widget_name("firstRunLanguageCard");
                lang_card.append(&heading("Dictation language"));
                let lrow = hbox(10);
                let ldesc = dim("Pick your primary language to tailor the model recommendation for your hardware.");
                ldesc.set_hexpand(true);
                let codes: Vec<String> = rec.languages.iter().map(|l| l.code.clone()).collect();
                let labels: Vec<String> = rec
                    .languages
                    .iter()
                    .map(sv::LanguageChoice::display_label)
                    .collect();
                let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
                let dd = gtk4::DropDown::from_strings(&refs);
                dd.set_widget_name("firstRunLanguage");
                dd.set_valign(gtk4::Align::Center);
                let active_code = if selected_lang.is_empty() {
                    rec.requested_language.as_str()
                } else {
                    selected_lang.as_str()
                };
                dd.set_selected(codes.iter().position(|c| c == active_code).unwrap_or(0) as u32);
                let app = self.clone();
                let active_str = active_code.to_string();
                dd.connect_selected_notify(move |dd| {
                    if let Some(code) = codes.get(dd.selected() as usize) {
                        if *code != active_str {
                            app.select_first_run_language(code.clone());
                        }
                    }
                });
                lrow.append(&ldesc);
                lrow.append(&dd);
                lang_card.append(&lrow);
                if !rec.primary_backend.is_empty() {
                    lang_card.append(&dim(&format!(
                        "Tier: {} · {} on {}{}",
                        rec.device_tier,
                        rec.primary_backend,
                        rec.primary_device,
                        if lang_loading { " (updating...)" } else { "" }
                    )));
                }
                page.append(&lang_card);
            }
        }

        let download = card();
        download.add_css_class("accent");
        download.append(&heading("Download a model"));
        let t = text(&fr.download_title());
        t.add_css_class("settings-label");
        download.append(&t);
        download.append(&dim(&fr.download_detail()));
        let busy = self.download.borrow().as_ref().map(|d| d.first_run);
        match busy {
            Some(true) => {
                let dl = self.download.borrow();
                let dl = dl.as_ref().unwrap();
                download.append(&progress_line(dl));
                let cancel = gtk4::Button::with_label("Cancel");
                cancel.set_halign(gtk4::Align::Start);
                let app = self.clone();
                cancel.connect_clicked(move |_| app.cancel_download());
                download.append(&cancel);
            }
            _ => {
                let actions = hbox(8);
                let b = gtk4::Button::with_label("Download");
                b.set_widget_name("firstRunDownload");
                b.add_css_class("suggested-action");
                b.set_sensitive(busy.is_none());
                b.set_tooltip_text(Some(&format!("Download {}", fr.download_title())));
                let (app, model, lang) = (self.clone(), fr.download_title(), selected_lang.clone());
                b.connect_clicked(move |_| {
                    let mut args = vec![
                        "setup".to_string(),
                        "first-run".to_string(),
                        "--download".to_string(),
                        "--progress-format".to_string(),
                        "json".to_string(),
                    ];
                    if !lang.is_empty() {
                        args.push("--language".into());
                        args.push(lang.clone());
                    }
                    app.start_download(model.clone(), args, true)
                });
                let cal = gtk4::Button::with_label("Calibrate voice");
                cal.set_widget_name("firstRunCalibrate");
                cal.set_tooltip_text(Some(
                    "Compare local models using short phrases read into your microphone",
                ));
                cal.set_sensitive(busy.is_none());
                {
                    let app = self.clone();
                    cal.connect_clicked(move |_| app.launch_calibrate());
                }
                actions.append(&b);
                actions.append(&cal);
                download.append(&actions);
            }
        }
        if let Some(e) = self.errors.borrow().get("first-run") {
            let l = text(e);
            l.add_css_class("settings-error");
            l.set_accessible_role(gtk4::AccessibleRole::Alert);
            download.append(&l);
        }
        page.append(&download);

        if self.cli_has("cloud-trial") {
            let hosted = card();
            hosted.add_css_class("accent");
            hosted.append(&heading("HOSTED"));
            let t = text(sv::HOSTED_LABEL);
            t.add_css_class("settings-label");
            hosted.append(&t);
            hosted.append(&dim(sv::HOSTED_SUBTITLE));
            hosted.append(&dim(sv::HOSTED_PRIVACY));
            let hosted_busy = self.data.borrow().hosted_busy;
            let device_err = self
                .data
                .borrow()
                .hosted_status
                .as_ref()
                .and_then(|s| s.device_error.clone());
            let b = gtk4::Button::with_label(if hosted_busy {
                "Starting..."
            } else {
                "Start free tier"
            });
            b.set_widget_name("firstRunHosted");
            b.add_css_class("suggested-action");
            b.set_halign(gtk4::Align::Start);
            b.set_sensitive(busy != Some(true) && !hosted_busy && device_err.is_none());
            let app = self.clone();
            b.connect_clicked(move |_| app.open_hosted_consent(true));
            hosted.append(&b);
            if let Some(err) = device_err {
                let l = text(&err);
                l.add_css_class("settings-error");
                l.set_accessible_role(gtk4::AccessibleRole::Alert);
                hosted.append(&l);
            }
            let err_msg = self.data.borrow().hosted_error.clone();
            if !err_msg.is_empty() {
                let l = text(&err_msg);
                l.add_css_class("settings-error");
                l.set_accessible_role(gtk4::AccessibleRole::Alert);
                hosted.append(&l);
            }
            page.append(&hosted);
        }

        let cloud = card();
        cloud.add_css_class("accent");
        cloud.append(&heading("Use the cloud"));
        let t = text("A cloud speech provider");
        t.add_css_class("settings-label");
        cloud.append(&t);
        cloud.append(&dim(
            "Nothing to download. Your audio is sent to the provider you pick, using your own \
             API key.",
        ));
        let b = gtk4::Button::with_label("Use the cloud");
        b.set_widget_name("firstRunCloud");
        b.set_halign(gtk4::Align::Start);
        b.set_sensitive(busy != Some(true));
        let app = self.clone();
        b.connect_clicked(move |_| app.choose_cloud_first());
        cloud.append(&b);
        page.append(&cloud);

        let later = gtk4::Button::with_label("Choose later");
        later.set_widget_name("firstRunLater");
        later.set_halign(gtk4::Align::Start);
        later.set_tooltip_text(Some(
            "Show all settings. This page comes back until dictation is set up.",
        ));
        later.set_sensitive(busy != Some(true));
        let app = self.clone();
        later.connect_clicked(move |_| {
            app.data.borrow_mut().first_run_dismissed = true;
            app.render();
        });
        page.append(&later);
        self.first_run_box.append(&page);
    }

    fn choose_cloud_first(self: &Rc<Self>) {
        self.data.borrow_mut().first_run_dismissed = true;
        let cloud_empty = self
            .schema()
            .map(|s| Dictation::from_schema(&s).cloud_engine.is_empty())
            .unwrap_or(true);
        {
            let mut v = self.view.borrow_mut();
            v.query.clear();
            v.section = sv::CLOUD_SECTION.into();
            v.setup = SetupView::Cloud;
            v.pending_cloud_flip = cloud_empty;
        }
        self.search.set_text("");
        self.render();
    }

    // -------------------------------------------------------- downloads

    fn start_download(self: &Rc<Self>, model: String, args: Vec<String>, first_run: bool) {
        if self.download.borrow().is_some() {
            return;
        }
        self.errors.borrow_mut().remove("first-run");
        let mut command = self.cli.command(&args);
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = match command.spawn() {
            Ok(c) => c,
            Err(e) => {
                self.errors.borrow_mut().insert(
                    "first-run".into(),
                    format!("Could not start the download: {e}"),
                );
                self.render();
                return;
            }
        };
        let (tx, rx) = mpsc::channel::<Progress>();
        if let Some(out) = child.stdout.take() {
            std::thread::spawn(move || {
                for line in BufReader::new(out).lines().map_while(Result::ok) {
                    if let Some(p) = sv::parse_progress(&line) {
                        if tx.send(p).is_err() {
                            break;
                        }
                    }
                }
            });
        }
        *self.download.borrow_mut() = Some(Download {
            child,
            pct: None,
            file: String::new(),
            first_run,
            model,
            error: None,
        });
        self.render();
        let app = self.clone();
        glib::timeout_add_local(Duration::from_millis(150), move || {
            let mut changed = false;
            while let Ok(p) = rx.try_recv() {
                changed = true;
                if let Some(dl) = app.download.borrow_mut().as_mut() {
                    match p {
                        Progress::Bytes { file, pct } => {
                            dl.file = file;
                            dl.pct = pct;
                        }
                        Progress::Error(e) => dl.error = Some(e),
                        Progress::Done => {}
                    }
                }
            }
            let finished = app
                .download
                .borrow_mut()
                .as_mut()
                .and_then(|dl| dl.child.try_wait().ok().flatten());
            if let Some(status) = finished {
                let dl = app.download.borrow_mut().take();
                if let Some(mut dl) = dl {
                    if !status.success() {
                        let mut stderr = String::new();
                        if let Some(mut e) = dl.child.stderr.take() {
                            let _ = std::io::Read::read_to_string(&mut e, &mut stderr);
                        }
                        let why = dl.error.take().unwrap_or_else(|| {
                            Output {
                                ok: false,
                                stdout: String::new(),
                                stderr,
                            }
                            .error_line()
                        });
                        let tag = if dl.first_run {
                            "first-run"
                        } else {
                            "download"
                        };
                        app.errors
                            .borrow_mut()
                            .insert(tag.into(), format!("{} not downloaded: {why}", dl.model));
                        app.status.set_text("Download failed.");
                    } else {
                        app.status.set_text(&format!("Downloaded {}.", dl.model));
                    }
                }
                let app = app.clone();
                glib::spawn_future_local(async move { app.reload(true).await });
                return glib::ControlFlow::Break;
            }
            if changed {
                app.render();
            }
            glib::ControlFlow::Continue
        });
    }

    fn cancel_download(self: &Rc<Self>) {
        if let Some(dl) = self.download.borrow_mut().as_mut() {
            let _ = dl.child.kill();
            dl.error = Some("cancelled".into());
        }
    }

    // -------------------------------------------------------- restart

    fn restart(self: &Rc<Self>) {
        if self.restarting.get() || self.writing.get() {
            return;
        }
        self.restarting.set(true);
        self.restart_message.borrow_mut().clear();
        self.render_banner();
        let app = self.clone();
        glib::spawn_future_local(async move {
            let check = app
                .cli
                .run(
                    strings(&["config", "validate-selection", "--require-idle"]),
                    None,
                )
                .await;
            let message = if !check.ok {
                let why = check.error_line();
                if why.contains("busy") {
                    "Not restarting during a dictation or a meeting. Restart when it ends."
                        .to_string()
                } else {
                    format!("Not restarted: {why}")
                }
            } else {
                let out = gio::spawn_blocking(|| {
                    Command::new("systemctl")
                        .args(["--user", "restart", "voxtype"])
                        .stdin(Stdio::null())
                        .output()
                })
                .await;
                match out {
                    Ok(Ok(o)) if o.status.success() => {
                        let mut d = app.data.borrow_mut();
                        d.baseline = d.schema.as_ref().map(sv::restart_baseline);
                        String::new()
                    }
                    Ok(Ok(o)) => {
                        let err = String::from_utf8_lossy(&o.stderr);
                        let detail = err.lines().next().unwrap_or("no error output").to_string();
                        if detail.contains("not found") || detail.contains("not loaded") {
                            "voxtype isn't a systemd service here: quit and start it again the \
                             way you started it."
                                .to_string()
                        } else {
                            format!(
                                "voxtype didn't restart ({detail}). Run: systemctl --user restart voxtype"
                            )
                        }
                    }
                    _ => "systemctl isn't available. Restart voxtype the way you started it."
                        .to_string(),
                }
            };
            app.restarting.set(false);
            let ok = message.is_empty();
            *app.restart_message.borrow_mut() = message;
            app.status.set_text(if ok {
                "voxtype restarted with your changes."
            } else {
                ""
            });
            app.reload(false).await;
        });
    }
}

fn progress_line(dl: &Download) -> gtk4::Widget {
    let b = vbox(4);
    let bar = gtk4::ProgressBar::new();
    match dl.pct {
        Some(p) => bar.set_fraction((p / 100.0).clamp(0.0, 1.0)),
        None => bar.pulse(),
    }
    bar.set_show_text(true);
    bar.set_text(Some(&match dl.pct {
        Some(p) => format!("{p:.0}%"),
        None => "Starting...".into(),
    }));
    bar.update_property(&[Property::Label(&format!("Downloading {}", dl.model))]);
    b.append(&bar);
    if !dl.file.is_empty() {
        b.append(&dim(&dl.file));
    }
    b.upcast()
}

/// A `warning: ...` line a command printed on stderr, without the prefix.
fn stderr_warning(stderr: &str) -> Option<String> {
    stderr
        .lines()
        .find_map(|l| l.trim().strip_prefix("warning:"))
        .map(|w| w.trim().to_string())
        .filter(|w| !w.is_empty())
}

/// The `warning` in a `config set|unset --json` outcome, if there is one.
fn write_warning(stdout: &str) -> Option<String> {
    let v: Json = serde_json::from_str(stdout.trim()).ok()?;
    v.get("warning")?
        .as_str()
        .filter(|w| !w.trim().is_empty())
        .map(str::to_string)
}

/// Launch a CLI command in an available terminal emulator so interactive
/// flows (such as `voxtype setup calibrate`) have a real TTY.
fn launch_in_terminal(cli: &Cli, subargs: &[String]) -> bool {
    let mut cmd_parts = Vec::with_capacity(subargs.len() + 3);
    cmd_parts.push(shell_quote(&cli.exe.to_string_lossy()));
    if let Some(cfg) = &cli.config {
        cmd_parts.push("--config".into());
        cmd_parts.push(shell_quote(&cfg.to_string_lossy()));
    }
    for a in subargs {
        cmd_parts.push(shell_quote(a));
    }
    let line = cmd_parts.join(" ");

    let mut argv = vec![cli.exe.to_string_lossy().into_owned()];
    if let Some(cfg) = &cli.config {
        argv.push("--config".into());
        argv.push(cfg.to_string_lossy().into_owned());
    }
    argv.extend(subargs.iter().cloned());

    if Command::new("omarchy-launch-floating-terminal-with-presentation")
        .arg(&line)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .is_ok()
    {
        return true;
    }
    for (term, flag) in [
        ("xdg-terminal-exec", ""),
        ("kitty", "--"),
        ("alacritty", "-e"),
        ("foot", "--"),
        ("ghostty", "-e"),
        ("wezterm", "start --"),
        ("gnome-terminal", "--"),
        ("konsole", "-e"),
        ("xterm", "-e"),
    ] {
        let mut c = Command::new(term);
        if !flag.is_empty() {
            for part in flag.split_whitespace() {
                c.arg(part);
            }
        }
        c.args(&argv)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if c.spawn().is_ok() {
            return true;
        }
    }
    false
}

fn shell_quote(s: &str) -> String {
    if !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./:@%+=,".contains(c))
    {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// A closed choice as people read it.
fn choice_label(key: &str, value: &str) -> String {
    if value.is_empty() {
        return "Default".into();
    }
    if key == "cohere.transcript_mode" {
        return match value {
            "verbatim" => "Verbatim (keep fillers & exact words)".into(),
            "clean" => "Clean (remove fillers & repetitions)".into(),
            other => other.to_string(),
        };
    }
    if key == "engine" || key.ends_with("_engine") {
        return sv::engine_label(value);
    }
    value.to_string()
}

fn hypr_dir() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_default()
        .join("hypr")
}

fn clear(b: &gtk4::Box) {
    while let Some(c) = b.first_child() {
        b.remove(&c);
    }
}

fn clear_list(l: &gtk4::ListBox) {
    while let Some(c) = l.first_child() {
        l.remove(&c);
    }
}

fn find_named(root: &gtk4::Widget, name: &str) -> Option<gtk4::Widget> {
    if root.widget_name() == name {
        return Some(root.clone());
    }
    let mut c = root.first_child();
    while let Some(w) = c {
        if let Some(found) = find_named(&w, name) {
            return Some(found);
        }
        c = w.next_sibling();
    }
    None
}

fn install_css() {
    let Some(display) = gdk::Display::default() else {
        return;
    };
    let provider = gtk4::CssProvider::new();
    provider.load_from_data(CSS);
    gtk4::style_context_add_provider_for_display(
        &display,
        &provider,
        gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
}

fn build(app: &gtk4::Application, launch: &Launch) -> Shared {
    let window = gtk4::ApplicationWindow::builder()
        .application(app)
        .title("Voxtype Settings")
        .default_width(940)
        .default_height(700)
        .build();
    window.set_widget_name("settings");

    let header = gtk4::HeaderBar::new();
    let search = gtk4::SearchEntry::new();
    search.set_placeholder_text(Some("Search settings"));
    search.set_width_chars(26);
    search.update_property(&[Property::Label("Search settings")]);
    header.pack_end(&search);
    let title_box = vbox(0);
    title_box.set_valign(gtk4::Align::Center);
    let title = gtk4::Label::new(Some("Voxtype Settings"));
    title.add_css_class("title");
    let header_in_use = gtk4::Label::new(None);
    header_in_use.add_css_class("subtitle");
    header_in_use.set_widget_name("headerInUse");
    header_in_use.set_accessible_role(gtk4::AccessibleRole::Status);
    header_in_use.set_visible(false);
    title_box.append(&title);
    title_box.append(&header_in_use);
    header.set_title_widget(Some(&title_box));
    window.set_titlebar(Some(&header));

    let outer = vbox(0);
    let banner = hbox(12);
    banner.add_css_class("settings-banner");
    banner.set_accessible_role(gtk4::AccessibleRole::Status);
    let banner_label = text("");
    banner_label.set_hexpand(true);
    let banner_restart = gtk4::Button::with_label("Restart to apply");
    banner_restart.add_css_class("suggested-action");
    banner_restart.set_valign(gtk4::Align::Center);
    banner_restart.set_widget_name("restart");
    banner.append(&banner_label);
    banner.append(&banner_restart);
    banner.set_visible(false);
    outer.append(&banner);

    let stack = gtk4::Stack::new();
    stack.set_vexpand(true);

    let body = hbox(0);
    let sidebar = gtk4::ListBox::new();
    sidebar.add_css_class("settings-sidebar");
    sidebar.add_css_class("navigation-sidebar");
    sidebar.set_selection_mode(gtk4::SelectionMode::Single);
    sidebar.update_property(&[Property::Label("Settings sections")]);
    let side_scroll = gtk4::ScrolledWindow::new();
    side_scroll.set_child(Some(&sidebar));
    side_scroll.set_hscrollbar_policy(gtk4::PolicyType::Never);
    side_scroll.set_size_request(190, -1);
    body.append(&side_scroll);
    body.append(&gtk4::Separator::new(gtk4::Orientation::Vertical));
    let content = vbox(0);
    let scroller = gtk4::ScrolledWindow::new();
    scroller.set_child(Some(&content));
    scroller.set_hexpand(true);
    scroller.set_hscrollbar_policy(gtk4::PolicyType::Never);
    body.append(&scroller);
    stack.add_named(&body, Some("settings"));

    let first_run_box = vbox(0);
    let fr_scroll = gtk4::ScrolledWindow::new();
    fr_scroll.set_child(Some(&first_run_box));
    fr_scroll.set_hscrollbar_policy(gtk4::PolicyType::Never);
    stack.add_named(&fr_scroll, Some("first-run"));
    outer.append(&stack);

    let status = gtk4::Label::new(None);
    status.set_xalign(0.0);
    status.add_css_class("settings-dim");
    status.set_margin_start(12);
    status.set_margin_end(12);
    status.set_margin_top(4);
    status.set_margin_bottom(4);
    status.set_accessible_role(gtk4::AccessibleRole::Status);
    outer.append(&status);
    window.set_child(Some(&outer));

    let desktop = sv::desktop_from(
        &std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default(),
        std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some(),
    );
    let app = Rc::new(App {
        window,
        cli: Cli::find(launch.config.clone()),
        desktop,
        stack,
        sidebar,
        content,
        scroller,
        first_run_box,
        search,
        banner,
        banner_label,
        banner_restart,
        status,
        header_in_use,
        data: RefCell::new(Data::default()),
        view: RefCell::new(View {
            section: launch
                .section
                .as_deref()
                .map(sv::canonical_section)
                .unwrap_or(sv::BASICS_SECTION)
                .to_string(),
            setup: launch.setup.unwrap_or(SetupView::Local),
            query: String::new(),
            selected_family: None,
            pending_cloud_flip: false,
            source_notice: String::new(),
            copy_notice: String::new(),
            setup_from_source: launch.setup.is_none(),
            open_keys: Default::default(),
            open_settings: Default::default(),
            closed_keys: Default::default(),
        }),
        errors: RefCell::new(HashMap::new()),
        notices: RefCell::new(HashMap::new()),
        queue: RefCell::new(VecDeque::new()),
        writing: Cell::new(false),
        restarting: Cell::new(false),
        restart_message: RefCell::new(String::new()),
        download: RefCell::new(None),
        edit_serial: Cell::new(0),
        loaded: Cell::new(false),
        saving_key: RefCell::new(None),
        sections_shown: RefCell::new(Vec::new()),
    });
    if let Some(setup) = launch.setup {
        app.data.borrow_mut().first_run_dismissed = true;
        app.view.borrow_mut().section = match setup {
            SetupView::Local => sv::LOCAL_SECTION.into(),
            SetupView::Cloud => sv::CLOUD_SECTION.into(),
        };
    }
    {
        let a = app.clone();
        app.sidebar.connect_row_selected(move |_, row| {
            let Some(row) = row else { return };
            let name = row.widget_name().to_string();
            if a.view.borrow().section == name && a.view.borrow().query.is_empty() {
                return;
            }
            {
                let mut v = a.view.borrow_mut();
                v.section = name;
                v.query.clear();
            }
            if !a.search.text().is_empty() {
                a.search.set_text("");
            }
            let a = a.clone();
            glib::idle_add_local_once(move || {
                a.scroller.vadjustment().set_value(0.0);
                a.render()
            });
        });
    }
    {
        let a = app.clone();
        app.search.connect_search_changed(move |s| {
            let q = s.text().to_string();
            if a.view.borrow().query == q {
                return;
            }
            a.view.borrow_mut().query = q;
            a.render();
        });
    }
    {
        let a = app.clone();
        app.banner_restart.connect_clicked(move |_| a.restart());
    }
    {
        let a = app.clone();
        app.window.connect_close_request(move |_| {
            a.cancel_download();
            glib::Propagation::Proceed
        });
    }
    app
}

/// What the smoke test reads back.
fn smoke_report(app: &App) -> Json {
    fn walk(w: &gtk4::Widget, out: &mut Vec<String>) {
        let n = w.widget_name();
        if !n.is_empty() && !n.starts_with("Gtk") && w.is_visible() {
            out.push(n.to_string());
        }
        let mut c = w.first_child();
        while let Some(x) = c {
            walk(&x, out);
            c = x.next_sibling();
        }
    }
    let mut names = Vec::new();
    walk(app.window.upcast_ref(), &mut names);
    let d = app.data.borrow();
    let v = app.view.borrow();
    serde_json::json!({
        "screen": app.stack.visible_child_name().map(|s| s.to_string()),
        "section": v.section,
        "setup": v.setup.name(),
        "sections": d.schema.as_ref().map(|s| s.sections()).unwrap_or_default(),
        "widgets": names,
        "banner": app.banner.is_visible().then(|| app.banner_label.text().to_string()),
        "restart_button": app.banner_restart.is_visible(),
        "errors": app.errors.borrow().clone(),
        "notices": app.notices.borrow().clone(),
        "header_in_use": app.header_in_use.is_visible().then(|| app.header_in_use.text().to_string()),
        "schema_error": d.schema_error,
        "status": app.status.text().to_string(),
    })
}

/// Actions a smoke test can take before it reports, separated by `;`:
/// `click:<widget name>`, `type:<entry name>=<text>` (then Enter),
/// `select:<drop-down name>=<index>` and `search:<text>`.
fn smoke_act(app: &Shared, step: &str) {
    let root: gtk4::Widget = app.window.clone().upcast();
    if let Some(name) = step.strip_prefix("click:") {
        match find_named(&root, name) {
            Some(w) => {
                if let Some(b) = w.downcast_ref::<gtk4::Button>() {
                    b.emit_clicked();
                } else if let Some(t) = w.downcast_ref::<gtk4::ToggleButton>() {
                    t.set_active(true);
                } else if let Some(s) = w.downcast_ref::<gtk4::Switch>() {
                    s.set_active(!s.is_active());
                } else if let Some(r) = w.downcast_ref::<gtk4::ListBoxRow>() {
                    if r.parent().as_ref() == Some(app.sidebar.upcast_ref()) {
                        app.sidebar.select_row(Some(r));
                    } else {
                        r.emit_activate();
                    }
                }
            }
            None => eprintln!("smoke: no widget named {name}"),
        }
    } else if let Some(rest) = step.strip_prefix("type:") {
        let Some((name, value)) = rest.split_once('=') else {
            return;
        };
        match find_named(&root, name) {
            Some(w) => {
                if let Some(e) = w.downcast_ref::<gtk4::Entry>() {
                    e.set_text(value);
                    e.emit_activate();
                } else if let Some(e) = w.downcast_ref::<gtk4::PasswordEntry>() {
                    e.set_text(value);
                    e.emit_by_name::<()>("activate", &[]);
                } else {
                    eprintln!("smoke: {name} is not an entry");
                }
            }
            None => eprintln!("smoke: no entry named {name}"),
        }
    } else if let Some(q) = step.strip_prefix("search:") {
        app.search.set_text(q);
    } else if let Some(i) = step.strip_prefix("select:") {
        let Some((name, index)) = i.split_once('=') else {
            return;
        };
        if let Some(dd) = find_named(&root, name).and_then(|w| w.downcast::<gtk4::DropDown>().ok())
        {
            dd.set_selected(index.parse().unwrap_or(0));
        }
    }
}

pub(super) fn run() -> glib::ExitCode {
    let smoke = std::env::var(super::SMOKE_ENV)
        .ok()
        .and_then(|v| v.parse::<u64>().ok());
    let mut flags = gio::ApplicationFlags::HANDLES_COMMAND_LINE;
    if smoke.is_some() {
        flags |= gio::ApplicationFlags::NON_UNIQUE;
    }
    let application = gtk4::Application::builder()
        .application_id(APP_ID)
        .flags(flags)
        .build();
    application.connect_startup(|_| install_css());
    let existing: Rc<RefCell<HashMap<Option<PathBuf>, Shared>>> = Rc::default();
    application.connect_command_line(move |application, cmdline| {
        let args: Vec<String> = cmdline
            .arguments()
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let launch = match parse_launch(&args, cmdline.cwd()) {
            Ok(l) => l,
            Err(e) => {
                eprintln!("{e}");
                return glib::ExitCode::FAILURE;
            }
        };
        if let Some(app) = existing.borrow().get(&launch.config).cloned() {
            {
                let mut v = app.view.borrow_mut();
                if let Some(s) = &launch.section {
                    v.section = sv::canonical_section(s).to_string();
                }
                if let Some(s) = launch.setup {
                    v.setup = s;
                    v.section = match s {
                        SetupView::Cloud => sv::CLOUD_SECTION.into(),
                        SetupView::Local => sv::LOCAL_SECTION.into(),
                    };
                }
            }
            if launch.setup.is_some() {
                app.data.borrow_mut().first_run_dismissed = true;
            }
            app.window.present();
            let a = app.clone();
            glib::spawn_future_local(async move { a.reload(false).await });
            return glib::ExitCode::SUCCESS;
        }
        let app = build(application, &launch);
        // Taller captures for the smoke test's screenshots.
        if let Some(h) = smoke
            .and(std::env::var("VOXTYPE_SETTINGS_SHOT_HEIGHT").ok())
            .and_then(|h| h.parse::<i32>().ok())
        {
            app.window.set_default_size(940, h);
        }
        {
            let (map, key) = (existing.clone(), launch.config.clone());
            app.window.connect_close_request(move |_| {
                map.borrow_mut().remove(&key);
                glib::Propagation::Proceed
            });
        }
        existing
            .borrow_mut()
            .insert(launch.config.clone(), app.clone());
        app.render();
        app.window.present();
        {
            let a = app.clone();
            glib::spawn_future_local(async move { a.reload(true).await });
        }
        {
            // Follow the daemon starting, stopping or switching setups.
            let a = Rc::downgrade(&app);
            glib::timeout_add_local(IN_USE_POLL, move || {
                let Some(a) = a.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                if a.window.is_visible() {
                    glib::spawn_future_local(async move {
                        let before = a.data.borrow().active.clone();
                        a.read_active().await;
                        if a.data.borrow().active != before && !a.writing.get() {
                            a.render();
                        }
                    });
                }
                glib::ControlFlow::Continue
            });
        }
        if let Some(secs) = smoke {
            let (a, application) = (app.clone(), application.clone());
            let steps = std::env::var("VOXTYPE_SETTINGS_SMOKE_STEPS").unwrap_or_default();
            glib::timeout_add_local_once(Duration::from_secs(secs), move || {
                let a2 = a.clone();
                let steps: Vec<String> = steps
                    .split(';')
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect();
                glib::spawn_future_local(async move {
                    // A loaded machine can take longer than the delay to read
                    // everything: act only on the window as first drawn.
                    for _ in 0..600 {
                        if a2.loaded.get() {
                            break;
                        }
                        glib::timeout_future(Duration::from_millis(50)).await;
                    }
                    for step in steps {
                        smoke_act(&a2, &step);
                        // Let writes and reloads finish.
                        for _ in 0..100 {
                            glib::timeout_future(Duration::from_millis(50)).await;
                            if !a2.writing.get() && a2.queue.borrow().is_empty() {
                                break;
                            }
                        }
                        glib::timeout_future(Duration::from_millis(400)).await;
                    }
                    println!("{}", smoke_report(&a2));
                    let Some(path) = std::env::var_os(super::SHOT_ENV) else {
                        application.quit();
                        return;
                    };
                    let Some(clock) = a2.window.frame_clock() else {
                        application.quit();
                        return;
                    };
                    let (w, application) = (a2.window.clone(), application.clone());
                    let done = Cell::new(false);
                    clock.connect_after_paint(move |_| {
                        if !done.replace(true) {
                            super::save_png(&w, std::path::Path::new(&path));
                            application.quit();
                        }
                    });
                    a2.window.queue_draw();
                });
            });
        }
        glib::ExitCode::SUCCESS
    });
    application.run()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_reads_config_section_and_setup() {
        let args: Vec<String> = [
            "gtk",
            "--settings",
            "--config",
            "c.toml",
            "--setup",
            "cloud",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let l = parse_launch(&args, Some(PathBuf::from("/home/u"))).unwrap();
        assert_eq!(l.config, Some(PathBuf::from("/home/u/c.toml")));
        assert_eq!(l.setup, Some(SetupView::Cloud));
        assert!(parse_launch(&args, None).is_err());
        let bad: Vec<String> = ["gtk", "--setup", "both"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert!(parse_launch(&bad, None).is_err());
    }

    #[test]
    fn errors_show_the_first_useful_line() {
        let o = Output {
            ok: false,
            stdout: String::new(),
            stderr: "\nerror: unknown engine 'x'\nmore".into(),
        };
        assert_eq!(o.error_line(), "unknown engine 'x'");
        assert_eq!(Output::default().error_line(), "voxtype reported an error.");
    }

    #[test]
    fn write_warnings_come_from_the_json_outcome() {
        let out = r#"{"key":"profiles.x.engine","value":"cloud","path":"/c","restart_required":false,"warning":"No cloud engine is set up.","changed":true}"#;
        assert_eq!(
            write_warning(out).as_deref(),
            Some("No cloud engine is set up.")
        );
        assert_eq!(write_warning(r#"{"warning":null}"#), None);
        assert_eq!(write_warning("Set x = y in /c"), None);
    }

    #[test]
    fn closed_choices_read_as_names() {
        assert_eq!(choice_label("engine", "parakeet"), "Parakeet");
        assert_eq!(
            choice_label("cohere.transcript_mode", "verbatim"),
            "Verbatim (keep fillers & exact words)"
        );
        assert_eq!(
            choice_label("cohere.transcript_mode", "clean"),
            "Clean (remove fillers & repetitions)"
        );
        assert_eq!(choice_label("audio.mode", ""), "Default");
        assert_eq!(choice_label("output.mode", "type"), "type");
    }
}
