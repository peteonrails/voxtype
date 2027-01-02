import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Quickshell
import Quickshell.Io
import Quickshell.Wayland
import qs.Commons
import qs.Commons as ShellTheme
import qs.Ui
import "components"

// Voxtype settings, as an Omarchy panel plugin.
//
//   omarchy-shell shell toggle io.voxtype.settings '{}'
//   omarchy-shell shell toggle io.voxtype.settings '{"section":"Hotkey"}'
//
// or through this plugin's own IPC target, which is what a keybind wants
// because it needs no JSON payload:
//
//   omarchy-shell io.voxtype.settings toggle
//   omarchy-shell io.voxtype.settings section Hotkey
//
// The live meeting view is the same plugin with {"view":"meetings"} (plus an
// optional "tab" and "meeting_id"), or the `meetings` verb; it also opens by
// itself when a meeting starts (components/OmarchyMeetingsHost.qml, around the
// view shared with the standalone shell in quickshell/voxtype-meetings).
//
// The panel owns no settings model of its own: `voxtype config schema --json`
// is the whole source of truth, re-read on every summon and after every write,
// and each control writes straight back through `voxtype config set`. That
// keeps the CLI, the TUI, and this panel from disagreeing about defaults.
//
// The shell injects `shell` and `manifest`, calls open(payloadJson) on summon
// and close() on hide, and expects dismissal to route back through
// shell.hide(id) so its open/closed bookkeeping stays right.
Item {
  id: root

  property var shell: null
  property var manifest: null
  property string omarchyPath: ""

  property bool opened: false
  // The selected application view; each history config keeps its own client.
  property string view: "settings"
  property var historyHosts: ({})
  property var activeHistoryHost: null

  // ---------------------------------------------------------------- state

  property var schema: null
  property var keys: []
  property var sections: []
  property string activeSection: ""
  property string searchText: ""
  property string engine: ""
  property var localBackend: ({ id: "voxasr", label: "VoxASR", description: "Native GGUF speech runtime" })
  property var modelFamilies: []
  // Selected model family filter on the Local page: "" follows the active
  // configured model's family, "all" shows all families, or a family id.
  property string selectedFamily: ""
  readonly property var curatedFamilies: [
    { id: "whisper", label: "Whisper" },
    { id: "parakeet", label: "Parakeet" },
    { id: "cohere", label: "Cohere" },
    { id: "nemotron", label: "Nemotron" },
    { id: "canary", label: "Canary" },
    { id: "moonshine", label: "Moonshine" },
    { id: "paraformer", label: "Paraformer" },
    { id: "sensevoice", label: "SenseVoice" },
    { id: "dolphin", label: "Dolphin" },
    { id: "omnilingual", label: "Omnilingual" },
    { id: "qwen3_asr", label: "Qwen3-ASR" },
    { id: "gigaam", label: "GigaAM" },
    { id: "kyutai", label: "Kyutai" },
    { id: "voxtral", label: "Voxtral" }
  ]

  function inferModelFamily(engine, modelName) {
    var lower = String(modelName || "").toLowerCase()
    var eng = String(engine || "").toLowerCase()
    function find(id) {
      for (var i = 0; i < root.curatedFamilies.length; i++)
        if (root.curatedFamilies[i].id === id) return root.curatedFamilies[i]
      return { id: id, label: id }
    }
    if (lower.indexOf("nemotron") !== -1) return find("nemotron")
    if (lower.indexOf("canary") !== -1) return find("canary")
    if (lower.indexOf("moonshine") !== -1) return find("moonshine")
    if (lower.indexOf("paraformer") !== -1) return find("paraformer")
    if (lower.indexOf("sensevoice") !== -1) return find("sensevoice")
    if (lower.indexOf("dolphin") !== -1) return find("dolphin")
    if (lower.indexOf("omnilingual") !== -1) return find("omnilingual")
    if (lower.indexOf("qwen3") !== -1) return find("qwen3_asr")
    if (lower.indexOf("gigaam") !== -1) return find("gigaam")
    if (lower.indexOf("kyutai") !== -1) return find("kyutai")
    if (lower.indexOf("voxtral") !== -1) return find("voxtral")
    if (lower.indexOf("parakeet") !== -1) return find("parakeet")
    if (lower.indexOf("cohere") !== -1) return find("cohere")
    if (eng === "whisper" || eng === "parakeet" || eng === "cohere" || eng === "moonshine"
        || eng === "paraformer" || eng === "sensevoice" || eng === "dolphin" || eng === "omnilingual")
      return find(eng)
    if (lower.indexOf("whisper") !== -1 || lower.indexOf("ggml-") === 0) return find("whisper")
    return { id: "gguf", label: "Other GGUF" }
  }

  readonly property bool localEngineRetired: {
    var eng = root.localSetupEngine
    if (eng === "") return false
    var info = root.engineInfo ? root.engineInfo[eng] : null
    if (info && info.retired_onnx === true) return true
    if (info && info.compiled === false
        && ["moonshine", "sensevoice", "paraformer", "dolphin", "omnilingual"].indexOf(eng) !== -1)
      return true
    return false
  }

  readonly property var languageByEngine: {
    var out = ({})
    for (var i = 0; i < root.keys.length; i++) {
      var spec = root.keys[i]
      if (!spec || !spec.key) continue
      var k = String(spec.key)
      if (k.indexOf(".language") === k.length - 9) {
        var eng = k.slice(0, k.length - 9)
        out[eng] = spec.file_value === undefined || spec.file_value === null ? "" : String(spec.file_value)
      }
    }
    return out
  }

  // Flattened local model catalog across whisper, parakeet, cohere, and gguf.
  readonly property var allLocalModels: {
    var out = []
    if (!root.engines || typeof root.engines !== "object") return out
    var order = ["whisper", "parakeet", "cohere", "gguf"]
    var keys = []
    for (var o = 0; o < order.length; o++)
      if (root.engines[order[o]] !== undefined) keys.push(order[o])
    for (var k in root.engines)
      if (keys.indexOf(k) === -1) keys.push(k)
    for (var ki = 0; ki < keys.length; ki++) {
      var engKey = keys[ki]
      var info = root.engines[engKey]
      var models = info ? info.models : null
      if (!models || models.length === undefined) continue
      var engMeta = root.engineInfo ? root.engineInfo[engKey] : null
      var engRetired = engMeta && engMeta.retired_onnx === true
      for (var i = 0; i < models.length; i++) {
        var entry = models[i]
        if (!entry || !entry.name) continue
        var name = String(entry.name)
        var eng = entry.engine ? String(entry.engine) : engKey
        var inferred = root.inferModelFamily(eng, name)
        var famId = entry.family ? String(entry.family) : inferred.id
        var famLabel = entry.family_label ? String(entry.family_label) : inferred.label
        var langs = []
        if (entry.languages && entry.languages.length !== undefined)
          for (var li = 0; li < entry.languages.length; li++) langs.push(String(entry.languages[li]))
        out.push({
          name: name,
          engine: eng,
          family: famId,
          familyLabel: famLabel,
          installed: entry.installed === true,
          legacy: entry.legacy === true || engRetired,
          downloadArg: entry.download_arg ? String(entry.download_arg) : name,
          languages: langs,
          license: entry.license ? String(entry.license) : "",
          licenseUrl: entry.license_url ? String(entry.license_url) : ""
        })
      }
    }
    return out
  }

  readonly property var availableFamilies: {
    if (root.modelFamilies && root.modelFamilies.length !== undefined && root.modelFamilies.length > 0)
      return root.modelFamilies
    var present = ({})
    var hasAny = false
    for (var i = 0; i < root.allLocalModels.length; i++) {
      var m = root.allLocalModels[i]
      if (!m || m.legacy) continue
      present[m.family] = m.familyLabel
      hasAny = true
    }
    if (!hasAny) {
      for (var j = 0; j < root.allLocalModels.length; j++) {
        var m2 = root.allLocalModels[j]
        if (!m2) continue
        present[m2.family] = m2.familyLabel
      }
    }
    var out = []
    for (var ci = 0; ci < root.curatedFamilies.length; ci++) {
      var cf = root.curatedFamilies[ci]
      if (present[cf.id] !== undefined) {
        out.push({ id: cf.id, label: present[cf.id] })
        delete present[cf.id]
      }
    }
    for (var extra in present) out.push({ id: extra, label: present[extra] })
    return out
  }

  function hasFamily(id) {
    if (!id || id === "all") return id === "all"
    for (var i = 0; i < root.availableFamilies.length; i++)
      if (String(root.availableFamilies[i].id) === id) return true
    return false
  }

  readonly property string activeModelFamily: {
    if (root.localEngineRetired) return "all"
    for (var i = 0; i < root.allLocalModels.length; i++) {
      var m = root.allLocalModels[i]
      if (m && m.engine === root.localSetupEngine && m.name === root.modelValue) {
        if (root.hasFamily(m.family)) return m.family
      }
    }
    if (root.modelValue !== "") {
      var inferred = root.inferModelFamily(root.localSetupEngine, root.modelValue)
      if (root.hasFamily(inferred.id)) return inferred.id
    }
    if (root.localSetupEngine !== "") {
      var engInferred = root.inferModelFamily(root.localSetupEngine, "")
      if (root.hasFamily(engInferred.id)) return engInferred.id
    }
    return "all"
  }

  readonly property string effectiveFamily: {
    if (root.selectedFamily === "all") return "all"
    if (root.selectedFamily !== "" && root.hasFamily(root.selectedFamily)) return root.selectedFamily
    return root.activeModelFamily
  }

  readonly property string effectiveFamilyLabel: {
    if (root.effectiveFamily === "all") return "All families"
    for (var i = 0; i < root.availableFamilies.length; i++)
      if (String(root.availableFamilies[i].id) === root.effectiveFamily)
        return String(root.availableFamilies[i].label)
    return root.effectiveFamily
  }
  property string voxtypeVersion: ""
  property string daemonVersionLabel: ""
  property bool daemonVersionDiffers: false
  property string configPath: ""
  property var replacements: ({})
  property var engineChoices: []
  property var engines: ({})
  property var engineAvailability: ({})
  property var devices: []
  property var styles: []

  property string schemaError: ""
  property var errors: ({})
  property string engineError: ""
  property string replacementsError: ""

  property string daemonState: ""
  property bool daemonRunning: false
  property bool statusKnown: false

  property string unitState: ""
  property string mainPid: ""
  property string vramLabel: ""
  property string vramText: ""

  property string accelState: ""
  property string accelBackend: ""
  property string accelEvidence: ""

  property bool restartNeeded: false
  property string restartFileState: ""
  // The legacy `engine` key is compared on its own: once [dictation] exists
  // (before or after the change) it only mirrors the live setups.
  property string restartEngineFile: ""
  property bool restartEngineLive: false
  property string restartError: ""
  // The daemon that was running when the banner went up, by main pid. It read
  // the config before the change, so a different pid means a restart happened
  // (systemctl, `voxtype setup model`, anything outside the panel) and the
  // banner's claim is no longer true. Pending until the first unit read after
  // the change, so a pid from before the change is never taken as the new one.
  property string restartBaselinePid: ""
  property bool restartBaselinePending: false
  // When the config file last changed on disk, for the file watcher's banner.
  property real configChangedAt: 0

  // model name → message from the download that failed on it.
  property var downloadErrors: ({})

  // The `setup migrate --json` object, or null. See UpgradeOfferBanner.
  property var upgradeStatus: null
  // offer id → message from the accept that failed on it.
  property var upgradeErrors: ({})
  property bool upgradeDeclinedHere: false
  property string upgradeActionError: ""
  property var binaryCleanupResult: null
  // When the last accept finished. An accept writes the config and restarts
  // the daemon itself, so the file watcher's "restart needed" for that write
  // would be a false claim.
  property real upgradeSettledAt: 0

  // Configuration Advisor (`voxtype advise --json`) and Language-first
  // Recommendations (`voxtype info recommend --json`).
  property var adviseReport: null
  property var advisePreviews: ({})
  property string adviseBusy: ""
  property string adviseNotice: ""
  property string adviseError: ""
  property var recommendInfo: null
  property string firstRunLanguage: ""
  property string pendingSection: ""
  readonly property string healthSectionName: "Health"

  // The voxtype binary that could not be started, and the dev.json that named
  // it if one did. Set by any call that fails to start; cleared by the next
  // schema read that gets an answer, which only a running binary can give.
  property string cliMissing: ""
  property string cliMissingSource: ""
  // subcommand ("engines", "devices", "styles") → message from its failed run.
  property var infoErrors: ({})

  // The `setup omarchy --status --json` object, or null.
  property var pluginLink: null
  // "Not now" whose recording failed: hidden anyway, for as long as the shell
  // keeps this panel loaded, rather than asking again on every summon.
  property bool copyDismissedHere: false
  // A CLI that predates `copy_dismissed` omits it, which reads as not dismissed.
  readonly property bool offerReplaceCopy: root.pluginLink !== null
    && String(root.pluginLink.state || "") === "copy"
    && String(root.pluginLink.packaged_dir || "") !== ""
    && root.pluginLink.copy_dismissed !== true
    && !root.copyDismissedHere

  // The `setup osd --status --json` object, or null (including a CLI that
  // predates --status, which means no offer).
  property var osdStatus: null
  // The schema's `secrets` (values kept outside config.toml, such as the
  // calendar's iCal link), and per secret key: its status_command answer, the
  // last Set/Clear failure, what the last one reported, and a count of saves
  // (each empties the row's field).
  property var secrets: []
  property var secretStatus: ({})
  property var secretErrors: ({})
  property var secretNotices: ({})
  property var secretSaves: ({})

  function withEntry(map, key, value) {
    var next = ({})
    for (var k in map) next[k] = map[k]
    next[key] = value
    return next
  }
  // "Not now" whose recording failed: hidden for as long as the shell keeps
  // this panel loaded, as for the plugin copy banner.
  property bool osdDismissedHere: false
  property string osdOfferError: ""
  // What the panel did (or refused to do) about the last style pick.
  property string osdStyleNotice: ""
  // A style pick asked for `osd.frontend = auto`; its write result says so.
  property bool osdFrontendSwitchPending: false

  // `osd preview --probe --json`, or null (not read yet, or a CLI without
  // `osd preview`, which means no live sample and nothing to explain).
  property var osdPreviewReport: null
  // Why the style just picked could not be shown as a sample.
  property string osdPreviewNotice: ""
  // Styles belong to the Quickshell OSD, so that is what a sample shows.
  readonly property var osdPreviewQuickshell: {
    var r = root.osdPreviewReport
    var list = r && r.frontends ? r.frontends : []
    for (var i = 0; i < list.length; i++)
      if (list[i] && String(list[i].name) === "quickshell") return list[i]
    return null
  }

  // Show the picked style on screen as a live sample. It writes nothing:
  // the pick itself is saved by setStyle as before.
  function previewStyle(value) {
    root.osdPreviewNotice = ""
    var qs = root.osdPreviewQuickshell
    if (qs === null) return
    if (qs.available !== true) {
      var reason = String(qs.reason || "The Quickshell OSD is not available.")
      var remedy = String(qs.remedy || "")
      root.osdPreviewNotice = "No live sample: " + reason + (remedy === "" ? "" : " " + remedy)
      return
    }
    cli.previewOsd(value)
  }

  // A sample lasts while the OSD section is in front of the user.
  onOpenedChanged: if (!root.opened) cli.stopOsdPreview()
  onActiveSectionChanged: if (root.activeSection !== form.osdSection) cli.stopOsdPreview()

  readonly property bool offerQuickshellOsd: root.osdStatus !== null
    && root.osdStatus.offer === true
    && !root.osdDismissedHere

  function osdFrontendLabel(name) {
    if (name === "quickshell") return "the Quickshell OSD"
    if (name === "gtk4") return "the GTK4 OSD"
    if (name === "native") return "the native OSD"
    return ""
  }

  // The Style row's help: which frontend its styles belong to, and what a pick
  // will do given the frontend in use.
  readonly property string osdStyleHelp: {
    var s = root.osdStatus
    if (!s) return "Styles belong to the Quickshell OSD."
    var active = String(s.active || "")
    if (active === "quickshell") return "Styles belong to the Quickshell OSD, which is the OSD in use."
    var inUse = root.osdFrontendLabel(active)
    var now = inUse !== "" ? " The OSD in use is " + inUse + "." : " No OSD is available to run."
    if (s.quickshell_available === true)
      return "Styles belong to the Quickshell OSD." + now
        + " Picking a style also sets the OSD frontend to auto, which picks Quickshell."
    return "Styles belong to the Quickshell OSD, which is not available on this system." + now
      + " Picking a style changes nothing."
  }

  readonly property string replacementsSectionName: "Replacements"
  readonly property bool degraded: schemaError !== "" || cliMissing !== ""

  readonly property var modelOptions: {
    var info = root.engines[root.localSetupEngine]
    // Length walk, not Array.isArray: markModelInstalled rebuilds this list, and
    // an array crossing a `var` boundary does not reliably answer that question.
    if (!info || !info.models || info.models.length === undefined) return []
    var out = []
    for (var i = 0; i < info.models.length; i++) {
      var entry = info.models[i]
      if (!entry) continue
      var name = String(entry.name)
      out.push({ value: name, label: entry.installed === true ? name : name + "  (not downloaded)" })
    }
    return out
  }

  readonly property var deviceOptions: {
    var out = []
    for (var i = 0; i < root.devices.length; i++) {
      var entry = root.devices[i]
      if (!entry) continue
      var name = String(entry.name)
      out.push({ value: name, label: entry.default === true ? name + "  (default)" : name })
    }
    return out
  }

  readonly property var styleOptions: {
    var out = []
    for (var i = 0; i < root.styles.length; i++) {
      var entry = root.styles[i]
      if (!entry) continue
      var name = String(entry.name)
      var words = name.split(/[-_]+/)
      for (var j = 0; j < words.length; j++)
        words[j] = words[j].toLowerCase() === "hud" ? "HUD" : words[j].charAt(0).toUpperCase() + words[j].slice(1)
      out.push({ value: name, label: words.join(" "), description: String(entry.description || "") })
    }
    return out
  }

  // Which key holds the model for the engine in effect, and what it says.
  // Resolved here rather than in the form because the runtime facts line needs
  // the same answer, and two copies of this loop would be two chances to
  // disagree about what is loaded.
  readonly property string modelKey: modelKeyFor(root.localSetupEngine)

  function modelKeyFor(engine) {
    for (var i = 0; i < root.keys.length; i++) {
      var spec = root.keys[i]
      if (!spec || String(spec.type) !== "dynamic_enum") continue
      if (String(spec.source || "") !== "models") continue
      if (spec.engine !== undefined && spec.engine !== null && spec.engine !== ""
          && String(spec.engine) !== engine) continue
      return String(spec.key)
    }
    return ""
  }

  readonly property string modelValue: {
    for (var i = 0; i < root.keys.length; i++) {
      var spec = root.keys[i]
      if (spec && String(spec.key) === root.modelKey)
        return spec.value === undefined || spec.value === null ? "" : String(spec.value)
    }
    return ""
  }

  // ------------------------------------------------ local and cloud setups
  //
  // A CLI that knows `[dictation]` lists `dictation.source` in its schema.
  // Then the Engine section gets the Local/Cloud flipper and edits one setup
  // at a time, and a Profiles section appears. Without it (`setupMode`
  // false) every binding below collapses to what the panel did before:
  // `localSetupEngine` is the engine in effect.

  function specOf(key) {
    for (var i = 0; i < root.keys.length; i++)
      if (root.keys[i] && String(root.keys[i].key) === key) return root.keys[i]
    return null
  }

  function valueOf(key) {
    var spec = root.specOf(key)
    return spec && spec.value !== undefined && spec.value !== null ? String(spec.value) : ""
  }

  function fileValueOf(key) {
    var spec = root.specOf(key)
    return spec && spec.file_value !== undefined && spec.file_value !== null ? String(spec.file_value) : ""
  }

  function choicesOf(key) {
    var spec = root.specOf(key)
    var raw = spec ? spec.choices : null
    var out = []
    if (raw && raw.length !== undefined)
      for (var i = 0; i < raw.length; i++) out.push(String(raw[i]))
    return out
  }

  readonly property bool setupMode: root.specOf("dictation.source") !== null
  readonly property string dictationSource: root.setupMode && root.valueOf("dictation.source") === "cloud" ? "cloud" : "local"
  readonly property string localEngine: root.setupMode ? root.valueOf("dictation.local_engine") : ""
  readonly property string cloudEngine: root.setupMode ? root.valueOf("dictation.cloud_engine") : ""
  // With no local engine set, Local runs Whisper (it never borrows the cloud
  // engine), so that is what the local setup edits.
  readonly property string localSetupEngine: !root.setupMode ? root.engine
    : (root.localEngine !== "" ? root.localEngine : "whisper")
  readonly property string cloudKeyEngine: root.cloudEngine === "remote" ? "whisper" : root.cloudEngine
  // Whether config.toml has a [dictation] table yet. The first write to it
  // fills both setups from the legacy engine key.
  readonly property bool dictationTableWritten: root.fileValueOf("dictation.source") !== ""
    || root.fileValueOf("dictation.local_engine") !== "" || root.fileValueOf("dictation.cloud_engine") !== ""
  readonly property var dictationKeys: ["dictation.source", "dictation.local_engine", "dictation.cloud_engine"]
  readonly property string basicsSectionName: "Basics"
  readonly property string localSectionName: "Local"
  readonly property string cloudSectionName: "Cloud"
  readonly property string profilesSectionName: "Profiles"
  // Profiles are edited through `config set profiles.<name>.<field>`, which
  // a CLI lists as `profile-keys` in `cli_features`.
  readonly property bool profilesSupported: root.setupMode && cli.has("profile-keys")

  // Option B: Engine is split into Local and Cloud pages; `setupView` stays
  // synchronized with the active page for SchemaForm compatibility.
  property string setupView: root.activeSection === root.cloudSectionName ? "cloud" : "local"
  property bool setupViewFromSource: false
  // Set when the user enters the Cloud page from FirstRunPage: clicking
  // "Dictate with <provider>" flips dictation.source to cloud and shows the
  // post-cloud notice encouraging a local model download.
  property bool fromFirstRunCloud: false
  property bool showPostCloudNotice: false
  readonly property bool fellBack: (root.liveDictation !== null && root.liveDictation.fell_back === true)
    || (root.dictationSource === "cloud" && root.cloudEngine === "")
  readonly property string effectiveDictationSource: (root.dictationSource === "cloud" && !root.fellBack) ? "cloud" : "local"
  property string sourceNotice: ""
  property var keyCheckResults: ({})
  property var cloudTrialStatus: null
  property var cloudDeviceInfo: null
  property string cloudTrialError: ""

  readonly property string engineSection: root.localSectionName

  // `info engines --json` entries by name: display_name, location and
  // credentials where the CLI reports them.
  property var engineInfo: ({})

  function engineLabel(name) {
    var info = root.engineInfo[name]
    if (info && info.display_name) return String(info.display_name)
    if (name === "remote") return "OpenAI-compatible server"
    if (name === "gguf") return "GGUF"
    return name === "" ? "" : name.charAt(0).toUpperCase() + name.slice(1)
  }

  readonly property var presetLabels: ({ groq: "Groq", openai: "OpenAI", together: "Together AI", mistral: "Mistral", aiapi_network: "AI API" })

  function keyStatus(name) {
    var info = root.engineInfo[name]
    var text = info && info.credentials ? String(info.credentials) : ""
    if (text === "") return { text: "voxtype doctor checks the API key", state: "" }
    return { text: text, state: /^no\b/i.test(text) ? "missing" : "ok" }
  }

  // The engines a cloud provider row comes from: every `info engines` entry
  // whose location is cloud, in the CLI's order, leaving out any this build
  // lacks. A CLI whose `info engines` predates `location` falls back to the
  // schema's cloud_engine choices.
  readonly property var cloudEngineNames: {
    var out = []
    var reported = false
    for (var name in root.engineInfo) {
      var entry = root.engineInfo[name]
      if (!entry || entry.location === undefined) continue
      reported = true
      // Remote Whisper is already represented by the presets and custom server.
      if (name !== "whisper" && String(entry.location) === "cloud" && entry.compiled !== false) out.push(String(name))
    }
    if (reported) return out
    var choices = root.choicesOf("dictation.cloud_engine")
    for (var i = 0; i < choices.length; i++)
      if (choices[i] !== "remote" && root.engineAvailability[choices[i]] !== false) out.push(choices[i])
    return out
  }

  // A provider's model and whether it streams: what `info engines` reports
  // when it does, else the engine's own `<engine>.model` and
  // `<engine>.streaming` (or a `mode` of realtime or partials) from the
  // schema, else nothing rather than a guess.
  function providerModel(engine) {
    var info = root.engineInfo[engine]
    if (info && info.model) return String(info.model)
    return root.specOf(engine + ".model") ? root.valueOf(engine + ".model") : ""
  }

  function providerStreaming(engine) {
    var info = root.engineInfo[engine]
    if (info && (info.streaming === true || info.streaming === false)) return info.streaming
    var streaming = root.specOf(engine + ".streaming")
    if (streaming) return streaming.value === true
    var mode = root.specOf(engine + ".mode")
    if (mode && mode.value) {
      var m = String(mode.value)
      if (m === "batch") return false
      if (m === "realtime" || m === "partials" || m === "streaming") return true
    }
    return null
  }

  // The schema keys a provider's inline settings show: its engine's table,
  // or the Whisper remote keys for a preset or another server.
  function providerSettingsKeys(engine) {
    var out = []
    for (var i = 0; i < root.keys.length; i++) {
      var spec = root.keys[i]
      if (!spec) continue
      var key = String(spec.key)
      if (engine === "remote") {
        if (key.indexOf("whisper.remote_") === 0 && key !== "whisper.remote_provider") out.push(spec)
      } else if (spec.engine !== undefined && spec.engine !== null && String(spec.engine) === engine) {
        out.push(spec)
      }
    }
    return out
  }

  readonly property var cloudProviders: {
    if (!root.setupMode) return []
    var out = []
    var names = root.cloudEngineNames
    var trialReady = root.cloudTrialStatus && (root.cloudTrialStatus.state === "ready" || root.cloudTrialStatus.state === "active")
    for (var i = 0; i < names.length; i++) {
      var name = names[i]
      var key = root.keyStatus(name)
      var isReady = key.state === "ok" || (name === "voxtype-cloud" && !!trialReady)
      out.push({ id: name, keyId: name, kind: "engine", engine: name, preset: "", label: root.engineLabel(name),
                 compiled: true, model: root.providerModel(name), streaming: root.providerStreaming(name),
                 keyText: key.text, keyState: isReady ? "ok" : key.state,
                 keyFrom: isReady ? key.text : "", ready: isReady,
                 configured: root.cloudEngine === name,
                 settingsKeys: root.providerSettingsKeys(name) })
    }
    if (root.choicesOf("dictation.cloud_engine").indexOf("remote") === -1) return out
    var presets = root.choicesOf("whisper.remote_provider")
    var preset = root.valueOf("whisper.remote_provider")
    var remoteModel = root.valueOf("whisper.remote_model")
    var remoteKeys = root.providerSettingsKeys("remote")
    for (var j = 0; j < presets.length; j++) {
      var id = presets[j]
      var info = root.presetInfo[id]
      var row = { id: "remote:" + id, keyId: id, kind: "preset", engine: "remote", preset: id,
                  label: (root.presetLabels[id] || root.engineLabel(id)) + " (Whisper API)",
                  compiled: true, model: preset === id ? remoteModel : "", streaming: null,
                  keyText: "Key from VOXTYPE_" + id.toUpperCase() + "_API_KEY or ~/.config/voxtype/keys/" + id,
                  keyState: "", keyFrom: "", ready: false, keyFile: "", envVar: "",
                  configured: root.cloudEngine === "remote" && preset === id, settingsKeys: remoteKeys }
      // With #1178's preset data the row says what the CLI says.
      if (info) {
        if (info.display_name) row.label = String(info.display_name)
        row.model = preset === id && remoteModel !== "" ? remoteModel : String(info.model || "")
        // `ready` is the contract; the sentence is for display.
        if (info.credentials) row.keyText = String(info.credentials)
        if (info.ready === true || info.ready === false) row.keyState = info.ready ? "ok" : "missing"
        else if (info.credentials) row.keyState = /^no\b/i.test(row.keyText) ? "missing" : "ok"
        row.ready = row.keyState === "ok"
        if (row.ready) row.keyFrom = row.keyText
        if (info.key_file) row.keyFile = String(info.key_file)
        if (info.env_vars && info.env_vars.length > 0) row.envVar = String(info.env_vars[0])
      }
      out.push(row)
    }
    var custom = root.cloudEngine === "remote" && (preset === "" || presets.indexOf(preset) === -1)
    var customEndpoint = root.valueOf("whisper.remote_endpoint")
    var customReady = customEndpoint !== "" && !(root.liveDictation && root.liveDictation.dictation && root.liveDictation.dictation.cloud && root.liveDictation.dictation.cloud.ready === false)
    out.push({ id: "remote", keyId: "custom", kind: "custom", engine: "remote", preset: "",
               label: presets.length > 0 ? "Another OpenAI-compatible server" : "OpenAI-compatible server",
               compiled: true, model: custom ? remoteModel : "", streaming: null,
               keyText: "Your own server: its address and key go in its settings",
               keyState: customReady ? "ok" : "", keyFrom: "", ready: customReady,
               configured: custom, settingsKeys: remoteKeys })
    return out
  }

  readonly property var configuredCloudProvider: {
    for (var i = 0; i < root.cloudProviders.length; i++)
      if (root.cloudProviders[i].configured) return root.cloudProviders[i]
    return null
  }

  readonly property bool localModelInstalled: {
    var info = root.engines[root.localSetupEngine]
    if (!info || !info.models || info.models.length === undefined) return false
    for (var i = 0; i < info.models.length; i++)
      if (info.models[i] && String(info.models[i].name) === root.modelValue) return info.models[i].installed === true
    return false
  }

  // The engine in effect's model, for the facts line: the local model when
  // local runs, the cloud engine's own model key when it has one.
  readonly property string activeModelValue: root.engine === root.localSetupEngine ? root.modelValue
    // Remote shares Whisper's table; its model is remote_model.
    : root.dictationSource === "cloud" && root.cloudEngine === "remote" ? root.valueOf("whisper.remote_model")
    : root.valueOf(root.modelKeyFor(root.engine))

  // ------------------------------------------------ what dictation uses now
  //
  // From `voxtype status --extended`: its `dictation` object, which while
  // the daemon runs is the daemon's own report of plain dictation's setup
  // (`live: true`), with `fell_back` when Cloud is picked but dictation runs
  // locally. A stopped daemon (`live: false`, or the stopped class) or a CLI
  // without the object shows nothing rather than a guess. It describes plain
  // dictation, never a profile's recording.
  property var liveDictation: null

  function remoteLabel() {
    var preset = root.valueOf("whisper.remote_provider")
    if (preset === "") return root.engineLabel("remote")
    var info = root.presetInfo[preset]
    return info && info.display_name ? String(info.display_name) : (root.presetLabels[preset] || root.engineLabel(preset))
  }

  readonly property bool dictatingProblem: root.dictatingText.indexOf("Not ready") === 0

  // The schema's `remote_presets` (#1178) by id: display_name, model,
  // env_vars, key_file and credentials. Empty on a CLI without it.
  readonly property var presetInfo: {
    var out = ({})
    var list = root.schema && root.schema.remote_presets ? root.schema.remote_presets : null
    if (list && list.length !== undefined)
      for (var i = 0; i < list.length; i++)
        if (list[i] && list[i].id) out[String(list[i].id)] = list[i]
    return out
  }

  readonly property string dictatingText: {
    var d = root.liveDictation
    if (!d || !root.daemonRunning || !d.dictation || !d.dictation.engine) return ""
    var report = d.dictation
    // `live` false means no daemon wrote this: the CLI read the file.
    if (report.live === false) return ""
    var engine = String(report.engine)
    // Cloud picked with nothing to dictate with runs locally; so does the
    // line. A CLI that reports `fell_back` says so; an older one is read
    // from cloud_engine.
    var fellBack = report.fell_back !== undefined ? report.fell_back === true
      : (report.cloud_engine === null || report.cloud_engine === undefined || report.cloud_engine === "")
    var cloud = String(report.source) === "cloud" && !fellBack
    var name = engine === "remote" ? root.remoteLabel() : root.engineLabel(engine)
    // A daemon that reports `ready: false` cannot dictate; say why, in the
    // tray's words ("Not ready (Soniox Cloud: no API key)").
    if (report.ready === false && report.problem)
      return "Not ready (" + (cloud ? name + " Cloud: " : "") + String(report.problem) + ")"
    if (cloud) return "Dictating: Cloud (" + name + ")"
    var model = report.model !== undefined && report.model !== null ? String(report.model)
      : (d.model ? String(d.model) : "")
    model = model.slice(model.lastIndexOf("/") + 1)
    return "Dictating: Local (" + root.engineLabel(engine) + (model !== "" ? " " + model : "") + ")"
  }

  function flipSource(next) {
    root.sourceNotice = ""
    root.clearError("dictation.source")
    cli.setKey("dictation.source", next)
  }

  function dictateWithCloud() {
    root.sourceNotice = ""
    root.clearError("dictation.source")
    cli.setKey("dictation.source", "cloud")
    if (root.fromFirstRunCloud) {
      root.fromFirstRunCloud = false
      root.showPostCloudNotice = true
    }
  }

  function useCloudProvider(p) {
    root.clearError("dictation.cloud_engine")
    root.clearError("whisper.remote_provider")
    var group = "cloud-provider:" + Date.now()
    cli.setKey("dictation.cloud_engine", p.engine, group)
    if (p.kind === "preset") cli.setKey("whisper.remote_provider", p.preset, group)
    else if (p.kind === "custom" && root.fileValueOf("whisper.remote_provider") !== "")
      cli.unsetKey("whisper.remote_provider", group)
  }

  // A model picked in the local setup. Editing a setup never switches to
  // it, so with [dictation] the pick goes through `select-model
  // --keep-source`, which leaves dictation.source where it is (and, with no
  // [dictation] table yet, fills the cloud setup from the legacy engine key).
  function selectLocalModel(name, language, targetEngine) {
    var eng = targetEngine ? String(targetEngine) : ""
    if (eng === "") {
      for (var i = 0; i < root.allLocalModels.length; i++) {
        if (root.allLocalModels[i] && root.allLocalModels[i].name === name) {
          eng = root.allLocalModels[i].engine
          break
        }
      }
    }
    if (eng === "") eng = root.localSetupEngine
    var keep = root.setupMode
    if (eng === "gguf") cli.selectModel("gguf", name, language, keep)
    // A plain model write leaves [dictation] alone.
    else if (eng === root.localSetupEngine && root.modelKey !== "") cli.setKey(root.modelKey, name)
    // A language hint is GGUF-only in select-model.
    else if (eng !== "") cli.selectModel(eng, name, "", keep)
  }

  // ------------------------------------------------ profiles

  property var profiles: ({})
  // Profile fields the daemon reads per recording (`profile_keys` entries
  // with restart_required false). A CLI without `profile_keys` gives none,
  // and every profile change asks for a restart, as before.
  property var profileLiveFields: []
  // key -> the warning its last `config set --json` printed ("" for none).
  property var writeWarnings: ({})

  // `keys status --json` by id: the providers whose key `keys set` can save.
  property var keyTargets: ({})
  // id -> what the last save said, or why it failed.
  property var keyNotices: ({})
  property var keyErrors: ({})

  function liveProfileFields(list) {
    var out = []
    if (list && list.length !== undefined)
      for (var i = 0; i < list.length; i++)
        if (list[i] && list[i].field && list[i].restart_required === false) out.push(String(list[i].field))
    return out
  }

  // The part of `profiles` a running daemon cached at startup: each profile
  // without its live fields, null fields and an empty vocabulary. A profile
  // left with nothing is dropped, so creating, renaming or deleting one that
  // only sets live fields asks for no restart either.
  function restartProfiles(profiles, live) {
    var out = ({})
    var names = []
    for (var n in profiles) names.push(n)
    names.sort()
    for (var i = 0; i < names.length; i++) {
      var entry = profiles[names[i]]
      if (!entry || typeof entry !== "object") continue
      var kept = ({})
      var any = false
      var fields = []
      for (var f in entry) fields.push(f)
      fields.sort()
      for (var j = 0; j < fields.length; j++) {
        var field = fields[j]
        var value = entry[field]
        if (live.indexOf(field) !== -1 || value === null || value === undefined) continue
        if (field === "vocabulary" && value && typeof value === "object"
            && (!value.terms || value.terms.length === 0) && !value.terms_file) continue
        kept[field] = value
        any = true
      }
      if (any) out[names[i]] = kept
    }
    return out
  }
  property int profileEditors: 0
  // profile name -> [{ keys, where }]
  property var profileBindings: ({})
  property string copyNotice: ""
  property string copyToken: ""

  // [{ value, label }]: follow the flipper, the two setups, then every
  // engine this build has.
  readonly property var profileEngineOptions: {
    var cloudName = root.configuredCloudProvider ? root.configuredCloudProvider.label : "not set up"
    var out = [
      { value: "", label: "Follow the flipper (" + (root.dictationSource === "cloud" ? "Cloud" : "Local") + ")" },
      { value: "local", label: "Local (" + root.engineLabel(root.localSetupEngine) + ")" },
      { value: "cloud", label: "Cloud (" + cloudName + ")" }
    ]
    var names = root.choicesOf("dictation.local_engine").concat(root.choicesOf("dictation.cloud_engine"))
    for (var i = 0; i < names.length; i++) {
      var available = names[i] === "remote" || root.engineAvailability[names[i]] !== false
      if (available) out.push({ value: names[i], label: root.engineLabel(names[i]) })
    }
    return out
  }

  function profileEngineFor(value) {
    if (value === "local") return root.localSetupEngine
    if (value === "cloud") return root.cloudKeyEngine
    if (value === "") return root.dictationSource === "cloud" && root.cloudEngine !== "" ? root.cloudKeyEngine : root.localSetupEngine
    return value === "remote" ? "" : value
  }

  function profileModelOptions(value) {
    var engine = root.profileEngineFor(value)
    var info = engine !== "" ? root.engines[engine] : null
    if (!info || !info.models || info.models.length === undefined) return []
    var out = []
    for (var i = 0; i < info.models.length; i++) {
      var entry = info.models[i]
      if (!entry || entry.installed !== true) continue
      out.push({ value: String(entry.name), label: String(entry.name) })
    }
    return out
  }

  // `grep -rsHn` lines from the Hyprland config: path:line:text, in Lua
  // (`o.bind("SUPER + CTRL + V", "...", "voxtype record start --profile x")`)
  // or hyprland.conf (`bind = SUPER CTRL, V, exec, ...`).
  function applyBindings(lines) {
    var found = ({})
    var dir = cli.hyprConfigDir + "/"
    for (var i = 0; i < lines.length; i++) {
      var m = /^(.*?):(\d+):(.*)$/.exec(String(lines[i] || ""))
      if (!m) continue
      var text = m[3].trim()
      // Comments: # in hyprland.conf, -- at the start of a Lua line.
      if (text.charAt(0) === "#" || text.indexOf("--") === 0) continue
      var named = /--profile[= ]+["']?([A-Za-z0-9_-]+)/.exec(text)
      if (!named) continue
      var lua = /\bbind\s*\(\s*["']([^"']*)["']/.exec(text)
      var bind = /^bind[a-z]*\s*=\s*([^,]*),\s*([^,]*),/.exec(text)
      var keys = lua ? lua[1].trim()
        : bind ? ((bind[1].trim() !== "" ? bind[1].trim() + " + " : "") + bind[2].trim()) : "a binding"
      var file = m[1].indexOf(dir) === 0 ? m[1].slice(dir.length) : m[1]
      var list = found[named[1]] ? found[named[1]].slice() : []
      list.push({ keys: keys, where: file + ":" + m[2] })
      found[named[1]] = list
    }
    root.profileBindings = found
  }

  // ------------------------------------------------ first run

  // The `setup first-run --json` object, or null (a CLI without it).
  property var firstRun: null
  // A refresh asked for the first-run state; it is read once the schema says
  // the CLI has `setup first-run`.
  property bool firstRunPending: false
  // "Choose later" or "Use the cloud", for this summon.
  property bool firstRunDismissed: false
  property string firstRunError: ""
  readonly property bool showFirstRun: root.view === "settings" && !root.degraded
    && (cli.firstRunDownload || (root.firstRun !== null && root.firstRun.needs_choice === true && !root.firstRunDismissed))

  // Lands on one setup of the Engine section, past the first-run page: the
  // payload's `setup` and the `setup` IPC verb.
  function showSetup(which) {
    if (which === "cloud") {
      root.chooseCloudFirst()
      return
    }
    root.firstRunDismissed = true
    root.fromFirstRunCloud = false
    root.searchText = ""
    root.activeSection = root.localSectionName
  }

  function chooseCloudFirst() {
    root.firstRunDismissed = true
    root.fromFirstRunCloud = true
    root.searchText = ""
    root.activeSection = root.cloudSectionName
  }

  // ---------------------------------------------------------------- lifecycle

  function open(payloadJson) {
    var payload = {}
    try { payload = JSON.parse(payloadJson || "{}") || {} } catch (e) {}

    root.view = payload.view === "meetings" ? "meetings" : payload.view === "history" ? "history" : "settings"
    root.opened = true
    if (root.view === "history") {
      var path = payload.config === undefined ? "" : String(payload.config)
      var host = root.historyHosts[path]
      if (!host) {
        host = historyHostFactory.createObject(root, { configPath: path })
        if (!host) { root.opened = false; return }
        var next = Object.assign({}, root.historyHosts)
        next[path] = host
        root.historyHosts = next
      }
      root.activeHistoryHost = host
      host.window.refresh()
      return
    }
    if (root.view === "meetings") {
      meetings.select(payload)
      return
    }
    if (!cli.downloading) root.selectedFamily = ""
    // Re-read on every summon: the config file may have been edited by the
    // TUI, another shell, or an upgrade since the last time we looked.
    root.searchText = ""
    root.errors = ({})
    root.engineError = ""
    root.replacementsError = ""
    root.restartError = ""
    root.schemaError = ""
    root.upgradeDeclinedHere = false
    root.upgradeActionError = ""
    root.osdOfferError = ""
    root.osdStyleNotice = ""
    root.osdPreviewNotice = ""
    root.secretErrors = ({})
    root.secretNotices = ({})
    root.firstRunDismissed = false
    root.firstRunError = ""
    root.firstRunLanguage = ""
    root.adviseError = ""
    root.adviseNotice = ""
    root.advisePreviews = ({})
    root.binaryCleanupResult = null
    root.sourceNotice = ""
    root.copyNotice = ""
    root.writeWarnings = ({})
    root.keyNotices = ({})
    root.keyErrors = ({})
    root.fromFirstRunCloud = false
    root.setupViewFromSource = true
    root.pendingSection = payload.section !== undefined ? root.canonicalSection(payload.section) : ""
    if (root.pendingSection !== "") root.activeSection = root.pendingSection
    // {"setup":"cloud"} is what the daemon's "Use the cloud" opens: the
    // Engine section's cloud setup, past the first-run page. "local" is the
    // same for the local setup.
    if (payload.setup === "cloud" || payload.setup === "local") root.showSetup(payload.setup)

    root.refreshAll()

    // The layer surface is mapped after this returns, so focus has to be taken
    // once the window exists or Escape and typing land nowhere. The card's key
    // catcher is the fallback holder; the search field takes it from there when
    // there is a form to search.
    Qt.callLater(function() {
      if (!root.opened) return
      settingsCard.keyCatcher.forceActiveFocus()
      if (!root.degraded) sidebar.focusSearch()
    })
  }

  // Everything the panel shows comes from one of these. A summon and the
  // `section` verb on an open panel both re-read all of it: either can follow a
  // change made behind the panel's back (an upgrade, a new binary, a tray
  // click after a model update).
  // The account's full name, offered (as placeholder text) for an unset
  // meeting.my_name; "" when there is none or the CLI cannot say.
  property string myNameSuggestion: ""

  function refreshAll() {
    cli.fetchSchema()
    cli.fetchStatus()
    cli.fetchUnit()
    cli.fetchAccel()
    cli.fetchModels()
    cli.fetchEngines()
    cli.fetchDevices()
    cli.fetchStyles()
    cli.fetchUpgrade()
    cli.fetchAdvise()
    cli.fetchRecommend(root.firstRunLanguage)
    cli.fetchPluginLink()
    cli.fetchOsdStatus()
    cli.probeOsdPreview()
    cli.fetchMyName()
    root.firstRunPending = true
    cli.fetchBindings()
  }

  // A binary that cannot be run cannot vouch for anything shown from its last
  // answers: the version, the configured model, the daemon state. Showing them
  // anyway is how a stale dev.json once left the panel presenting an old
  // release as current, with no error at all.
  function clearCliState() {
    root.schema = null
    root.keys = []
    root.sections = []
    root.engine = ""
    root.localBackend = ({ id: "voxasr", label: "VoxASR", description: "Native GGUF speech runtime" })
    root.modelFamilies = []
    root.selectedFamily = ""
    root.voxtypeVersion = ""
    root.daemonVersionLabel = ""
    root.daemonVersionDiffers = false
    root.configPath = ""
    root.replacements = ({})
    root.engineChoices = []
    root.engines = ({})
    root.engineAvailability = ({})
    root.devices = []
    root.styles = []
    root.daemonState = ""
    root.daemonRunning = false
    root.statusKnown = false
    root.accelState = ""
    root.accelBackend = ""
    root.accelEvidence = ""
    root.upgradeStatus = null
    root.adviseReport = null
    root.advisePreviews = ({})
    root.binaryCleanupResult = null
    root.recommendInfo = null
    root.pluginLink = null
    root.osdStatus = null
    root.secrets = []
    root.secretStatus = ({})
    root.infoErrors = ({})
    root.engineInfo = ({})
    root.liveDictation = null
    root.profiles = ({})
    root.firstRun = null
  }

  function noteInfoError(what, message) {
    var next = ({})
    for (var k in root.infoErrors) if (k !== what) next[k] = root.infoErrors[k]
    if (message !== "") next[what] = message
    root.infoErrors = next
  }

  readonly property string infoErrorText: {
    var lines = []
    for (var k in root.infoErrors) lines.push("voxtype info " + k + " failed: " + root.infoErrors[k])
    return lines.join("\n")
  }

  // The sidebar is hidden in the degraded state, and a hidden item cannot hold
  // focus, so Escape needs a home again.
  function refocusCard() {
    Qt.callLater(function() {
      if (root.opened) settingsCard.keyCatcher.forceActiveFocus()
    })
  }

  function close() {
    root.opened = false
  }

  function dismiss() {
    if (root.shell && typeof root.shell.hide === "function")
      root.shell.hide(root.pluginId)
    else close()
  }

  // Anything that opens its own window has to be launched after this panel is
  // out of the way. The panel is a layer-shell surface on the overlay layer
  // holding exclusive keyboard focus, so a terminal (or an editor) spawned while
  // it is up appears *behind* it and never takes focus — the user clicks the
  // button and, as far as they can tell, nothing happens. Dismiss first, spawn
  // on the next event-loop pass so the surface is actually gone.
  function dismissThen(action) {
    root.dismiss()
    Qt.callLater(action)
  }

  // A finished download is a fact the panel already knows, so it does not wait
  // for the catalog to confirm it. The re-fetch still follows and remains the
  // authority — this only closes the window where a successful download would
  // otherwise still be labelled "not downloaded".
  function markModelInstalled(name) {
    var wanted = String(name)
    var next = ({})
    for (var engineName in root.engines) {
      var info = root.engines[engineName]
      var models = info ? info.models : null
      if (!models || models.length === undefined) {
        next[engineName] = info
        continue
      }
      var copied = []
      var changed = false
      for (var i = 0; i < models.length; i++) {
        var entry = models[i]
        if (entry && String(entry.name) === wanted && entry.installed !== true) {
          var updated = ({})
          for (var f in entry) updated[f] = entry[f]
          updated.installed = true
          copied.push(updated)
          changed = true
        } else {
          copied.push(entry)
        }
      }
      if (!changed) {
        next[engineName] = info
        continue
      }
      var copiedInfo = ({})
      for (var k in info) copiedInfo[k] = info[k]
      copiedInfo.models = copied
      next[engineName] = copiedInfo
    }
    root.engines = next
  }

  function noteDownloadError(engine, model, message) {
    var identity = engine + ":" + model
    var next = ({})
    for (var k in root.downloadErrors) if (k !== identity) next[k] = root.downloadErrors[k]
    if (message !== "") next[identity] = message
    root.downloadErrors = next
  }

  function noteUpgradeError(offerId, message) {
    var next = ({})
    for (var k in root.upgradeErrors) if (k !== offerId) next[k] = root.upgradeErrors[k]
    if (message !== "") next[offerId] = message
    root.upgradeErrors = next
  }

  function acceptUpgrade(offerId) {
    if (cli.downloading) return
    var model = ""
    var offers = root.upgradeStatus ? root.upgradeStatus.offers : null
    if (offers && offers.length !== undefined)
      for (var i = 0; i < offers.length; i++)
        if (offers[i] && String(offers[i].id) === offerId) model = String(offers[i].model || "")
    root.noteUpgradeError(offerId, "")
    root.upgradeActionError = ""
    cli.startUpgrade(offerId, model)
  }

  function acceptProfileUpgrade(profile, offerId) {
    if (cli.downloading) return
    var model = ""
    var profs = root.upgradeStatus ? root.upgradeStatus.profile_offers : null
    if (profs && profs.length !== undefined)
      for (var i = 0; i < profs.length; i++) {
        if (!profs[i] || String(profs[i].profile) !== profile) continue
        var offers = profs[i].offers || []
        for (var j = 0; j < offers.length; j++)
          if (offers[j] && String(offers[j].id) === offerId) model = String(offers[j].model || "")
      }
    root.upgradeActionError = ""
    cli.startProfileUpgrade(profile, offerId, model)
  }

  // A config change the running daemon has not read.
  function noteRestartNeeded() {
    if (!root.restartNeeded) {
      root.restartBaselinePending = true
      cli.fetchUnit()
    }
    root.restartNeeded = true
  }

  // Styles belong to the Quickshell OSD. A pick on another frontend is never a
  // silent no-op: with Quickshell available the frontend goes to auto as well
  // (and the row says so); without it nothing is written and the row says why.
  // A CLI without `setup osd --status` gives no answer, so the pick is written
  // as it always was.
  function setStyle(value) {
    var s = root.osdStatus
    root.osdStyleNotice = ""
    if (!s || String(s.active || "") === "quickshell") {
      cli.setKey("osd.style", value)
      root.previewStyle(value)
      return
    }
    if (s.quickshell_available === true) {
      root.osdFrontendSwitchPending = true
      cli.setKey("osd.style", value)
      cli.setKey("osd.frontend", "auto")
      root.previewStyle(value)
      return
    }
    root.osdStyleNotice = "Not changed: styles need the Quickshell OSD, which is not available on this system."
    // Put the picker back on the value the config actually holds.
    form.revertRow("osd.style")
  }

  function requestSet(key, value) {
    if (String(key) === "osd.style") root.setStyle(value)
    else cli.setKey(key, value)
  }

  function switchToQuickshellOsd() {
    root.osdOfferError = ""
    cli.useAutoOsd()
  }

  function startModelDownload(name, targetEngine) {
    var eng = targetEngine ? String(targetEngine) : ""
    var argument = String(name)
    for (var i = 0; i < root.allLocalModels.length; i++) {
      var entry = root.allLocalModels[i]
      if (!entry || entry.name !== name) continue
      if (eng !== "" && entry.engine !== eng) continue
      eng = entry.engine
      if (entry.downloadArg) argument = String(entry.downloadArg)
      break
    }
    if (eng === "") eng = root.localSetupEngine
    root.noteDownloadError(eng, name, "")
    cli.startDownload(name, argument, eng)
  }

  // ---------------------------------------------------------------- ipc
  //
  // A second way in, for keybinds and scripts: `omarchy-shell
  // io.voxtype.settings toggle` instead of `omarchy-shell shell toggle
  // io.voxtype.settings '{}'`. Both land in the same place — every verb here
  // routes through the shell's summon/hide rather than flipping `opened`
  // directly, so the shell's own record of which panels are open stays right
  // and the existing summon path is untouched.
  //
  // The handler only exists while this item does, which is why the manifest
  // sets `keepLoaded`: without it the panel is instantiated on summon and the
  // target would be missing exactly when a keybind needs it.

  readonly property string pluginId: (root.manifest && root.manifest.id) || "io.voxtype.settings"

  function requestOpen(payloadJson) {
    if (!root.shell || typeof root.shell.summon !== "function") return "no-shell"
    return root.shell.summon(root.pluginId, payloadJson) ? "ok" : "unknown"
  }

  IpcHandler {
    target: "io.voxtype.settings"

    function open(): string {
      // Already up: leave the panel as the user left it rather than resetting
      // its search and section.
      if (root.opened && root.view === "settings") return "ok"
      return root.requestOpen("{}")
    }

    function close(): string {
      if (!root.shell || typeof root.shell.hide !== "function") return "no-shell"
      return root.shell.hide(root.pluginId) ? "ok" : "unknown"
    }

    function toggle(): string {
      if (!root.shell || typeof root.shell.toggle !== "function") return "no-shell"
      root.shell.toggle(root.pluginId, "{}")
      return "ok"
    }

    // Opens on a named section, or jumps to it if the panel is already up. An
    // unknown name lands on the first section, same as a stale payload does.
    // Opens on the Engine section's local or cloud setup, or jumps there on
    // an open panel (re-reading everything, as `section` does). Unlike
    // `shell toggle` with a {"setup": ...} payload, it never closes a panel
    // that is already up, which is what a notification's action wants.
    function setup(name: string): string {
      var which = String(name || "")
      if (which !== "local" && which !== "cloud") return "usage: setup local|cloud"
      if (root.opened && root.view === "settings") {
        root.refreshAll()
        sidebar.searchField.text = ""
        form.clearHighlight()
        root.showSetup(which)
        return "ok"
      }
      return root.requestOpen(JSON.stringify({ setup: which }))
    }

    function section(name: string): string {
      var wanted = root.canonicalSection(name || "")
      if (wanted === "") return "usage: section <name>"
      if (root.opened && root.view === "settings") {
        // The tray's "Model update available" lands here on an open panel,
        // and so can a jump made after the binary or config changed. Re-read
        // everything, as a summon does, not just the upgrade offers.
        root.refreshAll()
        // With no schema there are no sections to check against yet. Aim at
        // the one asked for; the schema read lands on it if it exists, or on
        // the first section if not, as a summon with a stale payload does.
        if (root.degraded) {
          root.pendingSection = wanted
          root.activeSection = wanted
          return "ok"
        }
        if (root.sections.indexOf(wanted) === -1) {
          if (wanted === root.healthSectionName && root.adviseReport === null) {
            root.pendingSection = wanted
            root.activeSection = wanted
            root.searchText = ""
            sidebar.searchField.text = ""
            form.clearHighlight()
            return "ok"
          }
          root.pendingSection = ""
          return "unknown section: " + wanted
        }
        root.pendingSection = wanted
        root.activeSection = wanted
        root.searchText = ""
        sidebar.searchField.text = ""
        form.clearHighlight()
        return "ok"
      }
      return root.requestOpen(JSON.stringify({ section: wanted }))
    }

    // History uses an immutable client for each explicit configuration.
    function history(): string {
      return root.requestOpen(JSON.stringify({ view: "history" }))
    }

    function historyConfig(path: string): string {
      return root.requestOpen(JSON.stringify({ view: "history", config: path }))
    }

    // The live meeting view, or a no-op if its surface is already up (#1229).
    function meetings(): string {
      if (root.opened && root.view === "meetings") {
        if (meetings.surfaceVisible) return "ok"
        root.dismiss()
      }
      return root.requestOpen(JSON.stringify({ view: "meetings" }))
    }

    // Restarts the daemon, not the panel — the same button the restart banner
    // offers, reachable without opening anything. There is deliberately no
    // `status` verb: `voxtype status --format json` already answers that, and a
    // closed panel has not asked the daemon anything yet.
    function restart(): string {
      cli.restartDaemon()
      return "ok"
    }

    // Starts the same download the model row's button starts, tracked by the
    // same progress and reported by the same header chip. Worth having for its
    // own sake — it is the only way to drive a download without a pointer — and
    // it makes the download path scriptable alongside the other verbs.
    function download(model: string): string {
      var name = String(model || "")
      if (name === "") return "usage: download <model>"
      if (cli.downloading) return "busy: already downloading " + cli.downloadModel
      root.startModelDownload(name)
      return "ok"
    }

    function cancelDownload(): string {
      if (!cli.downloading) return "idle"
      cli.cancelDownload()
      return "ok"
    }
  }

  // ---------------------------------------------------------------- schema

  // Keep existing IPC callers and older executable schemas usable without
  // inventing any settings that the executable did not advertise.
  function canonicalSection(name) {
    var legacy = {
      "Engine": root.localSectionName,
      "Text": "Text cleanup",
      "Text Cleanup": "Text cleanup",
      "VAD": "Voice detection",
      "OSD": "On-screen display",
      "Waybar": "Status"
    }
    var key = String(name)
    return legacy.hasOwnProperty(key) ? legacy[key] : key
  }

  function applySchema(next) {
    root.schemaError = ""
    root.cliMissing = ""
    root.cliMissingSource = ""
    root.schema = next
    // Before anything below reads it: the sections depend on profile-keys.
    var features = []
    if (next.cli_features && next.cli_features.length !== undefined)
      for (var fi = 0; fi < next.cli_features.length; fi++) features.push(String(next.cli_features[fi]))
    cli.features = features
    if (cli.has("cloud-trial")) cli.fetchCloudStatus(false)
    if (root.firstRunPending) {
      root.firstRunPending = false
      if (cli.has("setup-first-run")) cli.fetchFirstRun(root.firstRunLanguage)
      else root.firstRun = null
      if (cli.has("keys-set")) cli.fetchKeyStatus()
      else root.keyTargets = ({})
    }
    // VoxtypeCli validates the parsed JSON array before emitting it. Crossing
    // its signal(var) can wrap it as a QML sequence: length/indexing survive,
    // but Array.isArray does not. Rejecting that wrapper hides every section.
    var normalized = []
    var restartValues = []
    var incoming = next.keys && next.keys.length !== undefined ? next.keys : []
    // A running daemon re-reads [dictation] before each recording, and once
    // the table exists the legacy `engine` key only mirrors it, so neither
    // asks for a restart. That includes the write that creates the table.
    var liveEngine = false
    var engineFile = ""
    for (var d = 0; d < incoming.length; ++d)
      if (incoming[d] && String(incoming[d].key).indexOf("dictation.") === 0
          && incoming[d].file_value !== undefined && incoming[d].file_value !== null) liveEngine = true
    for (var i = 0; i < incoming.length; ++i) {
      if (!incoming[i]) continue
      var spec = ({})
      for (var key in incoming[i]) spec[key] = incoming[i][key]
      spec.section = canonicalSection(spec.section || "")
      normalized.push(spec)
      var name = String(spec.key)
      if (name === "engine") engineFile = JSON.stringify(spec.file_value === undefined ? null : spec.file_value)
      else if (name.indexOf("history.") !== 0 && name.indexOf("dictation.") !== 0)
        restartValues.push([name, spec.file_value])
    }
    // Scalars use file-layer values rather than environment overrides or TOML
    // formatting. Replacements and profiles are separate canonical structures;
    // profile vocabulary is cached at daemon startup. Our own live History
    // writes must not create or clear an unrelated restart requirement.
    root.profileLiveFields = root.liveProfileFields(next.profile_keys)
    var restartState = JSON.stringify([restartValues, next.replacements || ({}),
                                       root.restartProfiles(next.profiles || ({}), root.profileLiveFields)])
    var engineChanged = root.restartEngineFile !== engineFile && !liveEngine && !root.restartEngineLive
    if (root.configPath === String(next.config_path || "")
        && root.restartFileState !== "" && (root.restartFileState !== restartState || engineChanged)
        && !cli.upgrading && Date.now() - root.upgradeSettledAt > 2000
        && cli.restartRequestedAt < root.configChangedAt)
      root.noteRestartNeeded()
    root.restartFileState = restartState
    root.restartEngineFile = engineFile
    root.restartEngineLive = liveEngine
    root.keys = normalized
    var secrets = []
    var incomingSecrets = next.secrets && next.secrets.length !== undefined ? next.secrets : []
    for (var si = 0; si < incomingSecrets.length; ++si) {
      if (!incomingSecrets[si] || !incomingSecrets[si].key) continue
      var secret = ({})
      for (var sf in incomingSecrets[si]) secret[sf] = incomingSecrets[si][sf]
      secret.section = canonicalSection(secret.section || "")
      secrets.push(secret)
    }
    root.secrets = secrets
    cli.fetchSecretStatuses(secrets)
    root.activeSection = canonicalSection(root.activeSection)
    var targetSection = root.pendingSection !== "" ? canonicalSection(root.pendingSection) : root.activeSection
    root.engine = next.engine === undefined || next.engine === null ? "" : String(next.engine)
    root.voxtypeVersion = next.voxtype_version ? String(next.voxtype_version) : ""
    root.daemonVersionLabel = next.daemon_version_label ? String(next.daemon_version_label) : ""
    root.daemonVersionDiffers = next.daemon_version_differs === true
    root.configPath = next.config_path ? String(next.config_path) : ""
    root.replacements = (next.replacements && typeof next.replacements === "object") ? next.replacements : ({})
    root.profiles = (next.profiles && typeof next.profiles === "object") ? next.profiles : ({})
    root.sections = computeSections(root.keys, next.replacements !== undefined)
    root.engineChoices = root.setupMode ? root.choicesOf("dictation.local_engine") : computeEngineChoices(root.keys)

    if (root.sections.indexOf(targetSection) !== -1) {
      root.activeSection = targetSection
      root.pendingSection = ""
    } else if (targetSection === root.healthSectionName && root.adviseReport === null) {
      // `advise --json` is still in flight; keep Health pending so onAdviseLoaded lands there.
      root.activeSection = targetSection
    } else if (root.sections.indexOf(root.activeSection) === -1) {
      root.activeSection = root.sections.length > 0 ? root.sections[0] : ""
      root.pendingSection = ""
    }

    // Delegates are rebuilt from scratch on a new schema, so any focus they
    // were holding is gone with them.
    form.activeEditors = 0
  }

  // Sidebar order is schema order: the first time a section name appears in
  // keys[] is where it sits.
  function computeSections(list, hasReplacements) {
    var out = []
    var seen = ({})
    if (root.setupMode) {
      out.push(root.basicsSectionName)
      seen[root.basicsSectionName] = true
      out.push(root.localSectionName)
      seen[root.localSectionName] = true
      out.push(root.cloudSectionName)
      seen[root.cloudSectionName] = true
      if (root.profilesSupported) {
        out.push(root.profilesSectionName)
        seen[root.profilesSectionName] = true
      }
    }
    for (var i = 0; i < list.length; i++) {
      var spec = list[i]
      if (!spec) continue
      // A key belonging to another engine must not conjure a section that has
      // nothing in it.
      if (spec.engine !== undefined && spec.engine !== null && spec.engine !== ""
          && String(spec.engine) !== root.engine && String(spec.engine) !== root.localSetupEngine
          && String(spec.engine) !== root.cloudKeyEngine) continue
      var section = canonicalSection(spec.section || "")
      if (section === "" || seen[section]) continue
      seen[section] = true
      out.push(section)
      if (!root.setupMode && root.profilesSupported && String(spec.key) === "engine") {
        out.push(root.profilesSectionName)
        seen[root.profilesSectionName] = true
      }
    }
    if (root.profilesSupported && !seen[root.profilesSectionName]) out.push(root.profilesSectionName)
    if (root.adviseReport !== null && !seen[root.healthSectionName]) {
      out.push(root.healthSectionName)
      seen[root.healthSectionName] = true
    }
    if (hasReplacements) out.push(root.replacementsSectionName)
    return out
  }

  function computeEngineChoices(list) {
    for (var i = 0; i < list.length; i++) {
      var spec = list[i]
      if (spec && String(spec.key) === "engine" && spec.choices
          && spec.choices.length !== undefined) return spec.choices
    }
    return []
  }

  // ---------------------------------------------------------------- writes

  function recordError(key, message) {
    if (key === "engine") {
      root.engineError = message
      return
    }
    if (key.indexOf("text.replacements.") === 0) {
      root.replacementsError = message
      return
    }
    var next = ({})
    for (var k in root.errors) next[k] = root.errors[k]
    next[key] = message
    root.errors = next
  }

  function clearError(key) {
    if (key === "engine") root.engineError = ""
    if (key.indexOf("text.replacements.") === 0) root.replacementsError = ""
    if (root.errors[key] === undefined) return
    var next = ({})
    for (var k in root.errors) if (k !== key) next[k] = root.errors[k]
    root.errors = next
  }

  VoxtypeCli {
    id: cli
    manifest: root.manifest

    onSchemaLoaded: function(next) { root.applySchema(next) }
    onSchemaFailed: function(message) {
      // It ran, so whatever it said is the error now, not a missing binary.
      root.cliMissing = ""
      root.cliMissingSource = ""
      root.schemaError = message
      root.keys = []
      root.sections = []
      root.refocusCard()
    }
    onCliUnavailable: function(bin) {
      var wasDegraded = root.degraded
      root.cliMissing = bin
      root.cliMissingSource = cli.binSource
      root.clearCliState()
      if (!wasDegraded) root.refocusCard()
    }
    onInfoFailed: function(what, message) {
      root.noteInfoError(what, message)
      // An empty list is what the panel already survives when a build lacks
      // the reader; a stale one is a claim about a binary that just failed.
      if (what === "engines") root.engineAvailability = ({})
      else if (what === "devices") root.devices = []
      else if (what === "styles") root.styles = []
    }
    onPluginLinkLoaded: function(status) { root.pluginLink = status }
    onOsdStatusLoaded: function(status) { root.osdStatus = status }
    onOsdPreviewProbeLoaded: function(report) { root.osdPreviewReport = report }
    onOsdPreviewFailed: function(message) { root.osdPreviewNotice = "The live sample failed: " + message }
    onMyNameLoaded: function(answer) { root.myNameSuggestion = answer && answer.suggestion ? String(answer.suggestion) : "" }
    onSecretStatusLoaded: function(key, status) {
      root.secretStatus = root.withEntry(root.secretStatus, key, status)
    }
    onSecretActionFinished: function(key, action, ok, message, result) {
      root.secretErrors = root.withEntry(root.secretErrors, key, ok ? "" : message)
      var notice = ""
      if (ok && action === "set") {
        root.secretSaves = root.withEntry(root.secretSaves, key, (root.secretSaves[key] || 0) + 1)
        var host = result && result.host ? String(result.host) : ""
        var n = result ? result.events : null
        notice = host === "" ? "Saved." : "Linked to " + host + (n === null || n === undefined ? "." :
          ": " + n + (n === 1 ? " event" : " events") + " in the next 48 hours.")
      }
      if (ok && action === "clear") notice = "Removed."
      root.secretNotices = root.withEntry(root.secretNotices, key, notice)
      // The schema carries set/host/last_error; reading it again also reads
      // every status_command again.
      cli.fetchSchema()
    }
    onOsdActionFinished: function(action, ok, message) {
      if (action === "use-auto") {
        if (ok) {
          // The config changed; the panel's restart flow is what makes it
          // live, with its own validation and error banner.
          cli.restartDaemon()
          cli.fetchSchema()
        } else {
          root.osdOfferError = message
        }
      } else if (!ok) {
        console.warn("Voxtype panel: could not record Not now for the OSD offer (" + message
                     + "); hiding it for this session")
        root.osdDismissedHere = true
      }
      cli.fetchOsdStatus()
    }
    onCopyDismissFinished: function(ok, message) {
      if (!ok) {
        console.warn("Voxtype panel: could not record Not now (" + message + "); hiding the banner for this session")
        root.copyDismissedHere = true
      }
      cli.fetchPluginLink()
    }
    onModelsLoaded: function(engines) { root.engines = engines }
    onModelCatalogLoaded: function(catalog) {
      if (catalog && catalog.local_backend && typeof catalog.local_backend === "object") {
        root.localBackend = {
          id: String(catalog.local_backend.id || "voxasr"),
          label: String(catalog.local_backend.label || "VoxASR"),
          description: String(catalog.local_backend.description || "Native GGUF speech runtime")
        }
      }
      var fams = []
      var rawFams = catalog && catalog.families ? catalog.families : null
      if (rawFams && rawFams.length !== undefined) {
        for (var i = 0; i < rawFams.length; i++) {
          if (rawFams[i] && rawFams[i].id) {
            fams.push({
              id: String(rawFams[i].id),
              label: String(rawFams[i].label || rawFams[i].id)
            })
          }
        }
      }
      root.modelFamilies = fams
    }
    onDevicesLoaded: function(devices) {
      root.noteInfoError("devices", "")
      root.devices = devices
    }
    onStylesLoaded: function(styles) {
      root.noteInfoError("styles", "")
      root.styles = styles
    }
    onEnginesLoaded: function(list) {
      root.noteInfoError("engines", "")
      var next = ({})
      var info = ({})
      for (var i = 0; i < list.length; i++) {
        var entry = list[i]
        if (entry && entry.name !== undefined) {
          next[String(entry.name)] = entry.compiled === true
          info[String(entry.name)] = entry
        }
      }
      root.engineAvailability = next
      root.engineInfo = info
    }
    onFirstRunLoaded: function(status) { root.firstRun = status }
    onRecommendLoaded: function(info) { root.recommendInfo = info }
    onAdviseLoaded: function(report) {
      var hadHealth = root.adviseReport !== null
      root.adviseReport = report
      if (root.keys.length > 0) {
        root.sections = computeSections(root.keys, root.schema && root.schema.replacements !== undefined)
        if (!hadHealth && report !== null && root.pendingSection === root.healthSectionName
            && root.sections.indexOf(root.healthSectionName) !== -1) {
          root.activeSection = root.healthSectionName
          root.pendingSection = ""
        } else if (report === null && root.pendingSection === root.healthSectionName) {
          root.pendingSection = ""
          if (root.sections.indexOf(root.activeSection) === -1)
            root.activeSection = root.sections.length > 0 ? root.sections[0] : ""
        }
      }
    }
    onAdvisePreviewLoaded: function(id, preview) {
      root.advisePreviews = root.withEntry(root.advisePreviews, id, preview)
    }
    onAdviseActionFinished: function(action, ok, message, result) {
      root.adviseBusy = ""
      root.adviseError = ok ? "" : message
      if (ok) {
        if (action.indexOf("apply:") === 0) root.adviseNotice = "Suggestion applied."
        else if (action.indexOf("dismiss:") === 0) root.adviseNotice = "Suggestion dismissed."
        else if (action === "undo") root.adviseNotice = "Restored previous configuration."
        else if (action === "benchmark") root.adviseNotice = "Benchmark completed."
        if (action.indexOf("apply:") === 0 || action === "undo") {
          cli.fetchSchema()
          cli.fetchStatus()
        }
        cli.fetchAdvise()
      }
    }
    onKeyStatusLoaded: function(list) {
      var next = ({})
      for (var i = 0; i < list.length; i++)
        if (list[i] && list[i].id) next[String(list[i].id)] = list[i]
      root.keyTargets = next
    }
    onKeySaved: function(id, ok, message, warning) {
      root.keyErrors = root.withEntry(root.keyErrors, id, ok ? "" : message)
      root.keyNotices = root.withEntry(root.keyNotices, id, ok ? (message + (warning !== "" ? " " + warning : "")) : "")
      root.keyCheckResults = root.withEntry(root.keyCheckResults, id, null)
      // The key status lives in info engines and keys status; read both again.
      cli.fetchEngines()
      cli.fetchKeyStatus()
      cli.fetchSchema()
      cli.fetchStatus()
    }
    onKeyRemoved: function(id, ok, message) {
      root.keyErrors = root.withEntry(root.keyErrors, id, ok ? "" : message)
      root.keyNotices = root.withEntry(root.keyNotices, id, ok ? message : "")
      root.keyCheckResults = root.withEntry(root.keyCheckResults, id, null)
    }
    onKeyChecked: function(id, ok, state, message) {
      root.keyCheckResults = root.withEntry(root.keyCheckResults, id, { ok: ok, state: state, message: message })
    }
    onCloudStatusLoaded: function(status) { root.cloudTrialStatus = status }
    onCloudDeviceIdLoaded: function(info) { root.cloudDeviceInfo = info }
    onCloudTrialFinished: function(ok, data, error) {
      root.cloudTrialError = ok ? "" : error
      if (ok && data && data.restart_required === true) root.noteRestartNeeded()
      if (ok && root.fromFirstRunCloud) {
        root.fromFirstRunCloud = false
        root.showPostCloudNotice = true
      }
    }
    onStatusDetailsLoaded: function(status) { root.liveDictation = status }
    onWriteWarning: function(key, message) {
      root.writeWarnings = root.withEntry(root.writeWarnings, key, message)
      if (key === "dictation.source") root.sourceNotice = message
    }
    onFirstRunFinished: function(ok, message) {
      root.firstRunError = ok ? "" : message
      if (ok) {
        // The model is the local setup now; land on Basics or Local.
        root.activeSection = root.localSectionName
        root.selectedFamily = ""
      }
      cli.fetchFirstRun(root.firstRunLanguage)
      cli.fetchSchema()
      cli.fetchModels()
    }
    onBindingsLoaded: function(lines) { root.applyBindings(lines) }
    onCopyFinished: function(token, ok, message) {
      root.copyToken = token
      root.copyNotice = ok ? "Copied to the clipboard." : message
    }
    onStatusLoaded: function(state, running) {
      root.daemonState = state
      root.daemonRunning = running
      root.statusKnown = true
    }
    onUnitLoaded: function(activeState, pid) {
      root.unitState = activeState
      root.mainPid = pid
      if (root.restartNeeded) {
        if (root.restartBaselinePending) {
          root.restartBaselinePending = false
          root.restartBaselinePid = pid
        } else if (pid !== "" && pid !== root.restartBaselinePid) {
          // Restarted outside the panel: the new process read the new config.
          root.restartNeeded = false
          root.restartError = ""
          accelAfterRestart.restart()
        }
      }
      // The GPU query needs the pid to attribute memory to, so it follows the
      // unit rather than running beside it.
      cli.fetchVram(pid)
    }
    onVramLoaded: function(label, text) {
      root.vramLabel = label
      root.vramText = text
    }
    onAccelLoaded: function(state, backend, evidence) {
      root.accelState = state
      root.accelBackend = backend
      root.accelEvidence = evidence
    }
    onWriteSucceeded: function(key) {
      root.clearError(key)
      // History refreshes its settings and privacy generation without a
      // restart. Do not imply a saved pause needs one, or clear a restart
      // already required by an unrelated setting.
      // Profile writes are judged by the schema comparison, which knows which
      // profile fields the daemon reads live.
      var profileWrite = key.indexOf("profiles.") === 0 && root.profileLiveFields.length > 0
      if (key.indexOf("history.") !== 0 && key.indexOf("dictation.") !== 0 && !profileWrite) root.noteRestartNeeded()
      root.restartError = ""
      cli.fetchSchema()
      if (key === "engine") cli.fetchModels()
      if ((key.indexOf("dictation.") === 0 || key === "engine") && cli.has("setup-first-run")) cli.fetchFirstRun(root.firstRunLanguage)
      // The indicator follows a flip at once, not on the next poll.
      if (key.indexOf("dictation.") === 0) cli.fetchStatus()
      if (key.indexOf("osd.") === 0) cli.fetchOsdStatus()
      cli.fetchAdvise()
      if (key === "osd.frontend" && root.osdFrontendSwitchPending) {
        root.osdFrontendSwitchPending = false
        root.osdStyleNotice = "Styles belong to the Quickshell OSD, so the OSD frontend was also set to auto, which picks Quickshell."
      }
    }
    onWriteFailed: function(key, message) {
      root.recordError(key, message)
      form.revertRow(key)
      if (key === "osd.frontend" && root.osdFrontendSwitchPending) {
        root.osdFrontendSwitchPending = false
        root.osdStyleNotice = "The style was saved, but the OSD frontend could not be set to auto, so it will not show: " + message
      }
      // The control is showing a value the config never took; the schema is
      // the only thing that knows what it actually holds now.
      cli.fetchSchema()
    }
    onDownloadFinished: function(model, ok, message) {
      // A cancellation reports ok=false with no message: the user asked for it,
      // so there is nothing to tell them.
      root.noteDownloadError(cli.downloadEngine, model, ok ? "" : message)
      // Re-read authoritative per-engine status. Short catalog names can be
      // shared by multiple engines; do not optimistically mark all of them.
      // The catalog is what says whether the file is on disk now, so re-read it
      // either way — a cancelled or failed download may still have left a
      // partial state worth reflecting.
      cli.fetchModels()
    }
    onUpgradeLoaded: function(status) { root.upgradeStatus = status }
    onUpgradeFinished: function(offerId, ok, message) {
      // Cancel reports no message, and a cancel or a failure leaves the
      // current model and config as they were, so the offer is retried with
      // the same button.
      root.noteUpgradeError(offerId, ok ? "" : message)
      if (ok) {
        // `--accept` switched the model and restarted the daemon itself.
        root.upgradeSettledAt = Date.now()
        root.restartNeeded = false
        root.restartError = ""
        cli.fetchSchema()
        cli.fetchStatus()
        accelAfterRestart.restart()
      }
      cli.fetchModels()
      cli.fetchUpgrade()
    }
    onDeclineFinished: function(ok, message) {
      if (ok) root.upgradeDeclinedHere = true
      root.upgradeActionError = message
      cli.fetchUpgrade()
    }
    onCleanupFinished: function(ok, message) {
      root.upgradeActionError = message
      cli.fetchModels()
      cli.fetchUpgrade()
    }
    onBinaryCleanupFinished: function(ok, message, result) {
      if (root.adviseBusy === "cleanup-binaries") root.adviseBusy = ""
      root.upgradeActionError = message
      if (!ok && message !== "") root.adviseError = message
      if (ok) {
        root.binaryCleanupResult = result
        root.adviseNotice = "Cleaned up user-writable 1.x artifacts."
      }
      cli.fetchUpgrade()
      cli.fetchAdvise()
    }
    onRestarted: function(ok, message) {
      if (ok) {
        cli.fetchUpgrade()
        root.restartNeeded = false
        root.restartError = ""
        // A restart is the one moment acceleration can change: the daemon has
        // just re-read the config and re-picked a backend. The reading is stale
        // until the new process has got far enough to say so, hence the delay.
        accelAfterRestart.restart()
      } else {
        root.restartError = message
      }
    }
  }

  Timer {
    id: accelAfterRestart
    interval: 2500
    repeat: false
    onTriggered: cli.fetchAccel()
  }

  Timer {
    id: poll
    property int ticks: 0

    interval: 5000
    running: root.opened && root.view === "settings" && !root.degraded
    repeat: true
    onTriggered: {
      cli.fetchStatus()
      cli.fetchUnit()
      poll.ticks++
      // The catalog changes far less often than the daemon's state, so it is
      // re-read on every other tick rather than every one. This is the layer
      // that heals a stale "not downloaded" no matter which earlier step failed
      // to notice, so it must not depend on a download having been observed.
      if (poll.ticks % 2 === 0) cli.fetchModels()
    }
  }

  // ------------------------------------------------------- external edits
  //
  // The shell does not call open() again on a summon that finds the panel
  // already open, so a config change made behind the panel's back used to leave
  // it rendering a schema that no longer existed: switch engines with `voxtype
  // config set engine parakeet` while the panel is up and it kept offering the
  // whisper model list, marked "in use".
  //
  // Watching the file itself covers every writer — the CLI, the TUI, the Edit
  // config button, another shell — and does not care which one it was. Our own
  // writes trip it too, which costs one redundant read the write path was
  // already doing.
  FileView {
    id: configWatcher
    path: root.opened && root.view === "settings" && root.configPath !== "" ? root.configPath : ""
    watchChanges: true
    printErrors: false
    // `voxtype config set` writes atomically, so the path is replaced rather
    // than edited; reload() is what re-arms the watch on the new file.
    onFileChanged: {
      root.configChangedAt = Date.now()
      reload()
      reloadDebounce.restart()
    }
  }

  // A single `config set` can produce more than one change notification, and a
  // TUI save writes the whole file; coalesce them into one refetch.
  Timer {
    id: reloadDebounce
    interval: 400
    repeat: false
    onTriggered: {
      if (!root.opened) return
      cli.fetchSchema()
      cli.fetchModels()
      cli.fetchOsdStatus()
      // applySchema compares the refreshed non-History file-layer settings.
      // A watcher notification alone cannot distinguish a live History save
      // from an external edit that really requires a restart.
    }
  }

  // Two cursors on screen at once would be a lie about where the keys are
  // going, so the row cursor stands down whenever the search box takes over.
  Connections {
    target: sidebar
    function onSearchActiveChanged() {
      if (sidebar.searchActive) form.clearHighlight()
    }
  }

  // ---------------------------------------------------------------- window

  Component {
    id: historyHostFactory
    Item {
      id: historyHost
      required property string configPath
      readonly property alias window: historyWindow
      VoxtypeCli {
        id: historyClient
        manifest: root.manifest
        historyConfigPath: historyHost.configPath
      }
      OmarchyTheme { id: historyTheme }
      HistoryWindow {
        id: historyWindow
        client: historyClient
        theme: historyTheme
        visible: root.opened && root.view === "history" && root.activeHistoryHost === historyHost
        onPasteRequested: root.dismiss()
        onCloseRequested: root.dismiss()
        onPasteFailed: root.requestOpen(JSON.stringify({ view: "history", config: historyHost.configPath }))
        onVisibleChanged: {
          if (!visible && root.opened && root.view === "history" && root.activeHistoryHost === historyHost)
            root.dismiss()
        }
      }
    }
  }

  OmarchyMeetingsHost {
    id: meetings
    bin: cli.bin
    shown: root.opened && root.view === "meetings"
    // Settings open: a meeting start does not take it over.
    panelOpen: root.opened && root.view !== "meetings"
    onOpenRequested: root.requestOpen(JSON.stringify({ view: "meetings" }))
    onCloseRequested: root.dismiss()
    // "Change in Settings" on the agent chip: the Meeting section.
    onSettingsRequested: root.requestOpen(JSON.stringify({ section: "Meeting" }))
  }

  PanelWindow {
    id: window
    visible: root.opened && root.view === "settings"
    anchors { top: true; bottom: true; left: true; right: true }
    color: "transparent"
    exclusionMode: ExclusionMode.Ignore
    WlrLayershell.namespace: "voxtype-settings"
    WlrLayershell.layer: WlrLayer.Overlay
    WlrLayershell.keyboardFocus: WlrKeyboardFocus.Exclusive

    SettingsCard {
      id: settingsCard
      anchors.fill: parent
      cardWidth: Style.space(900)
      cardHeight: Style.space(640)
      keyBlocked: sidebar.searchActive || form.editorActive || root.profileEditors > 0
      onDismissed: root.dismiss()

      // j/k and the arrows drive one cursor down the form; Enter and Space act
      // on the row under it. The card only sees these once the search field has
      // let go of the keyboard (`keyBlocked` above), which Down out of the
      // search box is what does.
      onMoveRequested: function(dx, dy) {
        if (root.degraded) return
        if (dy !== 0) form.moveHighlight(dy)
      }
      onActivateRequested: {
        if (!root.degraded) form.activateHighlight()
      }

      ColumnLayout {
        anchors.fill: parent
        spacing: Style.spacing.panelGap

        HeaderBar {
          Layout.fillWidth: true
          // Above the rows below it so the badge's evidence panel, which hangs
          // below the header, paints over the facts line instead of under it.
          z: 2
          voxtypeVersion: root.voxtypeVersion
          daemonVersionLabel: root.daemonVersionLabel
          daemonVersionDiffers: root.daemonVersionDiffers
          configPath: root.configPath
          restarting: cli.restarting
          restartNeeded: root.restartNeeded
          daemonRunning: root.daemonRunning
          starting: cli.starting
          accelState: root.accelState
          accelBackend: root.accelBackend
          accelEvidence: root.accelEvidence
          onRestartRequested: cli.restartDaemon()
          onStartRequested: cli.startDaemon()
          onTuiRequested: root.dismissThen(function() { cli.openTui() })
          onEditConfigRequested: root.dismissThen(function() {
            cli.openConfigEditor(root.configPath)
          })
          onCloseRequested: root.dismiss()
        }

        // A PanelSeparator binds its own width to its parent, which fights a
        // layout for control of it; inside a ColumnLayout the rule is a plain
        // rectangle instead.
        Rectangle {
          Layout.fillWidth: true
          implicitHeight: 1
          color: Util.alpha(ShellTheme.Color.foreground, 0.12)
        }

        RestartBanner {
          objectName: "restartBanner"
          Layout.fillWidth: true
          active: root.restartNeeded || root.restartError !== ""
          restarting: cli.restarting
          message: root.restartError !== ""
            ? root.restartError
            : "Changes take effect after restart."
          onRestartRequested: cli.restartDaemon()
        }

        PluginCopyBanner {
          Layout.fillWidth: true
          active: root.offerReplaceCopy
          dismissing: cli.dismissingCopy
          onReplaceRequested: root.dismissThen(function() { cli.replacePluginCopy() })
          onNotNowRequested: cli.dismissPluginCopy()
        }

        CliErrorBanner {
          Layout.fillWidth: true
          active: !root.degraded && root.infoErrorText !== ""
          message: root.infoErrorText
        }

        // ------------------------------------------------ degraded state
        //
        // Everything here depends on `config schema --json`, which older
        // voxtype builds do not have. Say so, and offer the two things that
        // fix it.
        Item {
          Layout.fillWidth: true
          Layout.fillHeight: true
          visible: root.degraded

          BorderSurface {
            anchors.centerIn: parent
            width: Math.min(parent.width, Style.space(460))
            implicitHeight: degradedBody.implicitHeight + contentTopInset + contentBottomInset
            height: implicitHeight
            color: Util.alpha(ShellTheme.Color.foreground, 0.04)
            radius: Style.cornerRadius
            borderSpec: Border.flat(Util.alpha(ShellTheme.Color.urgent, 0.45), Math.max(1, Style.normalBorderWidth))
            padding: Style.spacing.panelPadding

            Column {
              id: degradedBody
              objectName: "degradedState"
              anchors.left: parent.left
              anchors.right: parent.right
              anchors.top: parent.top
              anchors.margins: Style.spacing.panelPadding
              spacing: Style.spacing.xxl

              Text {
                objectName: "degradedTitle"
                width: parent.width
                text: root.cliMissing !== ""
                  ? "The Voxtype panel could not run " + root.cliMissing + "."
                  : "This panel requires voxtype 0.8 or newer."
                color: ShellTheme.Color.foreground
                font.family: Style.font.family
                font.pixelSize: Style.font.title
                wrapMode: Text.WrapAnywhere
              }

              Text {
                objectName: "degradedDetail"
                width: parent.width
                text: root.cliMissing === ""
                  ? "It reads every setting from `voxtype config schema --json`, which earlier builds do not provide."
                  : root.cliMissingSource !== ""
                    ? "That path is set in " + root.cliMissingSource + ". Point it at a voxtype binary that exists, or delete the file to use voxtype from PATH."
                    : "Is voxtype installed? Install it, or make sure voxtype is on PATH."
                color: Qt.darker(ShellTheme.Color.foreground, 1.5)
                font.family: Style.font.family
                font.pixelSize: Style.font.bodySmall
                wrapMode: Text.WrapAtWordBoundaryOrAnywhere
              }

              Text {
                width: parent.width
                visible: root.cliMissing === "" && root.schemaError !== ""
                text: root.schemaError
                color: ShellTheme.Color.urgent
                font.family: Style.font.family
                font.pixelSize: Style.font.caption
                wrapMode: Text.WordWrap
              }

              Row {
                spacing: Style.spacing.controlGap

                Button {
                  objectName: "installButton"
                  text: "Install / Update"
                  iconText: "󰇚"
                  bordered: true
                  onClicked: root.dismissThen(function() { cli.runInstaller() })
                }

                Button {
                  text: "Open TUI"
                  iconText: "󰆍"
                  bordered: true
                  onClicked: root.dismissThen(function() { cli.openTui() })
                }
              }
            }
          }
        }

        // ------------------------------------------------ the settings body

        // ------------------------------------------------ first run
        //
        // No local model and no cloud setup: the panel opens on the choice
        // instead of the settings, until one is made or put off.
        FirstRunPage {
          id: firstRunPage
          Layout.fillWidth: true
          Layout.fillHeight: true
          visible: root.showFirstRun
          status: root.firstRun
          recommendInfo: root.recommendInfo
          selectedLanguage: root.firstRunLanguage
          downloading: cli.firstRunDownload
          downloadPct: cli.downloadPct
          downloadFile: cli.downloadFile
          downloadCancelling: cli.downloadCancelling
          otherDownloadBusy: cli.downloading && !cli.firstRunDownload
          errorText: root.firstRunError
          formatBytes: function(n) { return cli.formatBytes(n) }
          engineLabel: function(name) { return root.engineLabel(name) }
          leadingChoice: cli.features.indexOf("cloud-trial") !== -1 ? hostedFirstRunComponent : null
          onLanguageSelected: function(code) {
            root.firstRunLanguage = code
            cli.fetchFirstRun(code)
            cli.fetchRecommend(code)
          }
          onDownloadRequested: {
            root.firstRunError = ""
            var rec = root.firstRun && root.firstRun.recommended ? root.firstRun.recommended : null
            cli.startFirstRunDownload(rec && rec.model ? String(rec.model) : "", root.firstRunLanguage)
          }
          onCancelRequested: cli.cancelDownload()
          onLocalRequested: root.showSetup("local")
          onCloudRequested: root.chooseCloudFirst()
          onLaterRequested: root.firstRunDismissed = true
          onCalibrateRequested: root.dismissThen(function() { cli.runCalibrateInTerminal() })
        }

        RowLayout {
          Layout.fillWidth: true
          Layout.fillHeight: true
          visible: !root.degraded && !root.showFirstRun
          spacing: Style.spacing.panelGap

          SectionSidebar {
            id: sidebar
            Layout.fillHeight: true
            Layout.preferredWidth: Style.space(180)
            sections: root.sections
            activeSection: root.activeSection
            searching: root.searchText.trim() !== ""
            onSectionSelected: function(section) {
              root.pendingSection = ""
              root.activeSection = section
              root.searchText = ""
              sidebar.searchField.text = ""
            }
            onSearchChanged: function(text) { root.searchText = text }
            onDismissRequested: root.dismiss()

            // Down out of the search box is how the keyboard gets from typing
            // to traversing: the field lets go, the card's key catcher takes
            // over, and the cursor lands on the first row.
            onTraverseRequested: {
              root.refocusCard()
              form.moveHighlight(1)
            }
          }

          Rectangle {
            Layout.fillHeight: true
            width: 1
            color: Util.alpha(ShellTheme.Color.foreground, 0.12)
          }

          ColumnLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: Style.spacing.panelGap

            // ------------------------------------------------ Basics page (Option B)
            ScrollView {
              id: basicsScroller
              objectName: "basicsView"
              Layout.fillWidth: true
              Layout.fillHeight: true
              visible: root.setupMode && root.activeSection === root.basicsSectionName && root.searchText.trim() === ""
              clip: true
              ScrollBar.horizontal.policy: ScrollBar.AlwaysOff

              ColumnLayout {
                width: basicsScroller.availableWidth
                spacing: Style.spacing.panelGap

                DictationSwitch {
                  id: dictationSwitch
                  objectName: "dictationSwitch"
                  Layout.fillWidth: true
                  source: root.effectiveDictationSource
                  localLabel: root.engineLabel(root.localSetupEngine)
                  cloudLabel: root.configuredCloudProvider ? root.configuredCloudProvider.label : ""
                  localReady: root.localModelInstalled
                  cloudReady: root.configuredCloudProvider !== null && !!root.configuredCloudProvider.ready
                  busy: cli.writing
                  errorText: root.errors["dictation.source"] || ""
                  onSourceRequested: function(next) { root.flipSource(next) }
                }

                // Row 2: follows the selected side (Model when Local, Provider when Cloud).
                BorderSurface {
                  objectName: "basicsFollowRow"
                  Layout.fillWidth: true
                  implicitHeight: followRow.implicitHeight + contentTopInset + contentBottomInset
                  color: Util.alpha(ShellTheme.Color.foreground, 0.04)
                  radius: Style.cornerRadius
                  borderSpec: Border.flat(Util.alpha(ShellTheme.Color.foreground, 0.10), 1)
                  padding: Style.spacing.rowPaddingX

                  RowLayout {
                    id: followRow
                    anchors.left: parent.left
                    anchors.right: parent.right
                    anchors.top: parent.top
                    anchors.leftMargin: parent.contentLeftInset
                    anchors.rightMargin: parent.contentRightInset
                    anchors.topMargin: parent.contentTopInset
                    spacing: Style.spacing.controlGap

                    ColumnLayout {
                      Layout.fillWidth: true
                      spacing: 2

                      Text {
                        text: root.effectiveDictationSource === "cloud" ? "Provider" : "Model"
                        color: ShellTheme.Color.foreground
                        font.family: Style.font.family
                        font.pixelSize: Style.font.body
                        font.bold: true
                      }

                      Text {
                        objectName: "basicsFollowValue"
                        text: root.effectiveDictationSource === "cloud"
                          ? (root.configuredCloudProvider ? root.configuredCloudProvider.label : "Not set up")
                          : (root.modelValue !== "" ? root.modelValue : root.engineLabel(root.localSetupEngine))
                        color: Qt.darker(ShellTheme.Color.foreground, 1.5)
                        font.family: Style.font.family
                        font.pixelSize: Style.font.caption
                      }
                    }

                    Button {
                      objectName: "basicsFollowAction"
                      text: root.effectiveDictationSource === "cloud"
                        ? (root.configuredCloudProvider ? "Change ›" : "Choose ›")
                        : "Change ›"
                      bordered: true
                      onClicked: root.activeSection = root.effectiveDictationSource === "cloud"
                        ? root.cloudSectionName : root.localSectionName
                    }
                  }
                }

                // Inline problem row on Basics when the selected side cannot dictate.
                BorderSurface {
                  objectName: "basicsProblemCard"
                  visible: (root.effectiveDictationSource === "cloud" && root.configuredCloudProvider !== null && !root.configuredCloudProvider.ready)
                    || (root.effectiveDictationSource === "local" && !root.localModelInstalled)
                  Layout.fillWidth: true
                  implicitHeight: problemCol.implicitHeight + contentTopInset + contentBottomInset
                  color: Util.alpha(ShellTheme.Color.foreground, 0.04)
                  radius: Style.cornerRadius
                  borderSpec: Border.flat(Util.alpha(ShellTheme.Color.foreground, 0.10), 1)
                  padding: Style.spacing.rowPaddingX

                  ColumnLayout {
                    id: problemCol
                    anchors.left: parent.left
                    anchors.right: parent.right
                    anchors.top: parent.top
                    anchors.leftMargin: parent.contentLeftInset
                    anchors.rightMargin: parent.contentRightInset
                    anchors.topMargin: parent.contentTopInset
                    spacing: Style.spacing.sm

                    Text {
                      Layout.fillWidth: true
                      text: root.dictationSource === "cloud" && root.configuredCloudProvider
                        ? (root.configuredCloudProvider.label + " needs an API key")
                        : (root.engineLabel(root.localSetupEngine) + " isn't downloaded")
                      color: ShellTheme.Color.urgent
                      font.family: Style.font.family
                      font.pixelSize: Style.font.bodySmall
                      font.bold: true
                    }

                    KeyField {
                      visible: root.dictationSource === "cloud" && root.configuredCloudProvider !== null
                      Layout.fillWidth: true
                      targetId: root.configuredCloudProvider ? (root.configuredCloudProvider.keyId || root.configuredCloudProvider.id) : ""
                      providerName: root.configuredCloudProvider ? root.configuredCloudProvider.label : ""
                      keyReady: false
                      saving: root.configuredCloudProvider !== null && cli.keySaving === (root.configuredCloudProvider.keyId || root.configuredCloudProvider.id)
                      noticeText: root.configuredCloudProvider ? (root.keyNotices[root.configuredCloudProvider.keyId || root.configuredCloudProvider.id] || "") : ""
                      errorText: root.configuredCloudProvider ? (root.keyErrors[root.configuredCloudProvider.keyId || root.configuredCloudProvider.id] || "") : ""
                      onSaveRequested: function(id, val) {
                        root.keyErrors = root.withEntry(root.keyErrors, id, "")
                        root.keyNotices = root.withEntry(root.keyNotices, id, "")
                        cli.saveKey(id, val)
                      }
                      onEditorFocusChanged: function(active) { root.profileEditors = Math.max(0, root.profileEditors + (active ? 1 : -1)) }
                    }

                    Button {
                      objectName: "basicsDownloadButton"
                      visible: root.dictationSource === "local" && !root.localModelInstalled
                      text: "Download"
                      bordered: true
                      onClicked: root.activeSection = root.localSectionName
                    }
                  }
                }

                BorderSurface {
                  objectName: "basicsHealthCard"
                  visible: root.adviseReport !== null && root.adviseReport.healthy === false
                  Layout.fillWidth: true
                  implicitHeight: basicsHealthRow.implicitHeight + contentTopInset + contentBottomInset
                  color: Util.alpha(ShellTheme.Color.foreground, 0.04)
                  radius: Style.cornerRadius
                  borderSpec: Border.flat(Util.alpha(ShellTheme.Color.foreground, 0.10), 1)
                  padding: Style.spacing.rowPaddingX

                  RowLayout {
                    id: basicsHealthRow
                    anchors.left: parent.left
                    anchors.right: parent.right
                    anchors.top: parent.top
                    anchors.leftMargin: parent.contentLeftInset
                    anchors.rightMargin: parent.contentRightInset
                    anchors.topMargin: parent.contentTopInset
                    spacing: Style.spacing.controlGap

                    ColumnLayout {
                      Layout.fillWidth: true
                      spacing: 2

                      Text {
                        text: "Configuration health"
                        color: ShellTheme.Color.foreground
                        font.family: Style.font.family
                        font.pixelSize: Style.font.body
                        font.bold: true
                      }

                      Text {
                        Layout.fillWidth: true
                        text: {
                          var s = root.adviseReport && root.adviseReport.suggestions ? root.adviseReport.suggestions : []
                          return s.length === 1
                            ? "1 configuration suggestion available"
                            : (s.length + " configuration suggestions available")
                        }
                        color: Qt.darker(ShellTheme.Color.foreground, 1.5)
                        font.family: Style.font.family
                        font.pixelSize: Style.font.caption
                        wrapMode: Text.WordWrap
                      }
                    }

                    Button {
                      objectName: "basicsOpenHealthButton"
                      text: "Review ›"
                      bordered: true
                      onClicked: root.activeSection = root.healthSectionName
                    }
                  }
                }
              }
            }

            // ------------------------------------------------ Local page status line
            BorderSurface {
              id: localPageStatus
              objectName: "localPageStatus"
              Layout.fillWidth: true
              visible: root.setupMode && root.activeSection === root.localSectionName
                && root.dictationSource === "cloud" && !root.fellBack
                && root.searchText.trim() === ""
              implicitHeight: localStatusRow.implicitHeight + contentTopInset + contentBottomInset
              color: Util.alpha(ShellTheme.Color.foreground, 0.04)
              radius: Style.cornerRadius
              borderSpec: Border.flat(Util.alpha(ShellTheme.Color.foreground, 0.10), 1)
              padding: Style.spacing.rowPaddingX

              RowLayout {
                id: localStatusRow
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.top: parent.top
                anchors.leftMargin: parent.contentLeftInset
                anchors.rightMargin: parent.contentRightInset
                anchors.topMargin: parent.contentTopInset
                spacing: Style.spacing.controlGap

                Text {
                  Layout.fillWidth: true
                  text: "Not in use. Dictation uses Cloud"
                    + (root.configuredCloudProvider ? (" (" + root.configuredCloudProvider.label + ")") : "") + "."
                  color: ShellTheme.Color.foreground
                  font.family: Style.font.family
                  font.pixelSize: Style.font.bodySmall
                  wrapMode: Text.WordWrap
                }

                Button {
                  objectName: "dictateWithLocalButton"
                  text: "Dictate with Local"
                  bordered: true
                  enabled: !cli.writing
                  onClicked: root.flipSource("local")
                }
              }
            }

            // ------------------------------------------------ Cloud page (Option B)
            ScrollView {
              id: cloudScroller
              objectName: "cloudView"
              Layout.fillWidth: true
              Layout.fillHeight: true
              visible: root.setupMode && root.activeSection === root.cloudSectionName && root.searchText.trim() === ""
              clip: true
              ScrollBar.horizontal.policy: ScrollBar.AlwaysOff

              ProviderList {
                id: providerList
                objectName: "providerList"
                width: cloudScroller.availableWidth
                providers: root.cloudProviders
                dictationSource: root.dictationSource
                localLabel: root.engineLabel(root.localSetupEngine)
                fellBack: root.fellBack
                fromFirstRun: root.fromFirstRunCloud
                showPostCloudNotice: root.showPostCloudNotice
                recommendedLocalLabel: root.firstRun && root.firstRun.recommended
                  ? root.engineLabel(String(root.firstRun.recommended.engine || "")) : "Parakeet"
                busy: cli.writing
                errorText: root.errors["dictation.cloud_engine"] || root.errors["whisper.remote_provider"] || ""
                errors: root.errors
                choicesFor: function(key) { return root.choicesOf(key) }
                keySaving: cli.keySaving
                keyChecking: cli.keyChecking
                keyNotices: root.keyNotices
                keyErrors: root.keyErrors
                keyCheckResults: root.keyCheckResults
                hostedSlot: cli.features.indexOf("cloud-trial") !== -1 ? hostedCloudComponent : null
                onDictateWithCloudRequested: root.dictateWithCloud()
                onUseRequested: function(provider) { root.useCloudProvider(provider) }
                onSaveKeyRequested: function(id, value) {
                  root.keyErrors = root.withEntry(root.keyErrors, id, "")
                  root.keyNotices = root.withEntry(root.keyNotices, id, "")
                  cli.saveKey(id, value)
                }
                onCheckKeyRequested: function(id) { cli.checkKey(id) }
                onRemoveKeyRequested: function(id) { cli.removeKey(id) }
                onSetRequested: function(key, value) { root.requestSet(key, value) }
                onUnsetRequested: function(key) { cli.unsetKey(key) }
                onDownloadLocalRequested: {
                  root.showPostCloudNotice = false
                  var rec = root.firstRun && root.firstRun.recommended ? root.firstRun.recommended : null
                  cli.startFirstRunDownload(rec && rec.model ? String(rec.model) : "")
                }
                onDismissPostCloudNotice: root.showPostCloudNotice = false
                onEditorFocusChanged: function(active) { root.profileEditors = Math.max(0, root.profileEditors + (active ? 1 : -1)) }
              }
            }

            ScrollView {
              id: profilesScroller
              objectName: "profilesView"
              Layout.fillWidth: true
              Layout.fillHeight: true
              visible: root.profilesSupported && root.activeSection === root.profilesSectionName && root.searchText.trim() === ""
              clip: true
              ScrollBar.horizontal.policy: ScrollBar.AlwaysOff

              ProfilesEditor {
                id: profilesEditor
                width: profilesScroller.availableWidth
                profiles: root.profiles
                engineOptions: root.profileEngineOptions
                newProfileEngine: root.dictationSource === "cloud" ? "local" : "cloud"
                modelOptionsFor: function(value) { return root.profileModelOptions(value) }
                bindings: root.profileBindings
              luaBindings: cli.hyprUsesLua
                errors: root.errors
                warnings: root.writeWarnings
                canRename: cli.has("config-rename-profile")
                busy: cli.writing
                copyNotice: root.copyNotice
                copyNoticeToken: root.copyToken
                onSetRequested: function(key, value) { root.clearError(key); cli.setKey(key, value) }
                onUnsetRequested: function(key) { root.clearError(key); cli.unsetKey(key) }
                onCreateRequested: function(name, engine) { cli.setKey("profiles." + name + ".engine", engine) }
                onRenameRequested: function(from, to) { root.clearError("profiles." + from); cli.renameProfile(from, to) }
                onDeleteRequested: function(name) { root.clearError("profiles." + name); cli.unsetKey("profiles." + name) }
                onCopyRequested: function(text, token) { root.copyNotice = ""; cli.copyText(text, token) }
                onEditorFocusChanged: function(active) { root.profileEditors = Math.max(0, root.profileEditors + (active ? 1 : -1)) }
              }
            }

            ScrollView {
              id: healthScroller
              objectName: "healthView"
              Layout.fillWidth: true
              Layout.fillHeight: true
              visible: root.adviseReport !== null && root.activeSection === root.healthSectionName && root.searchText.trim() === ""
              clip: true
              ScrollBar.horizontal.policy: ScrollBar.AlwaysOff

              HealthPage {
                id: healthPage
                width: healthScroller.availableWidth
                report: root.adviseReport
                legacyArtifacts: root.upgradeStatus && root.upgradeStatus.legacy_artifacts ? root.upgradeStatus.legacy_artifacts : []
                previews: root.advisePreviews
                cleanupResult: root.binaryCleanupResult
                busy: root.adviseBusy
                noticeText: root.adviseNotice
                errorText: root.adviseError
                onRefreshRequested: cli.fetchAdvise()
                onReviewRequested: function(id) {
                  root.adviseError = ""
                  root.adviseNotice = ""
                  root.adviseBusy = "review:" + id
                  cli.reviewSuggestion(id)
                }
                onApplyRequested: function(id) {
                  root.adviseError = ""
                  root.adviseNotice = ""
                  root.adviseBusy = "apply:" + id
                  cli.applySuggestion(id)
                }
                onDismissRequested: function(id, days) {
                  root.adviseError = ""
                  root.adviseNotice = ""
                  root.adviseBusy = "dismiss:" + id
                  cli.dismissSuggestion(id, days)
                }
                onUndoRequested: {
                  root.adviseError = ""
                  root.adviseNotice = ""
                  root.adviseBusy = "undo"
                  cli.undoSuggestion()
                }
                onCleanupBinariesRequested: {
                  root.adviseError = ""
                  root.adviseNotice = ""
                  root.adviseBusy = "cleanup-binaries"
                  cli.cleanupBinaries()
                }
                onBenchmarkRequested: {
                  root.adviseError = ""
                  root.adviseNotice = ""
                  root.adviseBusy = "benchmark"
                  cli.runBenchmark()
                }
                onCalibrateRequested: root.dismissThen(function() { cli.runCalibrateInTerminal() })
              }
            }

            SchemaForm {
              id: form
              Layout.fillWidth: true
              Layout.fillHeight: true
              visible: !profilesScroller.visible && !basicsScroller.visible && !cloudScroller.visible && !healthScroller.visible
              setupMode: root.setupMode
              setupView: "local"
              localEngine: root.localSetupEngine
              cloudKeyEngine: ""
              hiddenKeys: root.setupMode ? root.dictationKeys : []
              cloudCard: null
              keys: root.keys
              engine: root.engine
              localBackend: root.localBackend
              modelFamilies: root.availableFamilies
              selectedFamily: root.effectiveFamily
              selectedFamilyLabel: root.effectiveFamilyLabel
              localEngineRetired: root.localEngineRetired
              allLocalModels: root.allLocalModels
              languageByEngine: root.languageByEngine
              activeSection: root.activeSection
              searchText: root.searchText
              engines: root.engines
              engineChoices: root.engineChoices
              engineAvailability: root.engineAvailability
              engineInfo: root.engineInfo
              modelOptions: root.modelOptions
              deviceOptions: root.deviceOptions
              styleOptions: root.styleOptions
              modelKey: root.modelKey
              modelValue: root.modelValue
              downloadingModel: cli.downloadModel
              downloadingEngine: cli.downloadEngine
              downloadPct: cli.downloadPct
              downloadFile: cli.downloadFile
              downloadCancelling: cli.downloadCancelling
              downloadBusy: cli.downloading
              downloadErrors: root.downloadErrors
              replacements: root.replacements
              errors: root.errors
              engineError: root.engineError
              replacementsError: root.replacementsError
              replacementsSectionName: root.replacementsSectionName
              overlayHost: settingsCard.card

              onFocusReturned: root.refocusCard()

              onSetRequested: function(key, value) { root.requestSet(key, value) }
              onUnsetRequested: function(key) { cli.unsetKey(key) }
              onFamilyChangeRequested: function(familyId) { if (cli.downloading) return; root.selectedFamily = familyId; root.engineError = "" }
              onModelSelectionRequested: function(name, language, engine) { root.selectLocalModel(name, language, engine) }
              onDownloadRequested: function(name, engine) {
                root.startModelDownload(name, engine)
              }
              onCancelDownloadRequested: cli.cancelDownload()
              upgradeStatus: root.upgradeStatus
              legacyArtifacts: root.upgradeStatus && root.upgradeStatus.legacy_artifacts ? root.upgradeStatus.legacy_artifacts : []
              upgradeBusyOfferId: cli.upgradeOfferId
              upgradeBusyProfile: cli.upgradeProfile
              upgradeErrors: root.upgradeErrors
              upgradeDeclining: cli.declining
              upgradeCleaningUp: cli.cleaningUp
              upgradeCleaningUpBinaries: cli.cleaningUpBinaries
              upgradeDeclinedHere: root.upgradeDeclinedHere
              upgradeActionError: root.upgradeActionError
              onUpgradeAcceptRequested: function(offerId) { root.acceptUpgrade(offerId) }
              onUpgradeAcceptProfileRequested: function(profile, offerId) { root.acceptProfileUpgrade(profile, offerId) }
              onUpgradeDeclineRequested: { root.upgradeActionError = ""; cli.declineUpgrade() }
              onUpgradeCleanupRequested: { root.upgradeActionError = ""; cli.cleanupUpgrade() }
              onUpgradeCleanupBinariesRequested: { root.upgradeActionError = ""; cli.cleanupBinaries() }
              onCalibrateRequested: root.dismissThen(function() { cli.runCalibrateInTerminal() })
              osdOfferActive: root.offerQuickshellOsd
              osdConfigured: root.osdStatus ? String(root.osdStatus.configured || "") : ""
              osdSwitching: cli.osdSwitching
              osdRestarting: cli.restarting
              osdDismissing: cli.osdDismissing
              osdOfferError: root.osdOfferError
              onOsdSwitchRequested: root.switchToQuickshellOsd()
              onOsdNotNowRequested: { root.osdOfferError = ""; cli.dismissOsdOffer() }
              secrets: root.secrets
              secretStatus: root.secretStatus
              secretBusyKey: cli.secretBusyKey
              secretBusyAction: cli.secretBusyAction
              secretErrors: root.secretErrors
              secretNotices: root.secretNotices
              secretSaves: root.secretSaves
              onSecretSetRequested: function(spec, value) {
                root.secretErrors = root.withEntry(root.secretErrors, String(spec.key), "")
                root.secretNotices = root.withEntry(root.secretNotices, String(spec.key), "")
                cli.setSecret(spec, value)
              }
              onSecretClearRequested: function(spec) {
                root.secretErrors = root.withEntry(root.secretErrors, String(spec.key), "")
                root.secretNotices = root.withEntry(root.secretNotices, String(spec.key), "")
                cli.clearSecret(spec)
              }
              rowNotes: ({
                "osd.style": root.osdStyleHelp,
                "output.driver_order": "Valid drivers: kwin-type (KDE Wayland), kwtype, portal, wtype, eitype, dotool, ydotool, xdotool, fcitx5, clipboard. Clear to restore default."
              })
              // An empty "Your name" shows the account's full name to type in.
              rowPlaceholders: ({
                "meeting.my_name": root.myNameSuggestion,
                "output.driver_order": "Default (auto)",
                "vocabulary.terms": "e.g. Voxtype, PipeWire, Hyprland",
                "vocabulary.terms_file": "~/.config/voxtype/vocab.json"
              })
              rowNotices: ({ "osd.style": [root.osdStyleNotice, root.osdPreviewNotice]
                .filter(function(n) { return n !== "" }).join(" ") })
              onReplacementSetRequested: function(from, to) { cli.setReplacement(from, to) }
              onReplacementUnsetRequested: function(from) { cli.unsetReplacement(from) }
            }
          }
        }

        Rectangle {
          Layout.fillWidth: true
          implicitHeight: 1
          visible: !root.degraded
          color: Util.alpha(ShellTheme.Color.foreground, 0.12)
        }

        RuntimeFacts {
          objectName: "runtimeFacts"
          Layout.fillWidth: true
          visible: !root.degraded
          engine: root.engine
          model: root.activeModelValue
          dictating: root.dictatingText
          dictatingProblem: root.dictatingProblem
          daemonState: root.daemonState
          statusKnown: root.statusKnown
          unitState: root.unitState
          mainPid: root.mainPid
          vramLabel: root.vramLabel
          vramText: root.vramText
        }
      }
    }
  }

  Component {
    id: hostedCloudComponent
    HostedCloudCard {
      cloudStatus: root.cloudTrialStatus
      deviceInfo: root.cloudDeviceInfo
      selected: root.cloudEngine === "voxtype-cloud"
      fromFirstRun: false
      loadingDeviceId: cli.cloudDeviceLoading
      startingTrial: cli.cloudTrialStarting
      busy: cli.writing
      trialError: root.cloudTrialError
      modelValue: root.valueOf("voxtype-cloud.model") || "whisper-large-v3-turbo"
      bridgeValue: root.valueOf("voxtype-cloud.bridge") === "true"
      onRequestDeviceId: {
        root.cloudTrialError = ""
        cli.fetchCloudDeviceId()
      }
      onConfirmStartTrial: function(activate) {
        root.cloudTrialError = ""
        cli.startCloudTrial(activate ? "" : "--no-activate")
      }
      onSelectHostedRequested: {
        root.clearError("dictation.cloud_engine")
        cli.setKey("dictation.cloud_engine", "voxtype-cloud")
      }
      onSetSettingRequested: function(key, val) { root.requestSet(key, val) }
      onRefreshUsageRequested: cli.fetchCloudStatus(true)
    }
  }

  Component {
    id: hostedFirstRunComponent
    HostedCloudCard {
      cloudStatus: root.cloudTrialStatus
      deviceInfo: root.cloudDeviceInfo
      selected: false
      fromFirstRun: true
      loadingDeviceId: cli.cloudDeviceLoading
      startingTrial: cli.cloudTrialStarting
      busy: cli.writing
      trialError: root.cloudTrialError
      onRequestDeviceId: {
        root.cloudTrialError = ""
        cli.fetchCloudDeviceId()
      }
      onConfirmStartTrial: function(_activate) {
        root.cloudTrialError = ""
        root.fromFirstRunCloud = true
        cli.startCloudTrial("")
      }
    }
  }
}
