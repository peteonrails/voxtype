import QtQuick
import Quickshell
import Quickshell.Io

// Every voxtype subprocess the panel needs, in one place. The panel itself
// only ever calls functions here and reacts to signals, so the process
// plumbing (queueing, exit-code mapping, JSON parsing) stays out of the UI.
//
// Binary resolution: an optional `dev.json` next to the plugin's manifest
// may name the binary to drive, so a work-in-progress build can be demoed
// without installing it:
//
//   { "voxtypeBin": "/home/you/voxtype/target/release/voxtype" }
//
// The file is read synchronously when resolving the first command, including
// when the host delivers a queued open immediately after assigning manifest.
// Without the file we run "voxtype" off PATH.
Item {
  id: root

  // Injected down from Panel.qml, which receives it from the shell.
  property var manifest: null

  readonly property string manifestDir: (manifest && manifest.__sourceDir) ? String(manifest.__sourceDir) : ""
  readonly property string devBin: {
    // The host assigns manifest after constructing the asynchronous Loader.
    // Resolve on the first command read, not an onLoaded callback which may
    // run after a queued open() has already fetched the schema from PATH.
    if (devConfig.path === "") return ""
    try {
      var parsed = JSON.parse(devConfig.text())
      if (parsed && typeof parsed.voxtypeBin === "string" && parsed.voxtypeBin.length > 0)
        return parsed.voxtypeBin
    } catch (e) {}
    return ""
  }
  readonly property string bin: devBin !== "" ? devBin : "voxtype"
  // Where the binary came from, so an error about it can say which file to fix.
  readonly property string binSource: devBin !== "" ? devConfig.path : ""

  // Command used for anything that wants a terminal the user can watch.
  readonly property string terminalLauncher: "omarchy-launch-floating-terminal-with-presentation"

  property bool schemaLoading: false
  property bool restarting: false
  readonly property bool writing: writeProc.running

  signal schemaLoaded(var schema)
  signal schemaFailed(string message)
  signal modelsLoaded(var engines)
  signal modelCatalogLoaded(var catalog)
  signal enginesLoaded(var list)
  signal devicesLoaded(var devices)
  signal stylesLoaded(var styles)
  signal statusLoaded(string state, bool running)
  signal unitLoaded(string activeState, string mainPid)
  // state is "unknown" whenever the answer could not be obtained, which is also
  // what a build without `info accel` produces.
  //
  // The evidence arrives already joined into one string rather than as an array.
  // An array has to survive four `var` hops to reach the badge, and an array that
  // has crossed a QML property boundary stops answering to Array.isArray and can
  // lose `length` with it; a string crosses unchanged.
  signal accelLoaded(string state, string backend, string evidence)
  // `text` empty means "we could not find out" — the caller hides the reading
  // rather than printing a number nobody measured.
  signal vramLoaded(string label, string text)
  signal writeSucceeded(string key)
  signal writeFailed(string key, string message)
  signal restarted(bool ok, string message)
  // A voxtype command could not be started at all: the binary is missing or
  // not executable. Every reader that fails this way reports it, so the panel
  // hears about it from whichever call was first.
  signal cliUnavailable(string bin)
  // A list reader ran and exited non-zero. `what` is the subcommand
  // ("engines", "devices", "styles") and `message` its stderr.
  signal infoFailed(string what, string message)

  // ------------------------------------------------------------- helpers

  function quote(value) {
    return "'" + String(value).replace(/'/g, "'\\''") + "'"
  }

  // `config set` takes the literal the TOML wants. Booleans are the only
  // type whose JS stringification would be wrong for the CLI, everything
  // else round-trips.
  function formatValue(value) {
    if (typeof value === "boolean") return value ? "true" : "false"
    return String(value)
  }

  function launchInTerminal(command) {
    Quickshell.execDetached([root.terminalLauncher, command])
  }

  // ------------------------------------------------------------- history

  signal historyReply(string token, bool ok, var value, string message)
  property var historyQueue: []
  property string historyConfigPath: ""

  function historyRequest(token, args) {
    var command = [root.bin]
    if (root.historyConfigPath !== "") command.push("--config", root.historyConfigPath)
    command.push("history", "--json")
    for (var i = 0; i < args.length; ++i) command.push(String(args[i]))
    var queue = root.historyQueue.slice()
    queue.push({token:String(token), command:command})
    root.historyQueue = queue
    root.pumpHistory()
  }

  function meetingRequest(token, id) {
    var command = [root.bin]
    if (root.historyConfigPath !== "") command.push("--config", root.historyConfigPath)
    command.push("meeting", "view", String(id))
    var queue = root.historyQueue.slice()
    queue.push({token:String(token), command:command, meetingLaunch:true})
    root.historyQueue = queue
    root.pumpHistory()
  }

  function pumpHistory() {
    if (historyProc.running || historyProc.startPending || root.historyQueue.length === 0) return
    var request = root.historyQueue[0]
    root.historyQueue = root.historyQueue.slice(1)
    historyProc.token = request.token
    historyProc.meetingLaunch = !!request.meetingLaunch
    historyProc.out = ""
    historyProc.err = ""
    historyProc.launch(request.command)
  }

  CliProcess {
    id: historyProc
    property bool meetingLaunch: false
    property string token: ""
    property string out: ""
    property string err: ""
    stdout: StdioCollector { waitForEnd: true; onStreamFinished: historyProc.out = String(text || "") }
    stderr: StdioCollector { waitForEnd: true; onStreamFinished: historyProc.err = String(text || "").trim() }
    onExited: function(code) {
      if (historyProc.meetingLaunch) {
        root.historyReply(historyProc.token, code === 0, null, historyProc.err || (code === 0 ? "" : "Meeting launch did not complete"))
        Qt.callLater(root.pumpHistory)
        return
      }
      var value = null
      var message = historyProc.err
      try { value = JSON.parse(historyProc.out) }
      catch (e) { message = message || "History command did not return JSON" }
      if (value && value.error) message = String(value.error)
      root.historyReply(historyProc.token, code === 0 && value !== null, value, message)
      Qt.callLater(root.pumpHistory)
    }
    onFailedToStart: {
      root.historyReply(historyProc.token, false, null, "Could not run " + root.bin)
      root.cliUnavailable(root.bin)
      Qt.callLater(root.pumpHistory)
    }
  }

  // ------------------------------------------------------------- schema

  function fetchSchema() {
    if (schemaProc.running) {
      // A summon can land while the previous fetch is still in flight.
      // Queue one re-run rather than dropping the request.
      schemaProc.refetch = true
      return
    }
    root.schemaLoading = true
    schemaProc.refetch = false
    schemaProc.launch([root.bin, "config", "schema", "--json"])
  }

  CliProcess {
    id: schemaProc
    property bool refetch: false
    property string out: ""
    property string err: ""

    stdout: StdioCollector {
      waitForEnd: true
      onStreamFinished: schemaProc.out = String(text || "")
    }
    stderr: StdioCollector {
      waitForEnd: true
      onStreamFinished: schemaProc.err = String(text || "").trim()
    }
    onExited: function(exitCode) {
      if (schemaProc.refetch) {
        schemaProc.refetch = false
        Qt.callLater(root.fetchSchema)
        return
      }
      root.schemaLoading = false
      if (exitCode !== 0) {
        root.schemaFailed(schemaProc.err || ("voxtype config schema exited " + exitCode))
        return
      }
      var parsed = null
      try {
        parsed = JSON.parse(schemaProc.out)
      } catch (e) {
        root.schemaFailed("voxtype config schema did not return JSON")
        return
      }
      if (!parsed || typeof parsed !== "object" || !Array.isArray(parsed.keys)) {
        root.schemaFailed("voxtype config schema returned an unexpected shape")
        return
      }
      root.schemaLoaded(parsed)
    }
    onFailedToStart: {
      schemaProc.refetch = false
      root.schemaLoading = false
      root.cliUnavailable(root.bin)
    }
  }

  // ------------------------------------------------------------- writes
  //
  // Writes are serialized through one Process. A Process ignores a command
  // change while it is running, so overlapping edits (a toggle flipped
  // while a debounced slider write is in flight) have to queue rather than
  // race. Pending entries for the same key collapse onto the newest value:
  // the user's last intent is the one worth writing.

  property var writeQueue: []

  // `cli_features` from `config schema --json`: the newer options this CLI
  // takes. Missing means none, and names are only ever added. The panel sets
  // it from each schema it reads.
  property var features: []
  function has(feature) { return root.features.indexOf(String(feature)) !== -1 }

  // A write that worked but said something worth showing: a profile on
  // Cloud with no cloud engine set up, for one. Only with `--json`.
  signal writeWarning(string key, string message)

  function enqueueWrite(op) {
    var next = []
    for (var i = 0; i < writeQueue.length; i++) {
      // Index 0 is the entry currently running; never rewrite that one.
      if (i > 0 && writeQueue[i].key === op.key) continue
      next.push(writeQueue[i])
    }
    next.push(op)
    writeQueue = next
    pumpWrites()
  }

  function pumpWrites() {
    if (writeProc.running || writeQueue.length === 0) return
    var op = writeQueue[0]
    writeProc.activeKey = op.key
    writeProc.activeJson = op.json === true
    writeProc.activeGroup = String(op.group || "")
    writeProc.err = ""
    writeProc.out = ""
    writeProc.launch(op.args)
  }

  function setKey(key, value, group) {
    var json = root.has("config-set-json")
    var args = [root.bin, "config", "set", String(key), formatValue(value)]
    if (json) args.push("--json")
    enqueueWrite({ key: String(key), args: args, json: json, group: String(group || "") })
  }

  // keepSource: make the model the local setup's without moving
  // `dictation.source` (a CLI with [dictation] takes --keep-source).
  function selectModel(engine, model, language, keepSource) {
    var args = [root.bin, "config", "select-model", String(engine), String(model)]
    if (language) args.push("--language", String(language))
    if (keepSource && root.has("select-model-keep-source")) args.push("--keep-source")
    enqueueWrite({ key: "engine", args: args, group: "" })
  }

  function unsetKey(key, group) {
    var json = root.has("config-unset-json")
    var args = [root.bin, "config", "unset", String(key)]
    if (json) args.push("--json")
    enqueueWrite({ key: String(key), args: args, json: json, group: String(group || "") })
  }

  // The key path for one replacement. A spoken form with a dot ("e.g.") is
  // TOML-quoted, or the dot would split it into nested tables. Others stay
  // bare: binaries before quoted keys were parsed would keep the quotes as
  // part of the name, and they rejected dotted entries anyway.
  function replacementKey(from) {
    var spoken = String(from)
    if (spoken.indexOf(".") === -1) return "text.replacements." + spoken
    return "text.replacements.\"" + spoken.replace(/\\/g, "\\\\").replace(/"/g, "\\\"") + "\""
  }

  function setReplacement(from, to) {
    setKey(replacementKey(from), to)
  }

  function unsetReplacement(from) {
    unsetKey(replacementKey(from))
  }

  CliProcess {
    id: writeProc
    property string activeKey: ""
    property bool activeJson: false
    property string activeGroup: ""
    property string err: ""
    property string out: ""

    stdout: StdioCollector {
      waitForEnd: true
      onStreamFinished: writeProc.out = String(text || "")
    }

    stderr: StdioCollector {
      waitForEnd: true
      onStreamFinished: writeProc.err = String(text || "").trim()
    }
    onExited: function(exitCode) {
      var key = writeProc.activeKey
      var group = writeProc.activeGroup
      var message = writeProc.err
      var remaining = root.writeQueue.slice(1)
      if (exitCode !== 0 && group !== "") {
        remaining = remaining.filter(function(op) { return op.group !== group })
      }
      root.writeQueue = remaining
      if (exitCode === 0 && writeProc.activeJson) {
        var warning = ""
        try {
          var answer = JSON.parse(writeProc.out)
          if (answer && answer.warning) warning = String(answer.warning)
        } catch (e) {}
        root.writeWarning(key, warning)
      }
      if (exitCode === 0) root.writeSucceeded(key)
      else if (exitCode === 2) root.writeFailed(key, message || "voxtype rejected that value")
      else root.writeFailed(key, message || "voxtype could not write the config file")
      root.pumpWrites()
    }
    // Every queued write would fail the same way, so drop them all rather than
    // fail them one by one.
    onFailedToStart: {
      var key = writeProc.activeKey
      root.writeQueue = []
      root.writeFailed(key, "Could not run " + root.bin)
      root.cliUnavailable(root.bin)
    }
  }

  // ------------------------------------------------------------- info

  // The catalog is the only thing that knows whether a model is on disk, so a
  // dropped read leaves the UI asserting "not downloaded" about a file that is
  // sitting right there. Dropping the request when the process happened to be
  // busy is exactly how that happened after a download: one fetch, no retry,
  // and the wrong answer stuck until the panel was reopened.
  //
  // So a request that arrives mid-flight is queued rather than discarded, and a
  // read that fails or returns something unparseable is retried once.
  property bool pendingModels: false
  property int modelsRetries: 0

  function fetchModels() {
    if (modelsProc.running) {
      root.pendingModels = true
      return
    }
    root.pendingModels = false
    modelsRetry.stop()
    modelsProc.out = ""
    modelsProc.launch([root.bin, "info", "models", "--json"])
  }

  Timer {
    id: modelsRetry
    interval: 1000
    repeat: false
    onTriggered: root.fetchModels()
  }

  CliProcess {
    id: modelsProc
    property string out: ""
    stdout: StdioCollector {
      waitForEnd: true
      onStreamFinished: modelsProc.out = String(text || "")
    }
    onExited: function(exitCode) {
      var delivered = false
      if (exitCode === 0) {
        try {
          var parsed = JSON.parse(modelsProc.out)
          if (parsed && typeof parsed === "object" && parsed.engines) {
            root.modelsLoaded(parsed.engines)
            root.modelCatalogLoaded(parsed)
            delivered = true
          }
        } catch (e) {
          // A build without `info models --json` leaves the list empty; the
          // schema's own value still renders.
        }
      }

      if (delivered) root.modelsRetries = 0

      // A request that arrived while this one was running takes precedence over
      // any retry: it is the newer question.
      if (root.pendingModels) {
        root.pendingModels = false
        Qt.callLater(root.fetchModels)
        return
      }

      // One retry per failure, so a transient failure heals without turning a
      // permanently broken command into a spin.
      if (!delivered && root.modelsRetries < 1) {
        root.modelsRetries++
        modelsRetry.restart()
      }
    }
    // No retry: a missing binary does not heal in a second.
    onFailedToStart: {
      root.pendingModels = false
      root.cliUnavailable(root.bin)
    }
  }

  // `info engines --json` is the authority on which engines this binary can
  // actually run: [{ name, compiled, active }, ...].
  function fetchEngines() {
    if (enginesProc.running) return
    enginesProc.out = ""
    enginesProc.err = ""
    enginesProc.launch([root.bin, "info", "engines", "--json"])
  }

  CliProcess {
    id: enginesProc
    property string out: ""
    property string err: ""
    stdout: StdioCollector {
      waitForEnd: true
      onStreamFinished: enginesProc.out = String(text || "")
    }
    stderr: StdioCollector {
      waitForEnd: true
      onStreamFinished: enginesProc.err = String(text || "").trim()
    }
    onFailedToStart: root.cliUnavailable(root.bin)
    onExited: function(exitCode) {
      if (exitCode !== 0) {
        root.infoFailed("engines", enginesProc.err || ("voxtype info engines --json exited " + exitCode))
        return
      }
      try {
        var parsed = JSON.parse(enginesProc.out)
        if (Array.isArray(parsed)) root.enginesLoaded(parsed)
      } catch (e) {
        // Without this list the panel dims nothing, and an uncompiled engine
        // is caught by `config set` exiting 2 instead.
      }
    }
  }

  function fetchDevices() {
    if (devicesProc.running) return
    devicesProc.out = ""
    devicesProc.err = ""
    devicesProc.launch([root.bin, "info", "devices", "--json"])
  }

  CliProcess {
    id: devicesProc
    property string out: ""
    property string err: ""
    stdout: StdioCollector {
      waitForEnd: true
      onStreamFinished: devicesProc.out = String(text || "")
    }
    stderr: StdioCollector {
      waitForEnd: true
      onStreamFinished: devicesProc.err = String(text || "").trim()
    }
    onFailedToStart: root.cliUnavailable(root.bin)
    onExited: function(exitCode) {
      if (exitCode !== 0) {
        root.infoFailed("devices", devicesProc.err || ("voxtype info devices --json exited " + exitCode))
        return
      }
      try {
        var parsed = JSON.parse(devicesProc.out)
        if (Array.isArray(parsed)) root.devicesLoaded(parsed)
      } catch (e) {
        // Same as models: an empty list is a survivable answer.
      }
    }
  }

  function fetchStyles() {
    if (stylesProc.running) return
    stylesProc.out = ""
    stylesProc.err = ""
    stylesProc.launch([root.bin, "info", "styles", "--json"])
  }

  CliProcess {
    id: stylesProc
    property string out: ""
    property string err: ""
    stdout: StdioCollector {
      waitForEnd: true
      onStreamFinished: stylesProc.out = String(text || "")
    }
    stderr: StdioCollector {
      waitForEnd: true
      onStreamFinished: stylesProc.err = String(text || "").trim()
    }
    onFailedToStart: root.cliUnavailable(root.bin)
    onExited: function(exitCode) {
      if (exitCode !== 0) {
        root.infoFailed("styles", stylesProc.err || ("voxtype info styles --json exited " + exitCode))
        return
      }
      try {
        var parsed = JSON.parse(stylesProc.out)
        if (Array.isArray(parsed)) root.stylesLoaded(parsed)
      } catch (e) {
        // Same as models: an empty list is a survivable answer.
      }
    }
  }

  // ------------------------------------------------------------- status

  // `--extended` adds the `dictation` object (which setup dictation uses)
  // and the model. A CLI that rejects the flag gets one retry without it and
  // is not asked again.
  property bool statusExtended: true
  // The parsed `status` object, or null when there was none.
  signal statusDetailsLoaded(var status)

  function fetchStatus() {
    if (statusProc.running) return
    statusProc.out = ""
    statusProc.err = ""
    var args = [root.bin, "status", "--format", "json"]
    if (root.statusExtended) args.push("--extended")
    statusProc.launch(args)
  }

  CliProcess {
    id: statusProc
    property string out: ""
    property string err: ""
    onFailedToStart: root.cliUnavailable(root.bin)
    stdout: StdioCollector {
      waitForEnd: true
      onStreamFinished: statusProc.out = String(text || "")
    }
    stderr: StdioCollector {
      waitForEnd: true
      onStreamFinished: statusProc.err = String(text || "")
    }
    onExited: function(exitCode) {
      if (exitCode !== 0 && root.statusExtended && statusProc.err.indexOf("--extended") !== -1) {
        root.statusExtended = false
        Qt.callLater(root.fetchStatus)
        return
      }
      if (exitCode !== 0) {
        root.statusDetailsLoaded(null)
        root.statusLoaded("stopped", false)
        return
      }
      var state = ""
      var parsed = null
      try {
        parsed = JSON.parse(statusProc.out)
        if (parsed && typeof parsed === "object") state = String(parsed["class"] || "")
        else parsed = null
      } catch (e) {
        state = ""
        parsed = null
      }
      if (state === "") state = "stopped"
      root.statusDetailsLoaded(parsed)
      root.statusLoaded(state, state !== "stopped")
    }
  }

  // ------------------------------------------------------------- systemd unit
  //
  // `voxtype status` answers "what is the daemon doing", which is a different
  // question from "is the unit up". A unit in `failed` reports no status at all,
  // and collapsing that into "stopped" hides the one state the user has to act
  // on. `--value` prints the two properties bare, in the order asked for.

  function fetchUnit() {
    if (unitProc.running) return
    unitProc.out = ""
    unitProc.launch(["systemctl", "--user", "show", "voxtype", "-p", "ActiveState", "-p", "MainPID", "--value"])
  }

  CliProcess {
    id: unitProc
    property string out: ""
    onFailedToStart: root.unitLoaded("", "")
    stdout: StdioCollector {
      waitForEnd: true
      onStreamFinished: unitProc.out = String(text || "")
    }
    onExited: function(exitCode) {
      if (exitCode !== 0) {
        root.unitLoaded("", "")
        return
      }
      var lines = unitProc.out.split("\n")
      var state = lines.length > 0 ? lines[0].trim() : ""
      var pid = lines.length > 1 ? lines[1].trim() : ""
      // systemd reports 0 for "no main process", which is not a pid.
      if (pid === "0") pid = ""
      root.unitLoaded(state, pid)
    }
  }

  // ------------------------------------------------------- acceleration
  //
  // Deliberately not on the status poll: this reads the daemon's journal, which
  // is far heavier than asking for its state. It is fetched when the panel opens
  // and again after a restart, which are the two moments the answer can change.
  //
  // Anything that fails — a build with no `info accel` subcommand exits 2 — is
  // reported as "unknown", which the badge renders as nothing.

  function fetchAccel() {
    if (accelProc.running) return
    accelProc.out = ""
    accelProc.launch([root.bin, "info", "accel", "--json"])
  }

  CliProcess {
    id: accelProc
    property string out: ""
    onFailedToStart: {
      root.accelLoaded("unknown", "", "")
      root.cliUnavailable(root.bin)
    }
    stdout: StdioCollector {
      waitForEnd: true
      onStreamFinished: accelProc.out = String(text || "")
    }
    onExited: function(exitCode) {
      if (exitCode !== 0) {
        root.accelLoaded("unknown", "", "")
        return
      }
      var parsed = null
      try {
        parsed = JSON.parse(accelProc.out)
      } catch (e) {
        root.accelLoaded("unknown", "", "")
        return
      }
      if (!parsed || typeof parsed !== "object") {
        root.accelLoaded("unknown", "", "")
        return
      }
      var state = parsed.state === undefined || parsed.state === null
        ? "unknown" : String(parsed.state)
      var backend = parsed.backend === undefined || parsed.backend === null
        ? "" : String(parsed.backend)
      // Flattened here, at the only point where the parsed JSON is still a
      // plain JS value.
      var lines = []
      var raw = parsed.evidence
      if (raw && raw.length !== undefined) {
        for (var i = 0; i < raw.length; i++) {
          var line = String(raw[i] || "").trim()
          if (line !== "") lines.push(line)
        }
      }
      root.accelLoaded(state, backend, lines.join("\n"))
    }
  }

  // ------------------------------------------------------------- GPU memory
  //
  // Two vendors, two different questions answerable. nvidia-smi reports memory
  // per compute process, so it can be filtered to the daemon's own pid.
  // rocm-smi's per-process accounting is not dependable, so ROCm reports the
  // card total and is labelled as such.
  //
  // Which tool to use is decided by running it, not by whether it is installed:
  // a machine can carry nvidia-smi with no NVIDIA driver behind it, where the
  // binary exists and exits non-zero. Anything that fails or fails to parse
  // ends as an empty reading, and the reading is then not shown at all.

  property string vramPid: ""

  function fetchVram(mainPid) {
    if (nvidiaProc.running || rocmProc.running) return
    root.vramPid = String(mainPid || "")
    nvidiaProc.out = ""
    nvidiaProc.launch(["nvidia-smi", "--query-compute-apps=pid,used_memory", "--format=csv,noheader"])
  }

  function tryRocm() {
    if (rocmProc.running) return
    rocmProc.out = ""
    rocmProc.launch(["rocm-smi", "--showmeminfo", "vram", "--json"])
  }

  function formatBytes(bytes) {
    var n = Number(bytes)
    if (!isFinite(n) || n < 0) return ""
    var gib = n / (1024 * 1024 * 1024)
    if (gib >= 1) return gib.toFixed(1) + " GiB"
    return Math.round(n / (1024 * 1024)) + " MiB"
  }

  CliProcess {
    id: nvidiaProc
    property string out: ""
    // Not installed at all, which is the usual case on an AMD machine.
    onFailedToStart: root.tryRocm()
    stdout: StdioCollector {
      waitForEnd: true
      onStreamFinished: nvidiaProc.out = String(text || "")
    }
    onExited: function(exitCode) {
      // Missing binary, or present with no driver behind it (exit 9).
      if (exitCode !== 0) {
        root.tryRocm()
        return
      }
      // Without a pid there is nothing to attribute the memory to, and the
      // card total is not what this reading claims to be.
      if (root.vramPid === "") {
        root.vramLoaded("", "")
        return
      }
      // "3094859, 412 MiB" per compute process. The daemon not appearing means
      // it holds no CUDA context, which is a reading, not a failure.
      var lines = nvidiaProc.out.split("\n")
      for (var i = 0; i < lines.length; i++) {
        var parts = lines[i].split(",")
        if (parts.length < 2) continue
        if (parts[0].trim() !== root.vramPid) continue
        root.vramLoaded("VRAM", parts[1].trim())
        return
      }
      root.vramLoaded("VRAM", "none held")
    }
  }

  CliProcess {
    id: rocmProc
    property string out: ""
    onFailedToStart: root.vramLoaded("", "")
    stdout: StdioCollector {
      waitForEnd: true
      onStreamFinished: rocmProc.out = String(text || "")
    }
    onExited: function(exitCode) {
      if (exitCode !== 0) {
        root.vramLoaded("", "")
        return
      }
      // rocm-smi prefixes warnings (low-power state, permissions) before the
      // JSON, so start at the first brace rather than parsing the whole stream.
      var raw = rocmProc.out
      var start = raw.indexOf("{")
      if (start === -1) {
        root.vramLoaded("", "")
        return
      }
      var parsed = null
      try {
        parsed = JSON.parse(raw.substring(start))
      } catch (e) {
        root.vramLoaded("", "")
        return
      }
      if (!parsed || typeof parsed !== "object") {
        root.vramLoaded("", "")
        return
      }
      // An APU reports its iGPU alongside the discrete card. The card with the
      // most memory is the one a model would be loaded onto; summing them would
      // report a number that describes no actual device.
      var bestCard = ""
      var bestTotal = -1
      var bestUsed = -1
      for (var card in parsed) {
        var entry = parsed[card]
        if (!entry || typeof entry !== "object") continue
        var total = Number(entry["VRAM Total Memory (B)"])
        var used = Number(entry["VRAM Total Used Memory (B)"])
        if (!isFinite(total) || !isFinite(used)) continue
        if (total <= bestTotal) continue
        bestCard = String(card)
        bestTotal = total
        bestUsed = used
      }
      if (bestCard === "") {
        root.vramLoaded("", "")
        return
      }
      var usedText = root.formatBytes(bestUsed)
      var totalText = root.formatBytes(bestTotal)
      if (usedText === "" || totalText === "") {
        root.vramLoaded("", "")
        return
      }
      root.vramLoaded("VRAM used (" + bestCard + ")", usedText + " / " + totalText)
    }
  }

  // ------------------------------------------------------------- restart

  // When the last restart this panel started began. A config change that
  // landed before it is one the restarted daemon reads.
  property real restartRequestedAt: 0

  function restartDaemon() {
    if (root.restarting) return
    if (root.writeQueue.length > 0 || root.writing) {
      root.restarted(false, "Wait for pending settings to finish saving before restarting.")
      return
    }
    root.restarting = true
    root.restartRequestedAt = Date.now()
    restartCheck.err = ""
    restartCheck.launch([root.bin, "config", "validate-selection", "--require-idle"])
  }

  CliProcess {
    id: restartCheck
    property string err: ""
    onFailedToStart: {
      root.restarting = false
      root.restarted(false, "Could not run " + root.bin + "; no restart performed.")
      root.cliUnavailable(root.bin)
    }
    stderr: StdioCollector {
      waitForEnd: true
      onStreamFinished: restartCheck.err = String(text || "").trim()
    }
    onExited: function(exitCode) {
      if (exitCode !== 0) {
        root.restarting = false
        root.restarted(false, restartCheck.err || "Engine/model selection is not ready; no restart performed.")
        return
      }
      if (root.writeQueue.length > 0 || root.writing) {
        root.restarting = false
        root.restarted(false, "Settings changed during validation. Finish saving and retry the restart.")
        return
      }
      root.performRestart()
    }
  }

  property bool starting: false
  signal daemonStarted(bool ok, string message)

  function startDaemon() {
    if (root.starting || startProc.running) return
    root.starting = true
    startProc.err = ""
    startProc.launch(["systemctl", "--user", "start", "voxtype"])
  }

  CliProcess {
    id: startProc
    property string err: ""
    onFailedToStart: {
      root.starting = false
      root.daemonStarted(false, "Could not run systemctl to start voxtype.")
    }
    stderr: StdioCollector {
      waitForEnd: true
      onStreamFinished: startProc.err = String(text || "").trim()
    }
    onExited: function(exitCode) {
      root.starting = false
      if (exitCode === 0) {
        root.daemonStarted(true, "")
        root.fetchStatus()
      } else {
        root.daemonStarted(false, startProc.err || ("systemctl start exited " + exitCode))
      }
    }
  }

  function performRestart() {
    restartProc.err = ""
    restartProc.launch(["systemctl", "--user", "restart", "voxtype"])
  }

  CliProcess {
    id: restartProc
    property string err: ""
    onFailedToStart: {
      root.restarting = false
      root.restarted(false, "Could not run systemctl to restart voxtype.")
    }
    stderr: StdioCollector {
      waitForEnd: true
      onStreamFinished: restartProc.err = String(text || "").trim()
    }
    onExited: function(exitCode) {
      root.restarting = false
      root.restarted(exitCode === 0, exitCode === 0 ? "" : (restartProc.err || "systemctl --user restart voxtype failed"))
      if (exitCode === 0) Qt.callLater(root.fetchStatus)
    }
  }

  // ------------------------------------------------------- model downloads
  //
  // Downloads run here, not in the row whose button started one. A section
  // switch, a schema refetch, or a dismissal all rebuild those rows, and a
  // download has to outlive every one of them; this component lives as long as
  // the panel item does, which the manifest's keepLoaded makes "as long as the
  // shell". Dismissing the panel mid-download therefore leaves it running.
  //
  // One at a time: two downloads would race on the same model directory, and
  // there is no second slot in the UI worth building for it.

  property string downloadModel: ""
  property string downloadArgument: ""
  property string downloadEngine: ""
  readonly property bool downloading: downloadModel !== ""

  // A model upgrade's `setup migrate --accept` downloads through this same slot
  // and speaks the same NDJSON, so it shares the progress plumbing, the cancel
  // and the progress-flag fallback. It reports through upgradeFinished instead
  // of downloadFinished: the switch and restart it does afterwards are not a
  // plain download, and its errors belong to the offer, not to a model row.
  property string upgradeOfferId: ""
  property string upgradeProfile: ""
  readonly property bool upgrading: upgradeOfferId !== ""

  // The first-run page's "Download a model" runs `setup first-run
  // --download`, which picks the recommended model itself and makes it the
  // local setup. It shares this slot and its NDJSON progress, and reports
  // through firstRunFinished: like an upgrade's accept, it does more than a
  // plain download.
  property bool firstRunDownload: false
  property string firstRunLanguage: ""
  signal firstRunFinished(bool ok, string message)

  // Negative until the child reports a percentage. A build whose `setup
  // --download` predates --progress-format json prints human-readable lines
  // that parse to nothing, which is what indeterminate means here: the UI shows
  // motion without a number rather than inventing one.
  property real downloadPct: -1
  readonly property bool downloadIndeterminate: downloadPct < 0

  // Progress is reported per file, not per model, so `pct` runs 0→100 once for
  // each file a model is made of. Naming the file in flight is what stops the
  // bar restarting from looking like it went backwards.
  property string downloadFile: ""

  property string downloadError: ""
  property string downloadStderr: ""
  property bool downloadCancelling: false

  // `--progress-format json` is newer than the flag-less form. Rather than
  // require it, the first attempt asks for it and a build that rejects the flag
  // gets one silent retry without it — whose human-readable output parses to
  // nothing, which is what the indeterminate bar is for. That keeps downloads
  // working on installations older than the flag instead of failing on them.
  property bool downloadJsonMode: true

  // ok=false with an empty message is a cancellation: the user already knows.
  signal downloadFinished(string model, bool ok, string message)

  function startDownload(name, argument, engine) {
    if (root.downloading || downloadProc.running) return
    root.upgradeOfferId = ""
    root.upgradeProfile = ""
    root.firstRunDownload = false
    root.firstRunLanguage = ""
    root.downloadModel = String(name)
    root.downloadArgument = argument ? String(argument) : String(name)
    root.downloadEngine = engine ? String(engine) : ""
    root.downloadPct = -1
    root.downloadFile = ""
    root.downloadError = ""
    root.downloadStderr = ""
    root.downloadCancelling = false
    root.downloadJsonMode = true
    root.launchDownload(String(name))
  }

  // `model` is what the offer downloads; it only labels the busy slot. The
  // engine is left empty so no catalog row claims the progress: the banner
  // shows it, and every Download button still goes flat while it runs.
  function startUpgrade(offerId, model) {
    if (root.downloading || downloadProc.running || migrateProc.running) return
    root.firstRunDownload = false
    root.firstRunLanguage = ""
    root.upgradeProfile = ""
    root.upgradeOfferId = String(offerId)
    root.downloadModel = String(model || offerId)
    root.downloadArgument = ""
    root.downloadEngine = ""
    root.downloadPct = -1
    root.downloadFile = ""
    root.downloadError = ""
    root.downloadStderr = ""
    root.downloadCancelling = false
    root.downloadJsonMode = true
    root.launchDownload(root.downloadModel)
  }

  function startProfileUpgrade(profile, offerId, model) {
    if (root.downloading || downloadProc.running || migrateProc.running) return
    root.firstRunDownload = false
    root.firstRunLanguage = ""
    root.upgradeProfile = String(profile)
    root.upgradeOfferId = String(offerId)
    root.downloadModel = String(model || offerId)
    root.downloadArgument = ""
    root.downloadEngine = ""
    root.downloadPct = -1
    root.downloadFile = ""
    root.downloadError = ""
    root.downloadStderr = ""
    root.downloadCancelling = false
    root.downloadJsonMode = true
    root.launchDownload(root.downloadModel)
  }

  // `model` only labels the busy slot: the CLI picks the recommended model.
  function startFirstRunDownload(model, language) {
    if (root.downloading || downloadProc.running) return
    root.upgradeOfferId = ""
    root.upgradeProfile = ""
    root.firstRunDownload = true
    root.firstRunLanguage = language ? String(language) : ""
    root.downloadModel = String(model || "recommended")
    root.downloadArgument = ""
    root.downloadEngine = ""
    root.downloadPct = -1
    root.downloadFile = ""
    root.downloadError = ""
    root.downloadStderr = ""
    root.downloadCancelling = false
    root.downloadJsonMode = true
    root.launchDownload(root.downloadModel)
  }

  function launchDownload(name) {
    var args
    if (root.upgrading) {
      args = [root.bin, "setup", "migrate"]
      if (root.upgradeProfile !== "") {
        args.push("--profile")
        args.push(root.upgradeProfile)
      }
      args.push("--accept", root.upgradeOfferId, "--yes")
    } else if (root.firstRunDownload) {
      args = [root.bin, "setup", "first-run"]
      if (root.firstRunLanguage !== "") {
        args.push("--language", root.firstRunLanguage)
      }
      args.push("--download")
    } else {
      args = [root.bin, "setup", "--download", "--no-post-install", "--model", root.downloadArgument]
    }
    if (root.downloadJsonMode) {
      args.push("--progress-format")
      args.push("json")
    }
    downloadProc.launch(args)
  }

  // Only the specific "this build has never heard of that flag" failure, so a
  // genuine download error is never retried into looking like a success.
  function rejectedProgressFlag(exitCode) {
    return root.downloadJsonMode && exitCode !== 0
      && root.downloadStderr.indexOf("--progress-format") !== -1
  }

  function cancelDownload() {
    if (!downloadProc.running) return
    // Quickshell sends SIGTERM when running goes false, and `running` stays
    // true until the child actually exits — so the cancel is recorded here and
    // read back in onExited, where a non-zero exit would otherwise look like a
    // failure worth reporting.
    root.downloadCancelling = true
    // Not a failed start if the child had not reported in yet.
    downloadProc.startPending = false
    downloadProc.running = false
  }

  function handleDownloadLine(line) {
    var text = String(line || "").trim()
    if (text === "") return
    var parsed = null
    try {
      parsed = JSON.parse(text)
    } catch (e) {
      // Not the NDJSON contract: leave the bar indeterminate.
      return
    }
    if (!parsed || typeof parsed !== "object") return
    var event = String(parsed.event || "")
    if (event === "progress") {
      var pct = Number(parsed.pct)
      if (isFinite(pct)) root.downloadPct = Math.max(0, Math.min(100, pct))
      if (parsed.file !== undefined && parsed.file !== null)
        root.downloadFile = String(parsed.file)
      return
    }
    if (event === "error") {
      root.downloadError = String(parsed.message || "")
      return
    }
    if (event === "done") root.downloadPct = 100
  }

  CliProcess {
    id: downloadProc

    onFailedToStart: {
      var model = root.downloadModel
      var offerId = root.upgradeOfferId
      var firstRun = root.firstRunDownload
      var message = "Could not run " + root.bin
      root.downloadModel = ""
      root.upgradeOfferId = ""
      root.upgradeProfile = ""
      root.firstRunDownload = false
      root.firstRunLanguage = ""
      root.downloadPct = -1
      root.downloadFile = ""
      root.downloadError = ""
      root.downloadStderr = ""
      root.downloadCancelling = false
      if (offerId !== "") root.upgradeFinished(offerId, false, message)
      else if (firstRun) root.firstRunFinished(false, message)
      else root.downloadFinished(model, false, message)
      root.cliUnavailable(root.bin)
    }

    stdout: SplitParser { onRead: function(line) { root.handleDownloadLine(line) } }
    // Kept as the fallback message for a non-zero exit that reported no error
    // event of its own.
    stderr: SplitParser {
      onRead: function(line) {
        var text = String(line || "").trim()
        if (text !== "") root.downloadStderr = text
      }
    }

    onExited: function(exitCode) {
      var model = root.downloadModel
      var cancelled = root.downloadCancelling

      // Retry keeps downloadModel set, so the row stays in its downloading
      // state across the relaunch instead of flickering back to a button.
      if (!cancelled && root.rejectedProgressFlag(exitCode)) {
        root.downloadJsonMode = false
        root.downloadStderr = ""
        root.downloadError = ""
        Qt.callLater(function() { root.launchDownload(model) })
        return
      }

      var message = root.downloadError !== "" ? root.downloadError : root.downloadStderr
      var offerId = root.upgradeOfferId
      var firstRun = root.firstRunDownload

      root.downloadModel = ""
      root.upgradeOfferId = ""
      root.upgradeProfile = ""
      root.firstRunDownload = false
      root.firstRunLanguage = ""
      root.downloadPct = -1
      root.downloadFile = ""
      root.downloadError = ""
      root.downloadStderr = ""
      root.downloadCancelling = false

      if (offerId !== "") {
        // Exit status first: once its download is verified, `--accept`
        // ignores SIGTERM until the switch and restart finish, so a cancel
        // that arrives late can still end in a successful switch.
        if (exitCode === 0) root.upgradeFinished(offerId, true, "")
        else if (cancelled) root.upgradeFinished(offerId, false, "")
        else root.upgradeFinished(offerId, false,
                                  message || ("voxtype setup migrate --accept exited " + exitCode))
        return
      }

      if (firstRun) {
        if (exitCode === 0) root.firstRunFinished(true, "")
        else if (cancelled) root.firstRunFinished(false, "")
        else root.firstRunFinished(false, message || ("voxtype setup first-run --download exited " + exitCode))
        return
      }

      if (cancelled) {
        root.downloadFinished(model, false, "")
        return
      }
      if (exitCode === 0) {
        root.downloadFinished(model, true, "")
        return
      }
      root.downloadFinished(model, false,
                            message || ("voxtype setup --download exited " + exitCode))
    }
  }

  // ------------------------------------------------------- model upgrades
  //
  // `setup migrate --json` is the one place the offers come from; the panel
  // only renders them. A build without the subcommand exits non-zero, which is
  // the same answer as "nothing to offer": the banner stays hidden.

  // ok=false with an empty message is a cancellation, as for downloads.
  signal upgradeFinished(string offerId, bool ok, string message)
  // null when there is nothing to offer or the answer could not be read.
  signal upgradeLoaded(var status)
  signal declineFinished(bool ok, string message)
  signal cleanupFinished(bool ok, string message)
  signal binaryCleanupFinished(bool ok, string message, var result)

  property bool pendingUpgrade: false
  readonly property bool declining: migrateProc.running && migrateProc.action === "decline"
  readonly property bool cleaningUp: migrateProc.running && migrateProc.action === "cleanup"
  readonly property bool cleaningUpBinaries: migrateProc.running && migrateProc.action === "cleanup-binaries"

  function fetchUpgrade() {
    if (upgradeProc.running) {
      root.pendingUpgrade = true
      return
    }
    root.pendingUpgrade = false
    upgradeProc.out = ""
    upgradeProc.launch([root.bin, "setup", "migrate", "--json"])
  }

  CliProcess {
    id: upgradeProc
    property string out: ""
    onFailedToStart: {
      root.pendingUpgrade = false
      root.upgradeLoaded(null)
      root.cliUnavailable(root.bin)
    }
    stdout: StdioCollector {
      waitForEnd: true
      onStreamFinished: upgradeProc.out = String(text || "")
    }
    onExited: function(exitCode) {
      if (root.pendingUpgrade) {
        root.pendingUpgrade = false
        Qt.callLater(root.fetchUpgrade)
        return
      }
      var parsed = null
      if (exitCode === 0) {
        try {
          parsed = JSON.parse(upgradeProc.out)
        } catch (e) {
          parsed = null
        }
      }
      if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) parsed = null
      root.upgradeLoaded(parsed)
    }
  }

  function declineUpgrade() {
    root.runMigrate("decline", [root.bin, "setup", "migrate", "--decline"])
  }

  function cleanupUpgrade() {
    root.runMigrate("cleanup", [root.bin, "setup", "migrate", "--cleanup", "--yes"])
  }

  function cleanupBinaries() {
    root.runMigrate("cleanup-binaries", [root.bin, "setup", "migrate", "--cleanup-binaries", "--yes", "--elevate", "--json"])
  }

  function runMigrate(action, args) {
    if (migrateProc.running || root.downloading) return
    migrateProc.action = action
    migrateProc.out = ""
    migrateProc.err = ""
    migrateProc.launch(args)
  }

  CliProcess {
    id: migrateProc
    property string action: ""
    property string out: ""
    property string err: ""
    onFailedToStart: {
      var message = "Could not run " + root.bin
      if (migrateProc.action === "decline") root.declineFinished(false, message)
      else if (migrateProc.action === "cleanup-binaries") root.binaryCleanupFinished(false, message, null)
      else root.cleanupFinished(false, message)
      root.cliUnavailable(root.bin)
    }
    stdout: StdioCollector {
      waitForEnd: true
      onStreamFinished: migrateProc.out = String(text || "")
    }
    stderr: SplitParser {
      onRead: function(line) {
        var text = String(line || "").trim()
        if (text !== "") migrateProc.err = text
      }
    }
    onExited: function(exitCode) {
      var action = migrateProc.action
      var message = exitCode === 0 ? ""
        : (migrateProc.err || ("voxtype setup migrate --" + action + " exited " + exitCode))
      if (action === "decline") root.declineFinished(exitCode === 0, message)
      else if (action === "cleanup-binaries") {
        var parsed = null
        try { parsed = JSON.parse(migrateProc.out) } catch (e) { parsed = null }
        root.binaryCleanupFinished(exitCode === 0, message, parsed)
      }
      else root.cleanupFinished(exitCode === 0, message)
    }
  }

  // ------------------------------------------------------- plugin link
  //
  // `setup omarchy --status --json` says whether this plugin is the packaged
  // copy, linked into ~/.config/omarchy/plugins, or something the user put
  // there by hand. A build without the subcommand exits non-zero, which reads
  // as "no answer": the panel shows nothing about it.

  // null when the answer could not be read.
  signal pluginLinkLoaded(var status)

  function fetchPluginLink() {
    if (linkProc.running) return
    linkProc.out = ""
    linkProc.launch([root.bin, "setup", "omarchy", "--status", "--json"])
  }

  CliProcess {
    id: linkProc
    property string out: ""
    stdout: StdioCollector {
      waitForEnd: true
      onStreamFinished: linkProc.out = String(text || "")
    }
    onFailedToStart: {
      root.pluginLinkLoaded(null)
      root.cliUnavailable(root.bin)
    }
    onExited: function(exitCode) {
      var parsed = null
      if (exitCode === 0) {
        try {
          parsed = JSON.parse(linkProc.out)
        } catch (e) {
          parsed = null
        }
      }
      if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) parsed = null
      root.pluginLinkLoaded(parsed)
    }
  }

  // "Not now" on the copy banner. `setup omarchy --dismiss-copy` records it so
  // the next status read reports copy_dismissed. Not a terminal launch: it
  // asks nothing and finishes at once.
  signal copyDismissFinished(bool ok, string message)
  readonly property bool dismissingCopy: dismissProc.running

  function dismissPluginCopy() {
    if (dismissProc.running) return
    dismissProc.err = ""
    dismissProc.launch([root.bin, "setup", "omarchy", "--dismiss-copy"])
  }

  CliProcess {
    id: dismissProc
    property string err: ""
    stderr: StdioCollector {
      waitForEnd: true
      onStreamFinished: dismissProc.err = String(text || "").trim()
    }
    onFailedToStart: {
      root.copyDismissFinished(false, "Could not run " + root.bin)
      root.cliUnavailable(root.bin)
    }
    onExited: function(exitCode) {
      root.copyDismissFinished(exitCode === 0, exitCode === 0 ? ""
        : (dismissProc.err || ("voxtype setup omarchy --dismiss-copy exited " + exitCode)))
    }
  }

  // ------------------------------------------------------- OSD frontend
  //
  // `setup osd --status --json` reports which OSD frontend is configured,
  // which one that resolves to, and whether to offer the Quickshell OSD:
  //   {configured, active, reason, quickshell_available, offer, offer_dismissed}
  // A build without `--status` exits non-zero, which reads as "no answer": no
  // offer, and the style picker behaves as it always did.

  // null when the answer could not be read.
  signal osdStatusLoaded(var status)
  // action is "use-auto" or "dismiss-offer".
  signal osdActionFinished(string action, bool ok, string message)

  property bool pendingOsdStatus: false
  readonly property bool osdSwitching: osdActionProc.running && osdActionProc.action === "use-auto"
  readonly property bool osdDismissing: osdActionProc.running && osdActionProc.action === "dismiss-offer"

  // `voxtype meeting my-name --json`: {"my_name", "suggestion"}, the
  // suggestion being the account's full name while my_name is unset. A
  // voxtype without the command loads null; nothing else depends on it.
  signal myNameLoaded(var answer)
  function fetchMyName() {
    if (myNameProc.running) return
    myNameProc.out = ""
    myNameProc.launch([root.bin, "meeting", "my-name", "--json"])
  }

  CliProcess {
    id: myNameProc
    property string out: ""
    stdout: StdioCollector {
      waitForEnd: true
      onStreamFinished: myNameProc.out = String(text || "")
    }
    onFailedToStart: root.myNameLoaded(null)
    onExited: function(exitCode) {
      var parsed = null
      if (exitCode === 0) {
        try { parsed = JSON.parse(myNameProc.out) } catch (e) { parsed = null }
      }
      root.myNameLoaded(parsed && typeof parsed === "object" && !Array.isArray(parsed) ? parsed : null)
    }
  }

  // ------------------------------------------------------------ OSD sample
  // `voxtype osd preview`: a live sample of an OSD style on screen, fed by a
  // synthetic waveform. It never writes the config, so it stays out of the
  // `config set` queue. A CLI without the command gives no probe answer,
  // which the panel reads as "no sample".

  // `osd preview --probe --json`, or null when the CLI cannot answer.
  signal osdPreviewProbeLoaded(var report)
  // A sample that ended on its own with an error (not one we replaced or
  // stopped).
  signal osdPreviewFailed(string message)

  // A sample was started by this panel and may still be on screen.
  property bool previewStarted: false
  property var pendingPreviewArgs: null
  property bool replacingPreview: false

  function probeOsdPreview() {
    if (previewProbeProc.running) return
    previewProbeProc.out = ""
    previewProbeProc.launch([root.bin, "osd", "preview", "--probe", "--json"])
  }

  CliProcess {
    id: previewProbeProc
    property string out: ""
    stdout: StdioCollector {
      waitForEnd: true
      onStreamFinished: previewProbeProc.out = String(text || "")
    }
    onFailedToStart: root.osdPreviewProbeLoaded(null)
    onExited: function(exitCode) {
      var parsed = null
      if (exitCode === 0) {
        try {
          parsed = JSON.parse(previewProbeProc.out)
          if (!parsed || typeof parsed !== "object" || !parsed.frontends) parsed = null
        } catch (e) {
          parsed = null
        }
      }
      root.osdPreviewProbeLoaded(parsed)
    }
  }

  // Show `style` as a Quickshell sample, replacing one already showing.
  function previewOsd(style) {
    var wanted = String(style || "")
    if (wanted === "") return
    root.previewStarted = true
    root.pendingPreviewArgs = [root.bin, "osd", "preview", wanted, "--frontend", "quickshell"]
    if (previewProc.running) {
      // The new preview would replace it anyway; ending ours first keeps
      // its exit from being reported as a failure.
      root.replacingPreview = true
      previewProc.running = false
      return
    }
    root.launchPendingPreview()
  }

  function launchPendingPreview() {
    if (root.pendingPreviewArgs === null) return
    var args = root.pendingPreviewArgs
    root.pendingPreviewArgs = null
    previewProc.err = ""
    previewProc.launch(args)
  }

  // Dismiss this panel's sample. Does nothing when it never started one.
  function stopOsdPreview() {
    if (!root.previewStarted) return
    root.previewStarted = false
    root.pendingPreviewArgs = null
    root.replacingPreview = false
    if (previewProc.running) previewProc.running = false
    // Also catches a sample whose process this panel no longer tracks.
    if (!previewStopProc.running) previewStopProc.launch([root.bin, "osd", "preview", "--stop"])
  }

  CliProcess {
    id: previewProc
    property string err: ""
    stderr: StdioCollector {
      waitForEnd: true
      onStreamFinished: previewProc.err = String(text || "").trim()
    }
    onFailedToStart: root.osdPreviewFailed("Could not run " + root.bin)
    onExited: function(exitCode) {
      if (root.replacingPreview) {
        root.replacingPreview = false
        Qt.callLater(root.launchPendingPreview)
        return
      }
      // Stopped by us, or closed by its own timeout: nothing to say.
      if (!root.previewStarted || exitCode === 0) return
      var lines = previewProc.err.split("\n").filter(function(l) { return l.indexOf("Error:") === 0 })
      root.osdPreviewFailed(lines.length > 0 ? lines[lines.length - 1].substring(6).trim()
        : "The OSD sample exited with status " + exitCode + ".")
    }
  }

  CliProcess { id: previewStopProc }

  function fetchOsdStatus() {
    if (osdStatusProc.running) {
      // The answer in flight may predate a write; ask again once it lands.
      root.pendingOsdStatus = true
      return
    }
    root.pendingOsdStatus = false
    osdStatusProc.out = ""
    osdStatusProc.launch([root.bin, "setup", "osd", "--status", "--json"])
  }

  CliProcess {
    id: osdStatusProc
    property string out: ""
    stdout: StdioCollector {
      waitForEnd: true
      onStreamFinished: osdStatusProc.out = String(text || "")
    }
    onFailedToStart: {
      root.pendingOsdStatus = false
      root.osdStatusLoaded(null)
      root.cliUnavailable(root.bin)
    }
    onExited: function(exitCode) {
      if (root.pendingOsdStatus) {
        root.pendingOsdStatus = false
        Qt.callLater(root.fetchOsdStatus)
        return
      }
      var parsed = null
      if (exitCode === 0) {
        try {
          parsed = JSON.parse(osdStatusProc.out)
        } catch (e) {
          parsed = null
        }
      }
      if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) parsed = null
      root.osdStatusLoaded(parsed)
    }
  }

  // Neither restarts the daemon: Switch follows `--use-auto` with the panel's
  // own restart flow, so its validation and error reporting apply.
  function useAutoOsd() {
    root.runOsdAction("use-auto")
  }

  function dismissOsdOffer() {
    root.runOsdAction("dismiss-offer")
  }

  function runOsdAction(action) {
    if (osdActionProc.running) return
    osdActionProc.action = action
    osdActionProc.err = ""
    osdActionProc.launch([root.bin, "setup", "osd", "--" + action])
  }

  CliProcess {
    id: osdActionProc
    property string action: ""
    property string err: ""
    stderr: StdioCollector {
      waitForEnd: true
      onStreamFinished: osdActionProc.err = String(text || "").trim()
    }
    onFailedToStart: {
      root.osdActionFinished(osdActionProc.action, false, "Could not run " + root.bin)
      root.cliUnavailable(root.bin)
    }
    onExited: function(exitCode) {
      root.osdActionFinished(osdActionProc.action, exitCode === 0, exitCode === 0 ? ""
        : (osdActionProc.err || ("voxtype setup osd --" + osdActionProc.action + " exited " + exitCode)))
    }
  }

  // ------------------------------------------------------- secrets
  //
  // `config schema --json` lists values that live outside config.toml in a
  // top-level `secrets` array (the calendar's private iCal link), each with
  // the commands that read and change it:
  //   {key, type: "secret", section, label, description, help, set, host,
  //    last_error, set_command, clear_command, status_command}
  // The value is never in the document. set_command takes it on stdin, never
  // in argv, which `ps` shows to every user; set and clear print --json on
  // success and one stderr line that names no secret on failure.

  // A status_command's answer for `key`, or null when it could not be read.
  signal secretStatusLoaded(string key, var status)
  // action is "set" or "clear"; result is the --json answer on success.
  signal secretActionFinished(string key, string action, bool ok, string message, var result)

  readonly property string secretBusyKey: secretActionProc.running ? secretActionProc.key : ""
  readonly property string secretBusyAction: secretActionProc.running ? secretActionProc.action : ""

  // A command from a secret's entry as argv after the binary, or null.
  function secretCommand(spec, field) {
    var raw = spec ? spec[field] : null
    if (!raw || raw.length === undefined || raw.length === 0) return null
    var out = []
    for (var i = 0; i < raw.length; i++) out.push(String(raw[i]))
    return out
  }

  // Status answers are read one secret at a time.
  property var secretStatusQueue: []

  function fetchSecretStatuses(secrets) {
    var queue = []
    for (var i = 0; i < (secrets ? secrets.length : 0); i++) {
      var args = root.secretCommand(secrets[i], "status_command")
      if (args) queue.push({ key: String(secrets[i].key), args: args })
    }
    root.secretStatusQueue = queue
    if (!secretStatusProc.running) root.nextSecretStatus()
  }

  function nextSecretStatus() {
    if (root.secretStatusQueue.length === 0) return
    var job = root.secretStatusQueue[0]
    root.secretStatusQueue = root.secretStatusQueue.slice(1)
    secretStatusProc.key = job.key
    secretStatusProc.out = ""
    secretStatusProc.launch([root.bin].concat(job.args))
  }

  CliProcess {
    id: secretStatusProc
    property string key: ""
    property string out: ""
    stdout: StdioCollector {
      waitForEnd: true
      onStreamFinished: secretStatusProc.out = String(text || "")
    }
    onFailedToStart: {
      root.secretStatusLoaded(secretStatusProc.key, null)
      Qt.callLater(root.nextSecretStatus)
    }
    onExited: function(exitCode) {
      var parsed = null
      if (exitCode === 0) {
        try {
          parsed = JSON.parse(secretStatusProc.out)
        } catch (e) {
          parsed = null
        }
      }
      if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) parsed = null
      root.secretStatusLoaded(secretStatusProc.key, parsed)
      Qt.callLater(root.nextSecretStatus)
    }
  }

  function setSecret(spec, value) {
    var text = String(value || "").trim()
    var args = root.secretCommand(spec, "set_command")
    if (text === "" || !args || secretActionProc.running) return
    secretActionProc.value = text
    root.runSecretAction(spec, "set", args)
  }

  function clearSecret(spec) {
    var args = root.secretCommand(spec, "clear_command")
    if (args) root.runSecretAction(spec, "clear", args)
  }

  function runSecretAction(spec, action, args) {
    if (secretActionProc.running) return
    secretActionProc.key = String(spec.key)
    secretActionProc.action = action
    secretActionProc.out = ""
    secretActionProc.err = ""
    secretActionProc.stdinEnabled = action === "set"
    secretActionProc.launch([root.bin].concat(args))
  }

  CliProcess {
    id: secretActionProc
    property string key: ""
    property string action: ""
    property string out: ""
    property string err: ""
    // The value, held only until it is written to the command's stdin.
    property string value: ""
    stdout: StdioCollector {
      waitForEnd: true
      onStreamFinished: secretActionProc.out = String(text || "")
    }
    stderr: StdioCollector {
      waitForEnd: true
      onStreamFinished: secretActionProc.err = String(text || "").trim()
    }
    onStarted: {
      if (secretActionProc.action !== "set") return
      secretActionProc.write(secretActionProc.value + "\n")
      secretActionProc.value = ""
      secretActionProc.stdinEnabled = false
    }
    onFailedToStart: {
      secretActionProc.value = ""
      root.secretActionFinished(secretActionProc.key, secretActionProc.action, false, "Could not run " + root.bin, null)
      root.cliUnavailable(root.bin)
    }
    onExited: function(exitCode) {
      secretActionProc.value = ""
      var result = null
      if (exitCode === 0) {
        try {
          result = JSON.parse(secretActionProc.out)
        } catch (e) {
          result = null
        }
      }
      var message = ""
      if (exitCode !== 0) {
        var lines = secretActionProc.err.split("\n").filter(function(l) { return l.trim() !== "" })
        message = lines.length > 0 ? lines[lines.length - 1].replace(/^Error:\s*/, "")
          : ("voxtype " + secretActionProc.action + " exited " + exitCode)
      }
      root.secretActionFinished(secretActionProc.key, secretActionProc.action, exitCode === 0, message, result)
    }
  }

  // ------------------------------------------------------------ first run
  //
  // `setup first-run --json` says whether this install can dictate yet: no
  // usable local model and no cloud setup is when the panel opens on the
  // choice page. A CLI without the subcommand exits non-zero, which reads as
  // "nothing to choose": the page never shows.

  signal firstRunLoaded(var status)
  signal recommendLoaded(var info)

  function fetchFirstRun(language) {
    if (firstRunProc.running) return
    firstRunProc.out = ""
    var args = [root.bin, "setup", "first-run"]
    if (language && String(language) !== "") args.push("--language", String(language))
    args.push("--json")
    firstRunProc.launch(args)
  }

  function fetchRecommend(language) {
    if (recommendProc.running) return
    recommendProc.out = ""
    var args = [root.bin, "info", "recommend"]
    if (language && String(language) !== "") args.push("--language", String(language))
    args.push("--json")
    recommendProc.launch(args)
  }

  CliProcess {
    id: recommendProc
    property string out: ""
    stdout: StdioCollector {
      waitForEnd: true
      onStreamFinished: recommendProc.out = String(text || "")
    }
    onExited: function(exitCode) {
      var parsed = null
      if (exitCode === 0) {
        try { parsed = JSON.parse(recommendProc.out) } catch (e) { parsed = null }
      }
      root.recommendLoaded(parsed && typeof parsed === "object" ? parsed : null)
    }
    onFailedToStart: root.recommendLoaded(null)
  }

  // ------------------------------------------------------------ configuration advisor

  signal adviseLoaded(var report)
  signal advisePreviewLoaded(string id, var preview)
  signal adviseActionFinished(string action, bool ok, string message, var result)

  function fetchAdvise() {
    if (adviseProc.running) return
    adviseProc.out = ""
    adviseProc.launch([root.bin, "advise", "--json"])
  }

  CliProcess {
    id: adviseProc
    property string out: ""
    stdout: StdioCollector {
      waitForEnd: true
      onStreamFinished: adviseProc.out = String(text || "")
    }
    onExited: function(exitCode) {
      var parsed = null
      if (exitCode === 0) {
        try { parsed = JSON.parse(adviseProc.out) } catch (e) { parsed = null }
      }
      root.adviseLoaded(parsed && typeof parsed === "object" && parsed.suggestions ? parsed : null)
    }
    onFailedToStart: root.adviseLoaded(null)
  }

  function reviewSuggestion(id) {
    if (adviseActionProc.running) return
    adviseActionProc.action = "review:" + id
    adviseActionProc.suggestionId = String(id)
    adviseActionProc.out = ""
    adviseActionProc.err = ""
    adviseActionProc.launch([root.bin, "advise", "review", String(id), "--json"])
  }

  function applySuggestion(id) {
    if (adviseActionProc.running) return
    adviseActionProc.action = "apply:" + id
    adviseActionProc.suggestionId = String(id)
    adviseActionProc.out = ""
    adviseActionProc.err = ""
    adviseActionProc.launch([root.bin, "advise", "apply", String(id), "--yes", "--json"])
  }

  function dismissSuggestion(id, snoozeDays) {
    if (adviseActionProc.running) return
    adviseActionProc.action = "dismiss:" + id
    adviseActionProc.suggestionId = String(id)
    adviseActionProc.out = ""
    adviseActionProc.err = ""
    var args = [root.bin, "advise", "dismiss", String(id)]
    if (snoozeDays > 0) args.push("--snooze-days", String(snoozeDays))
    args.push("--json")
    adviseActionProc.launch(args)
  }

  function undoSuggestion() {
    if (adviseActionProc.running) return
    adviseActionProc.action = "undo"
    adviseActionProc.suggestionId = ""
    adviseActionProc.out = ""
    adviseActionProc.err = ""
    adviseActionProc.launch([root.bin, "advise", "undo", "--json"])
  }

  function runBenchmark() {
    if (adviseActionProc.running) return
    adviseActionProc.action = "benchmark"
    adviseActionProc.suggestionId = ""
    adviseActionProc.out = ""
    adviseActionProc.err = ""
    adviseActionProc.launch([root.bin, "advise", "benchmark", "--consent", "--json"])
  }

  CliProcess {
    id: adviseActionProc
    property string action: ""
    property string suggestionId: ""
    property string out: ""
    property string err: ""
    stdout: StdioCollector {
      waitForEnd: true
      onStreamFinished: adviseActionProc.out = String(text || "")
    }
    stderr: StdioCollector {
      waitForEnd: true
      onStreamFinished: adviseActionProc.err = String(text || "").trim()
    }
    onFailedToStart: root.adviseActionFinished(adviseActionProc.action, false, "Could not run " + root.bin, null)
    onExited: function(exitCode) {
      var parsed = null
      try { parsed = JSON.parse(adviseActionProc.out) } catch (e) { parsed = null }
      if (adviseActionProc.action.indexOf("review:") === 0) {
        if (exitCode === 0 && parsed) root.advisePreviewLoaded(adviseActionProc.suggestionId, parsed)
        root.adviseActionFinished(adviseActionProc.action, exitCode === 0,
          exitCode === 0 ? "" : (adviseActionProc.err || "Preview failed"), parsed)
        return
      }
      root.adviseActionFinished(adviseActionProc.action, exitCode === 0,
        exitCode === 0 ? "" : (adviseActionProc.err || "Advisor action failed"), parsed)
    }
  }

  CliProcess {
    id: firstRunProc
    property string out: ""
    stdout: StdioCollector {
      waitForEnd: true
      onStreamFinished: firstRunProc.out = String(text || "")
    }
    onExited: function(exitCode) {
      var parsed = null
      if (exitCode === 0) {
        try { parsed = JSON.parse(firstRunProc.out) } catch (e) { parsed = null }
      }
      root.firstRunLoaded(parsed && typeof parsed === "object" ? parsed : null)
    }
    onFailedToStart: root.cliUnavailable(root.bin)
  }

  // ------------------------------------------------------------ profiles
  //
  // Profiles are written through `config set profiles.<name>.<field>` like
  // any other key, so they share the write queue, its errors and its
  // re-read. Delete is an unset of the whole table. Rename has its own
  // subcommand, because a profile holds more than the panel edits
  // (vocabulary, post-processing) and a copy would lose it.

  function renameProfile(from, to) {
    enqueueWrite({ key: "profiles." + String(from),
                   args: [root.bin, "config", "rename-profile", String(from), String(to)] })
  }

  // Which compositor bindings start a recording with a profile. Read-only:
  // the panel never edits the compositor's config, it only says where a
  // profile is bound. Hyprland only, as the panel's host is. Omarchy
  // configures Hyprland in Lua (bindings.lua, `o.bind(...)`); older and
  // hand-made setups use hyprland.conf's `bind = ...`, so both are searched,
  // and backup copies (bindings.lua.bak.*) are not.
  signal bindingsLoaded(var lines)
  // Whether ~/.config/hypr has bindings.lua or hyprland.lua, which decides
  // the syntax of the example binding the panel offers.
  property bool hyprUsesLua: false
  property string hyprConfigDir: {
    var xdg = Quickshell.env("XDG_CONFIG_HOME")
    var base = xdg ? String(xdg) : String(Quickshell.env("HOME") || "") + "/.config"
    return base + "/hypr"
  }

  function fetchBindings() {
    if (!hyprListProc.running) {
      hyprListProc.out = ""
      hyprListProc.launch(["ls", "-1A", root.hyprConfigDir])
    }
    if (bindingsProc.running) return
    bindingsProc.out = ""
    bindingsProc.launch(["grep", "-rsHnE", "--include=*.lua", "--include=*.conf", "--", "--profile[ =]",
                         root.hyprConfigDir])
  }

  CliProcess {
    id: hyprListProc
    property string out: ""
    stdout: StdioCollector {
      waitForEnd: true
      onStreamFinished: hyprListProc.out = String(text || "")
    }
    onExited: function(exitCode) {
      var names = exitCode === 0 ? hyprListProc.out.split("\n") : []
      root.hyprUsesLua = names.indexOf("bindings.lua") !== -1 || names.indexOf("hyprland.lua") !== -1
    }
    onFailedToStart: root.hyprUsesLua = false
  }

  CliProcess {
    id: bindingsProc
    property string out: ""
    stdout: StdioCollector {
      waitForEnd: true
      onStreamFinished: bindingsProc.out = String(text || "")
    }
    // grep exits 1 for no match and 2 for a missing directory: both are "no
    // bindings found".
    onExited: function(exitCode) {
      root.bindingsLoaded(exitCode === 0 ? bindingsProc.out.split("\n") : [])
    }
    onFailedToStart: root.bindingsLoaded([])
  }

  // ------------------------------------------------------------ API keys
  //
  // `voxtype keys` (cli_features `keys-set`) saves a pasted key to
  // ~/.config/voxtype/keys/<id> (0600). The key goes on stdin, never in argv,
  // and is dropped from this object as soon as it is written.

  signal keyStatusLoaded(var list)
  // ok, the CLI's sentence ("Saved the Deepgram key to ..."), and its warning
  // when something set earlier in the order still wins over the file.
  signal keySaved(string id, bool ok, string message, string warning)
  signal keyRemoved(string id, bool ok, string message)
  signal keyChecked(string id, bool ok, string state, string message)
  signal cloudStatusLoaded(var status)
  signal cloudDeviceIdLoaded(var info)
  signal cloudTrialFinished(bool ok, var data, string error)
  readonly property string keySaving: keyProc.running ? keyProc.target : ""
  readonly property string keyChecking: keyCheckProc.running ? keyCheckProc.target : ""
  readonly property bool cloudDeviceLoading: cloudDeviceProc.running
  readonly property bool cloudTrialStarting: cloudTrialProc.running

  function fetchCloudStatus(online) {
    if (!root.has("cloud-trial") || cloudStatusProc.running) return
    cloudStatusProc.out = ""
    var args = [root.bin, "cloud", "status", "--json"]
    if (online) args.splice(3, 0, "--online")
    cloudStatusProc.launch(args)
  }

  CliProcess {
    id: cloudStatusProc
    property string out: ""
    stdout: StdioCollector {
      waitForEnd: true
      onStreamFinished: cloudStatusProc.out = String(text || "").trim()
    }
    onExited: function(exitCode) {
      var parsed = null
      try { parsed = JSON.parse(cloudStatusProc.out) } catch (e) {}
      if (parsed && typeof parsed === "object") root.cloudStatusLoaded(parsed)
    }
  }

  function fetchCloudDeviceId() {
    if (!root.has("cloud-trial") || cloudDeviceProc.running) return
    cloudDeviceProc.out = ""
    cloudDeviceProc.launch([root.bin, "cloud", "device-id", "--json"])
  }

  CliProcess {
    id: cloudDeviceProc
    property string out: ""
    stdout: StdioCollector {
      waitForEnd: true
      onStreamFinished: cloudDeviceProc.out = String(text || "").trim()
    }
    onExited: function(exitCode) {
      var parsed = null
      try { parsed = JSON.parse(cloudDeviceProc.out) } catch (e) {}
      root.cloudDeviceIdLoaded(parsed)
    }
  }

  function startCloudTrial(flag) {
    if (!root.has("cloud-trial") || cloudTrialProc.running) return
    cloudTrialProc.out = ""
    cloudTrialProc.err = ""
    var args = [root.bin, "cloud", "trial", "--yes", "--json"]
    if (flag && String(flag) !== "") args.push(String(flag))
    cloudTrialProc.launch(args)
  }

  CliProcess {
    id: cloudTrialProc
    property string out: ""
    property string err: ""
    stdout: StdioCollector {
      waitForEnd: true
      onStreamFinished: cloudTrialProc.out = String(text || "").trim()
    }
    stderr: StdioCollector {
      waitForEnd: true
      onStreamFinished: cloudTrialProc.err = String(text || "").trim()
    }
    onFailedToStart: {
      root.cloudTrialFinished(false, null, "Could not run " + root.bin)
    }
    onExited: function(exitCode) {
      var parsed = null
      try { parsed = JSON.parse(cloudTrialProc.out) } catch (e) {}
      if (parsed && typeof parsed === "object") {
        if (parsed.ok === true) {
          root.cloudTrialFinished(true, parsed, "")
          root.fetchCloudStatus(false)
          root.fetchSchema()
          root.fetchEngines()
          root.fetchStatus()
          return
        }
        root.cloudTrialFinished(false, parsed, String(parsed.error || "Could not start free tier."))
        return
      }
      root.cloudTrialFinished(false, null, cloudTrialProc.err || ("voxtype cloud trial exited " + exitCode))
    }
  }

  function checkKey(id) {
    if (keyCheckProc.running || keyCheckProc.startPending) return
    keyCheckProc.target = String(id)
    keyCheckProc.out = ""
    keyCheckProc.err = ""
    keyCheckProc.launch([root.bin, "keys", "check", String(id), "--json"])
  }

  CliProcess {
    id: keyCheckProc
    property string target: ""
    property string out: ""
    property string err: ""
    stdout: StdioCollector {
      waitForEnd: true
      onStreamFinished: keyCheckProc.out = String(text || "").trim()
    }
    stderr: StdioCollector {
      waitForEnd: true
      onStreamFinished: keyCheckProc.err = String(text || "").trim()
    }
    onFailedToStart: {
      root.keyChecked(keyCheckProc.target, false, "Check failed", "Could not run " + root.bin)
    }
    onExited: function(exitCode) {
      var parsed = null
      try { parsed = JSON.parse(keyCheckProc.out) } catch (e) {}
      if (parsed && typeof parsed === "object") {
        var ok = !!parsed.ok
        var st = String(parsed.state || (ok ? "Ready" : "Check failed"))
        var msg = String(parsed.message || parsed.error || "")
        root.keyChecked(keyCheckProc.target, ok, st, msg)
        return
      }
      if (exitCode === 0) {
        root.keyChecked(keyCheckProc.target, true, "Ready", keyCheckProc.out || "Key accepted.")
      } else {
        root.keyChecked(keyCheckProc.target, false, "Check failed", keyCheckProc.err || ("voxtype keys check exited " + exitCode))
      }
    }
  }

  function removeKey(id) {
    if (keyRemoveProc.running || keyRemoveProc.startPending) return
    keyRemoveProc.target = String(id)
    keyRemoveProc.out = ""
    keyRemoveProc.err = ""
    keyRemoveProc.launch([root.bin, "keys", "remove", String(id), "--json"])
  }

  CliProcess {
    id: keyRemoveProc
    property string target: ""
    property string out: ""
    property string err: ""
    stdout: StdioCollector {
      waitForEnd: true
      onStreamFinished: keyRemoveProc.out = String(text || "").trim()
    }
    stderr: StdioCollector {
      waitForEnd: true
      onStreamFinished: keyRemoveProc.err = String(text || "").trim()
    }
    onFailedToStart: {
      root.keyRemoved(keyRemoveProc.target, false, "Could not run " + root.bin)
    }
    onExited: function(exitCode) {
      if (exitCode === 0) {
        root.keyRemoved(keyRemoveProc.target, true, "Key removed.")
        root.fetchKeyStatus()
        root.fetchEngines()
        root.fetchSchema()
        root.fetchStatus()
      } else {
        root.keyRemoved(keyRemoveProc.target, false, keyRemoveProc.err || ("voxtype keys remove exited " + exitCode))
      }
    }
  }

  function fetchKeyStatus() {
    if (!root.has("keys-set") || keyStatusProc.running) return
    keyStatusProc.out = ""
    keyStatusProc.launch([root.bin, "keys", "status", "--json"])
  }

  CliProcess {
    id: keyStatusProc
    property string out: ""
    stdout: StdioCollector {
      waitForEnd: true
      onStreamFinished: keyStatusProc.out = String(text || "")
    }
    onExited: function(exitCode) {
      var list = []
      if (exitCode === 0) {
        try {
          var parsed = JSON.parse(keyStatusProc.out)
          if (parsed && parsed.length !== undefined) list = parsed
        } catch (e) {}
      }
      root.keyStatusLoaded(list)
    }
  }

  function saveKey(id, value) {
    if (keyProc.running || keyProc.startPending) return
    keyProc.target = String(id)
    keyProc.value = String(value || "")
    keyProc.out = ""
    keyProc.err = ""
    keyProc.stdinEnabled = true
    keyProc.launch([root.bin, "keys", "set", String(id)])
  }

  CliProcess {
    id: keyProc
    property string target: ""
    // The key, held only until it is written to stdin.
    property string value: ""
    property string out: ""
    property string err: ""
    stdout: StdioCollector {
      waitForEnd: true
      onStreamFinished: keyProc.out = String(text || "").trim()
    }
    stderr: StdioCollector {
      waitForEnd: true
      onStreamFinished: keyProc.err = String(text || "").trim()
    }
    onFailedToStart: {
      keyProc.value = ""
      root.keySaved(keyProc.target, false, "Could not run " + root.bin, "")
    }
    onExited: function(exitCode) {
      keyProc.value = ""
      var lines = keyProc.err.split("\n").filter(function(l) { return l.trim() !== "" })
      if (exitCode === 0) {
        var warning = ""
        for (var i = 0; i < lines.length; i++)
          if (/^warning:/i.test(lines[i])) warning = lines[i].replace(/^warning:\s*/i, "")
        root.keySaved(keyProc.target, true, keyProc.out, warning)
        return
      }
      var message = lines.length > 0 ? lines[lines.length - 1].replace(/^error:\s*/i, "")
        : ("voxtype keys set exited " + exitCode)
      root.keySaved(keyProc.target, false, message, "")
    }
  }

  Connections {
    target: keyProc
    function onStarted() {
      keyProc.write(keyProc.value + "\n")
      keyProc.value = ""
      keyProc.stdinEnabled = false
    }
  }

  // ------------------------------------------------------------ copy
  //
  // Only on a click: the panel never writes the clipboard by itself.
  property string copyCommand: "wl-copy"
  signal copyFinished(string token, bool ok, string message)

  function copyText(text, token) {
    if (copyProc.running || copyProc.startPending) return
    copyProc.text = String(text || "")
    copyProc.token = String(token || "")
    copyProc.err = ""
    copyProc.stdinEnabled = true
    copyProc.launch([root.copyCommand])
  }

  CliProcess {
    id: copyProc
    property string text: ""
    property string token: ""
    property string err: ""
    stderr: StdioCollector {
      waitForEnd: true
      onStreamFinished: copyProc.err = String(text || "").trim()
    }
    onExited: function(code) {
      root.copyFinished(copyProc.token, code === 0,
                        code === 0 ? "" : "Could not copy: " + (copyProc.err || root.copyCommand + " exited " + code))
    }
    onFailedToStart: root.copyFinished(copyProc.token, false,
      "Copying needs " + root.copyCommand + " (the wl-clipboard package), which is not installed.")
  }
  // CliProcess handles `started` itself, so the write hangs off a Connections.
  Connections {
    target: copyProc
    function onStarted() {
      copyProc.write(copyProc.text)
      copyProc.stdinEnabled = false
    }
  }

  // --------------------------------------------- things that want a terminal
  //
  // Every one of these has to be launched *after* the panel is dismissed. The
  // panel is a layer-shell surface on the overlay layer holding exclusive
  // keyboard focus, so a terminal spawned while it is up opens behind it and
  // never gets focus: from the user's side, clicking the button did nothing.
  // Panel.qml owns that ordering (see dismissThen).

  function openTui() {
    launchInTerminal(quote(root.bin) + " configure")
  }

  function runCalibrateInTerminal() {
    launchInTerminal(quote(root.bin) + " setup calibrate")
  }

  // Omarchy's installer is omarchy-install-dictation-voxtype. The older name is
  // kept as a fallback for Omarchy releases that predate it.
  function runInstaller() {
    launchInTerminal("if command -v omarchy-install-dictation-voxtype >/dev/null 2>&1; "
                     + "then omarchy-install-dictation-voxtype; else omarchy-voxtype-install; fi")
  }

  // Swaps a hand-installed copy of this plugin for a link to the packaged one,
  // then restarts the shell so the link is what loads.
  function replacePluginCopy() {
    launchInTerminal(quote(root.bin) + " setup omarchy --replace --yes --restart-shell")
  }

  // Not a terminal launch: omarchy-launch-config-editor picks the user's editor
  // and gives it its own window. argv, not a shell string, so a config path
  // with a space in it stays one argument.
  function openConfigEditor(path) {
    if (!path || String(path) === "") return
    Quickshell.execDetached(["omarchy-launch-config-editor", String(path)])
  }

  // ------------------------------------------------------------- dev.json

  FileView {
    id: devConfig
    path: root.manifestDir !== "" ? root.manifestDir + "/dev.json" : ""
    blockLoading: true
    blockAllReads: true
    printErrors: false
  }
}
