// Voxtype engine picker popup for Quickshell.
//
// A floating panel that lists every transcription engine voxtype knows
// about, marks the one currently selected in the on-disk config, and
// switches the active engine by shelling out to
// `voxtype config set engine <name>` (added in PR #382). No new daemon
// IPC is introduced.
//
// ## Read path
//
// 1. Available engines & installed models: queried when the panel
//    opens via `voxtype info engines --json` and `voxtype info models
//    --json`. Only active 2.0 engines (plus any retired 1.x ONNX engine
//    only if currently configured) are listed, and compiled status
//    comes from each entry's `compiled` flag. If the CLI probe fails,
//    the picker falls back to the active 2.0 engine set (`whisper`,
//    `parakeet`, `cohere`, `gguf`) and lets `voxtype config set engine`
//    reject uncompiled selections.
//
// 2. Currently-active engine: taken from `info engines --json`'s
//    `active` marker (which honors `[dictation]` and `VOXTYPE_ENGINE`),
//    with a line-by-line scan of `~/.config/voxtype/config.toml` as a
//    fast local fallback (`[dictation].local_engine` / root `engine`).
//
// ## Open/close trigger
//
// Mirrors `MeetingControls.qml`: the picker watches a flag file at
// `$XDG_RUNTIME_DIR/voxtype/engine-picker.flag`. Touching the flag
// toggles visibility; the picker removes the flag on read so a
// subsequent `touch` reliably retoggles.
//
//   # Hyprland
//   bind = SUPER, E, exec, touch $XDG_RUNTIME_DIR/voxtype/engine-picker.flag
//
//   # Sway
//   bindsym $mod+e exec touch $XDG_RUNTIME_DIR/voxtype/engine-picker.flag
//
// ## Switching
//
// On Enter or click, the picker spawns
// `voxtype config set engine <name>`. Once the process exits, the
// picker re-reads the config file and inspects the CLI's stderr to
// classify the outcome:
//
//   config now contains <name>            → success
//   stderr matches "not compiled"/"unknown engine" → feature gate failure
//   anything else                         → I/O failure
//
// Quickshell 0.2.1's Process binding doesn't reliably surface the
// child exit code as a QML property across all distro builds, so the
// dispatch leans on the post-mutation config file as the source of
// truth and uses stderr only to render an accurate error message when
// the mutation didn't happen.
//
// On success the panel auto-closes after ~1.5 s so the user reads the
// confirmation before it disappears. The picker does NOT restart the
// daemon automatically; restart is the user's choice and matches the
// behavior of the CLI command.
//
// ## Why this lives outside shell.qml
//
// shell.qml is the OSD composition root and is wired up by the
// maintainer. This file is a self-contained sibling: it exposes a
// PanelWindow at the top of its tree so it can be instantiated either
// as a sibling in ShellRoot or hoisted into another shell config.

import QtQuick
import QtQuick.Layouts
import Quickshell
import Quickshell.Io
import Quickshell.Wayland
import "voxtype-shared" as VT

PanelWindow {
    id: root

    // ----- public API -----

    /// Path or PATH-resolvable name of the voxtype CLI. Mirrors
    /// MeetingControls so a single override flips both widgets.
    property string voxtypeBinary: "voxtype"

    /// Directory containing the daemon's runtime files (the
    /// `engine-picker.flag` toggle). Mirrors the resolution in
    /// `Config::runtime_dir()` so the widget never disagrees with the
    /// daemon about where to look.
    property string runtimeDir: {
        const xdg = Quickshell.env("XDG_RUNTIME_DIR");
        if (xdg && xdg.length > 0) {
            return xdg + "/voxtype";
        }
        const uid = Quickshell.env("UID");
        if (uid && uid.length > 0) {
            return "/run/user/" + uid + "/voxtype";
        }
        return "/run/user/1000/voxtype";
    }

    /// Path to the on-disk config file. Mirrors
    /// `Config::default_path()`: `$XDG_CONFIG_HOME/voxtype/config.toml`
    /// with a `$HOME/.config/voxtype/config.toml` fallback.
    property string configPath: {
        const xdgConfig = Quickshell.env("XDG_CONFIG_HOME");
        if (xdgConfig && xdgConfig.length > 0) {
            return xdgConfig + "/voxtype/config.toml";
        }
        const home = Quickshell.env("HOME");
        if (home && home.length > 0) {
            return home + "/.config/voxtype/config.toml";
        }
        return "/tmp/voxtype-config.toml";
    }

    /// Whether the panel is currently visible. Compositors can flip
    /// this directly as an alternative to the flag-file trigger.
    property bool open: false

    // ----- derived state -----

    /// Currently-selected engine name (the one written to config.toml).
    /// Falls back to "whisper" when the key is absent or unreadable.
    readonly property string activeEngine: _activeEngine

    /// List of engine names the running binary reports as compiled via
    /// `voxtype info engines --json`. Used to distinguish available
    /// engines from uncompiled ones in row styling.
    readonly property var compiledFeatures: _compiledFeatures

    // ----- panel surface -----

    visible: root.open
    color: "transparent"
    anchors { top: true; bottom: true; left: true; right: true }
    exclusionMode: ExclusionMode.Ignore

    WlrLayershell.namespace: "voxtype-engine-picker"
    WlrLayershell.layer: WlrLayer.Top
    WlrLayershell.keyboardFocus: root.open ? WlrKeyboardFocus.Exclusive
                                           : WlrKeyboardFocus.None

    // ----- engine catalog -----

    readonly property var _engineBlurbs: ({
        whisper: "VoxASR · Whisper family",
        parakeet: "VoxASR · Parakeet & Nemotron families",
        cohere: "VoxASR · Cohere family",
        gguf: "VoxASR · Moonshine, Paraformer, Qwen3-ASR & more",
        remote: "Remote HTTP transcription API",
        openai: "OpenAI cloud transcription",
        deepgram: "Deepgram cloud transcription",
        soniox: "Soniox cloud transcription",
        mistral: "Mistral cloud transcription"
    })

    readonly property var _fallbackEngines: [
        { name: "whisper",  label: "Whisper",  blurb: "VoxASR · Whisper family" },
        { name: "parakeet", label: "Parakeet", blurb: "VoxASR · Parakeet & Nemotron families" },
        { name: "cohere",   label: "Cohere",   blurb: "VoxASR · Cohere family" },
        { name: "gguf",     label: "GGUF",     blurb: "VoxASR · Moonshine, Paraformer, Qwen3-ASR & more" }
    ]

    property string _backendLabel: "VoxASR"
    property string _backendDescription: "Native GGUF speech runtime"
    readonly property string backendSummary: _backendDescription.length > 0
        ? (_backendLabel + " (" + _backendDescription + ")") : _backendLabel

    property var _catalogEngines: []
    property var _modelSummaryByEngine: ({})
    property var _familySummaryByEngine: ({})

    readonly property var engines: {
        const base = _catalogEngines.length > 0 ? _catalogEngines : _fallbackEngines;
        return base.map(function(entry) {
            const summary = _modelSummaryByEngine[entry.name] || "";
            const fams = _familySummaryByEngine[entry.name] || "";
            let blurb = entry.blurb;
            if (!entry.retiredOnnx && fams.length > 0 && entry.name === "gguf") {
                blurb = root._backendLabel + " · " + fams;
            }
            if (summary.length > 0) {
                blurb = blurb + " · " + summary;
            }
            return {
                name: entry.name,
                label: entry.label,
                blurb: blurb,
                retiredOnnx: Boolean(entry.retiredOnnx)
            };
        });
    }

    // ----- internal state -----

    property string _activeEngine: "whisper"
    property var _compiledFeatures: []
    property bool _hasEngineProbe: false
    property int _selectedIndex: 0
    // Transient line for switch progress / errors. Cleared after a few
    // seconds or replaced by the next action.
    property string _actionStatus: ""
    // "info" | "ok" | "error" — drives the status line color.
    property string _actionKind: "info"
    // Engine the user just attempted to switch to. Used by exit-code
    // dispatch to compose accurate status messages without races on
    // `_selectedIndex` (the user could have moved the cursor between
    // pressing Enter and the process exit).
    property string _pendingEngine: ""

    // ----- config.toml watcher (read current engine) -----

    FileView {
        id: configFile
        path: root.configPath
        watchChanges: true
        printErrors: false

        onLoaded: {
            const parsed = root._parseEngineFromToml(text() || "");
            if (parsed !== root._activeEngine) {
                root._activeEngine = parsed;
            }
            // Move the selection to the active engine the first time
            // we load (or after a switch). The user can still arrow
            // away before pressing Enter.
            const idx = root._indexOfEngine(parsed);
            if (idx >= 0) {
                root._selectedIndex = idx;
            }
        }

        onLoadFailed: {
            // No config file yet → effective engine is the default
            // (whisper). Keep cursor on Whisper so the empty state is
            // obvious.
            if (root._activeEngine !== "whisper") {
                root._activeEngine = "whisper";
            }
        }

        onFileChanged: reload()
    }

    // ----- engine-picker.flag (toggle visibility) -----

    FileView {
        id: flagFile
        path: root.runtimeDir + "/engine-picker.flag"
        watchChanges: true
        printErrors: false

        onLoaded: {
            root.open = !root.open;
            removeFlagProcess.start();
        }

        onFileChanged: reload()
    }

    Process {
        id: removeFlagProcess
        command: ["rm", "-f", root.runtimeDir + "/engine-picker.flag"]
        running: false

        function start() {
            if (!removeFlagProcess.running) {
                removeFlagProcess.running = true;
            }
        }
    }

    // ----- `voxtype info engines --json` & `info models --json` -----

    Process {
        id: featuresProcess
        command: [root.voxtypeBinary, "info", "engines", "--json"]
        running: false

        property string _buffer: ""

        stdout: SplitParser {
            splitMarker: "\n"
            onRead: function(line) { featuresProcess._buffer += line + "\n"; }
        }

        onRunningChanged: {
            if (!featuresProcess.running) {
                root._parseEnginesJson(featuresProcess._buffer);
                featuresProcess._buffer = "";
            }
        }

        function refresh() {
            if (featuresProcess.running) return;
            featuresProcess._buffer = "";
            featuresProcess.running = true;
        }
    }

    Process {
        id: modelsProcess
        command: [root.voxtypeBinary, "info", "models", "--json"]
        running: false

        property string _buffer: ""

        stdout: SplitParser {
            splitMarker: "\n"
            onRead: function(line) { modelsProcess._buffer += line + "\n"; }
        }

        onRunningChanged: {
            if (!modelsProcess.running) {
                root._parseModelsJson(modelsProcess._buffer);
                modelsProcess._buffer = "";
            }
        }

        function refresh() {
            if (modelsProcess.running) return;
            modelsProcess._buffer = "";
            modelsProcess.running = true;
        }
    }

    // ----- `voxtype config set engine <name>` (switch) -----

    Process {
        id: switchProcess
        // Command is rebuilt on each invocation since the target
        // engine changes; Process.command is read at start time so
        // updating it before flipping `running` is sufficient.
        command: [root.voxtypeBinary, "config", "set", "engine", "whisper"]
        running: false

        // stderr accumulator. The CLI's error messages identify the
        // failure mode by phrase (e.g. "is not compiled into this
        // binary"), which is the authoritative way to distinguish
        // exit code 2 from exit code 1 without depending on a
        // potentially-absent `exitCode` property on Quickshell's
        // Process binding.
        property string _stderrBuffer: ""

        stderr: SplitParser {
            splitMarker: "\n"
            onRead: function(line) {
                switchProcess._stderrBuffer += line + "\n";
            }
        }

        onRunningChanged: {
            if (!switchProcess.running) {
                root._handleSwitchExit(switchProcess._stderrBuffer);
                switchProcess._stderrBuffer = "";
            }
        }
    }

    Timer {
        id: actionStatusTimer
        interval: 3000
        repeat: false
        onTriggered: {
            root._actionStatus = "";
            root._actionKind = "info";
        }
    }

    // Auto-close after a successful switch so the user sees the
    // confirmation briefly before the panel disappears.
    Timer {
        id: autoCloseTimer
        interval: 1500
        repeat: false
        onTriggered: root._close()
    }

    // ----- lifecycle -----

    // Refresh feature list whenever the panel opens. Cheap (one
    // subprocess) and the user's binary could have been swapped
    // between opens via `voxtype-bin` package upgrades.
    onOpenChanged: {
        if (root.open) {
            configFile.reload();
            featuresProcess.refresh();
            modelsProcess.refresh();
            // Reset transient state so a previous "Failed to..." line
            // doesn't carry over into a fresh open.
            root._actionStatus = "";
            root._actionKind = "info";
            autoCloseTimer.stop();
        }
    }

    // ----- helpers -----

    function _indexOfEngine(name) {
        for (let i = 0; i < root.engines.length; ++i) {
            if (root.engines[i].name === name) return i;
        }
        return -1;
    }

    function _parseEngineFromToml(content) {
        if (!content || content.length === 0) return "whisper";
        const lines = content.split("\n");
        let section = "";
        let rootEngine = "";
        let dictationSource = "";
        let localEngine = "";
        let cloudEngine = "";
        for (let i = 0; i < lines.length; ++i) {
            const line = lines[i].replace(/^\s+/, "");
            if (line.length === 0 || line[0] === "#") continue;
            const secMatch = line.match(/^\[([^\]]+)\]/);
            if (secMatch) {
                section = secMatch[1].trim();
                continue;
            }
            const m = line.match(/^([A-Za-z0-9_]+)\s*=\s*["']([^"']+)["']/);
            if (!m) continue;
            if (section === "" && m[1] === "engine") rootEngine = m[2];
            else if (section === "dictation" && m[1] === "source") dictationSource = m[2];
            else if (section === "dictation" && m[1] === "local_engine") localEngine = m[2];
            else if (section === "dictation" && m[1] === "cloud_engine") cloudEngine = m[2];
        }
        if (dictationSource === "cloud" && cloudEngine) return cloudEngine;
        if (dictationSource === "local" && localEngine) return localEngine;
        if (rootEngine) return rootEngine;
        if (localEngine) return localEngine;
        return "whisper";
    }

    function _prettyEngineName(name) {
        if (!name) return "";
        if (name === "gguf") return "GGUF";
        return name.charAt(0).toUpperCase() + name.slice(1);
    }

    function _parseEnginesJson(buf) {
        if (!buf || buf.length === 0) return;
        try {
            const arr = JSON.parse(buf);
            if (!Array.isArray(arr)) return;
            const compiled = [];
            const catalog = [];
            let active = "";
            for (let i = 0; i < arr.length; ++i) {
                const entry = arr[i];
                if (!entry || !entry.name) continue;
                const name = String(entry.name);
                const isActive = Boolean(entry.active);
                const isCompiled = Boolean(entry.compiled);
                const isRetiredOnnx = Boolean(entry.retired_onnx);
                const location = entry.location ? String(entry.location) : "local";
                if (isCompiled) compiled.push(name);
                if (isActive) active = name;
                if (isRetiredOnnx && !isActive) continue;
                if (!isCompiled && !isActive) continue;
                if (location === "cloud" && name !== "remote" && !isActive) continue;
                const label = entry.display_name ? String(entry.display_name) : root._prettyEngineName(name);
                let blurb = root._engineBlurbs[name] || (location === "cloud" ? "Cloud ASR" : (root._backendLabel + " local ASR"));
                if (isRetiredOnnx) blurb = "1.x ONNX retired in 2.0 · migrate via voxtype setup migrate";
                catalog.push({
                    name: name,
                    label: label,
                    blurb: blurb,
                    retiredOnnx: isRetiredOnnx
                });
            }
            root._compiledFeatures = compiled;
            root._hasEngineProbe = true;
            if (catalog.length > 0) root._catalogEngines = catalog;
            if (active.length > 0) {
                root._activeEngine = active;
                const idx = root._indexOfEngine(active);
                if (idx >= 0) root._selectedIndex = idx;
            }
        } catch (e) {
            root._compiledFeatures = [];
            root._hasEngineProbe = false;
        }
    }

    function _parseModelsJson(buf) {
        if (!buf || buf.length === 0) return;
        try {
            const obj = JSON.parse(buf);
            if (obj && obj.local_backend && typeof obj.local_backend === "object") {
                if (obj.local_backend.label) root._backendLabel = String(obj.local_backend.label);
                if (obj.local_backend.description) root._backendDescription = String(obj.local_backend.description);
            }
            const enginesObj = obj && obj.engines;
            if (!enginesObj || typeof enginesObj !== "object") return;
            const summaries = {};
            const familySummaries = {};
            const keys = Object.keys(enginesObj);
            for (let i = 0; i < keys.length; ++i) {
                const eng = keys[i];
                const info = enginesObj[eng];
                const models = info && Array.isArray(info.models) ? info.models : [];
                let installedCount = 0;
                const famLabels = [];
                for (let j = 0; j < models.length; ++j) {
                    const m = models[j];
                    if (!m) continue;
                    if (m.installed) installedCount += 1;
                    if (m.family_label) {
                        const fl = String(m.family_label);
                        if (famLabels.indexOf(fl) === -1) famLabels.push(fl);
                    }
                }
                if (models.length > 0) {
                    summaries[eng] = installedCount + "/" + models.length + " installed";
                }
                if (famLabels.length > 0) {
                    familySummaries[eng] = famLabels.slice(0, 3).join(", ")
                        + (famLabels.length > 3 ? " & more" : "");
                }
            }
            root._modelSummaryByEngine = summaries;
            root._familySummaryByEngine = familySummaries;
        } catch (e) {
        }
    }

    function _engineAvailable(name) {
        if (!root._hasEngineProbe) {
            return true;
        }
        return root._compiledFeatures.indexOf(name) >= 0;
    }

    function _selectEngine(idx) {
        if (idx < 0 || idx >= root.engines.length) return;
        root._selectedIndex = idx;
    }

    function _commit() {
        const idx = root._selectedIndex;
        if (idx < 0 || idx >= root.engines.length) return;
        const name = root.engines[idx].name;
        if (switchProcess.running) return;
        root._pendingEngine = name;
        root._actionKind = "info";
        root._actionStatus = "Switching to " + name + "...";
        actionStatusTimer.stop();
        autoCloseTimer.stop();
        switchProcess.command = [
            root.voxtypeBinary, "config", "set", "engine", name
        ];
        switchProcess.running = true;
    }

    function _handleSwitchExit(stderrText) {
        const name = root._pendingEngine;
        // Force a config-file re-read first; FileView will fire
        // onLoaded synchronously below (Quickshell reads synchronously
        // for local files), updating `_activeEngine` in time for the
        // success check.
        configFile.reload();

        const stderr = (stderrText || "");
        const notCompiled = stderr.indexOf("not compiled") >= 0
                         || stderr.indexOf("unknown engine") >= 0;

        if (root._activeEngine === name) {
            root._actionKind = "ok";
            root._actionStatus = "Switched to " + name + ". Restart voxtype to apply.";
            autoCloseTimer.restart();
        } else if (notCompiled) {
            root._actionKind = "error";
            root._actionStatus = "Engine " + name + " isn't compiled into this binary.";
            actionStatusTimer.restart();
        } else {
            root._actionKind = "error";
            root._actionStatus = "Failed to write config (see voxtype logs).";
            actionStatusTimer.restart();
        }
        root._pendingEngine = "";
    }

    function _close() {
        root.open = false;
        autoCloseTimer.stop();
    }

    // ----- card UI -----

    Rectangle {
        id: card
        width: 420
        // Size to the layout so the card grows with the engine list, the
        // row spacing, and the status line instead of clipping them.
        height: cardLayout.implicitHeight + 2 * VT.Theme.padding
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.verticalCenter: parent.verticalCenter
        radius: VT.Theme.cornerRadius
        color: VT.Theme.bgColor
        border.width: 2
        border.color: VT.Theme.accentColor

        focus: true

        Keys.onEscapePressed: root._close()
        Keys.onUpPressed: function(event) {
            const next = root._selectedIndex > 0
                       ? root._selectedIndex - 1
                       : root.engines.length - 1;
            root._selectEngine(next);
            event.accepted = true;
        }
        Keys.onDownPressed: function(event) {
            const next = (root._selectedIndex + 1) % root.engines.length;
            root._selectEngine(next);
            event.accepted = true;
        }
        Keys.onReturnPressed: function(event) {
            root._commit();
            event.accepted = true;
        }
        Keys.onEnterPressed: function(event) {
            root._commit();
            event.accepted = true;
        }
        Keys.onPressed: function(event) {
            // Number keys 1..9 jump-select then commit.
            if (event.key >= Qt.Key_1 && event.key <= Qt.Key_9) {
                const idx = event.key - Qt.Key_1;
                if (idx < root.engines.length) {
                    root._selectEngine(idx);
                    root._commit();
                    event.accepted = true;
                }
            }
        }

        ColumnLayout {
            id: cardLayout
            anchors.fill: parent
            anchors.margins: VT.Theme.padding
            spacing: 8

            // --- header ---
            RowLayout {
                Layout.fillWidth: true
                spacing: 8

                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: 2

                    Text {
                        Layout.fillWidth: true
                        text: "Local speech models"
                        font.family: "JetBrainsMono Nerd Font"
                        font.bold: true
                        font.pixelSize: 16
                        color: VT.Theme.textColor
                    }

                    Text {
                        objectName: "voxasrBackendHeader"
                        Layout.fillWidth: true
                        text: root.backendSummary
                        font.family: "JetBrainsMono Nerd Font"
                        font.pixelSize: 11
                        color: VT.Theme.idleColor
                    }
                }

                Text {
                    text: "Esc"
                    font.family: "JetBrainsMono Nerd Font"
                    font.pixelSize: 11
                    color: VT.Theme.idleColor
                    opacity: 0.7
                }
            }

            // --- engine rows ---
            Repeater {
                model: root.engines

                EngineRow {
                    Layout.fillWidth: true
                    engineName: modelData.name
                    engineLabel: modelData.label
                    blurb: modelData.blurb
                    // Only keys 1..9 are bound, so rows past the ninth
                    // get no hint rather than a "[10]" that does nothing.
                    shortcut: index < 9 ? (index + 1).toString() : ""
                    isActive: modelData.name === root._activeEngine
                    isSelected: index === root._selectedIndex
                    isAvailable: root._engineAvailable(modelData.name)

                    // Mouse click jumps the keyboard cursor to this
                    // row and commits in one go. Hover is intentionally
                    // not bound to selection so mouse motion across
                    // the panel doesn't fight a user who's
                    // arrow-keying through the list.
                    onClicked: {
                        root._selectEngine(index);
                        root._commit();
                    }
                }
            }

            // --- transient status line ---
            Text {
                Layout.fillWidth: true
                text: root._actionStatus
                visible: root._actionStatus.length > 0
                font.family: "JetBrainsMono Nerd Font"
                font.pixelSize: 11
                color: root._actionKind === "ok"    ? VT.Theme.streamingColor
                     : root._actionKind === "error" ? VT.Theme.recordingColor
                     :                                VT.Theme.textColor
                wrapMode: Text.WordWrap
            }
        }
    }

    // ----- inline component definition: engine row -----
    //
    // Mirrors MeetingControls' inline MeetingButton: defined inline so
    // EnginePicker.qml stays a single file. Lift into voxtype-shared
    // if a third widget ever needs the same row styling.

    component EngineRow: Rectangle {
        id: row
        property string engineName: ""
        property string engineLabel: ""
        property string blurb: ""
        property string shortcut: ""
        property bool isActive: false
        property bool isSelected: false
        property bool isAvailable: true

        signal clicked()

        Layout.preferredHeight: 36
        radius: 6
        color: row.isSelected ? Qt.darker(VT.Theme.accentColor, 1.6)
              : mouse.containsMouse ? Qt.rgba(1, 1, 1, 0.08)
              : Qt.rgba(1, 1, 1, 0.03)
        border.width: row.isSelected ? 1 : 0
        border.color: VT.Theme.accentColor
        opacity: row.isAvailable ? 1.0 : 0.55

        RowLayout {
            anchors.fill: parent
            anchors.leftMargin: 10
            anchors.rightMargin: 10
            spacing: 10

            // Active-engine checkmark; reserves the slot when inactive
            // so the label column stays aligned across all rows.
            Text {
                Layout.preferredWidth: 14
                text: row.isActive ? "✓" : ""
                font.family: "JetBrainsMono Nerd Font"
                font.pixelSize: 14
                font.bold: true
                color: VT.Theme.streamingColor
                horizontalAlignment: Text.AlignHCenter
            }

            Text {
                text: row.engineLabel
                font.family: "JetBrainsMono Nerd Font"
                font.pixelSize: 13
                font.bold: row.isActive
                color: row.isActive ? VT.Theme.accentColor : VT.Theme.textColor
            }

            Text {
                Layout.fillWidth: true
                text: row.blurb
                font.family: "JetBrainsMono Nerd Font"
                font.pixelSize: 11
                color: VT.Theme.idleColor
                elide: Text.ElideRight
            }

            Text {
                visible: row.shortcut.length > 0
                text: "[" + row.shortcut + "]"
                font.family: "JetBrainsMono Nerd Font"
                font.pixelSize: 10
                color: VT.Theme.idleColor
                opacity: 0.7
            }
        }

        MouseArea {
            id: mouse
            anchors.fill: parent
            hoverEnabled: true
            cursorShape: Qt.PointingHandCursor
            onClicked: row.clicked()
        }
    }
}
