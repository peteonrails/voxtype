import QtQuick
import QtQuick.Effects
import QtQuick.Shapes
import Quickshell
import Quickshell.Io

// Edge Glow: an active-window bottom-weighted fluid border glow paired with
// a compact bottom-center recording pill for Voxtype's Quickshell OSD.
//
// Colors follow the active Omarchy theme live (falling back cleanly to the
// built-in semantic palette on other desktops). On Hyprland, the border glow
// tracks the focused window's geometry and corner radius; on other compositors
// the compact recording pill renders on its own.

Item {
    id: root

    property string daemonState: "idle"
    property var audio: null
    property var theme: null
    property var recipe: null
    property var session: null
    property var outcome: null
    property string assetRoot: ""

    readonly property int pillCanvasWidth: 60
    readonly property int pillCanvasHeight: 32
    readonly property int bottomMargin: 40
    readonly property real travelPx: 10

    readonly property bool isLive: daemonState === "recording" || daemonState === "streaming"
    readonly property bool isProcessing: daemonState === "transcribing"
    readonly property bool pillActive: isLive || isProcessing

    property int _themeRev: 0
    property real pillOpacity: 0.0
    property real pillTranslateY: travelPx
    property real glowOpacity: 0.0
    property real glowPhase: 0.0
    property real glowPhase2: 0.0
    property real voiceGlow: 0.0

    // Tracked active Hyprland window geometry (monitor-relative logical px)
    property bool hasWindow: false
    property real winX: 0
    property real winY: 0
    property real winW: 0
    property real winH: 0
    property real winRadius: 0
    property var _hyprEvents: null

    // Compact 8-bar voice wave state
    property var _wave: ({
        mode: "ready",
        latest: [2, 2, 2, 2, 2, 2],
        voiceLevel: -1,
        voiceBass: -1,
        motion: 0,
        previousLoudness: 0,
        start: [2, 2, 2, 2, 2, 2],
        values: [2, 2, 2, 2, 2, 2],
        levels: [0, 0, 0, 0, 0, 0],
        energy: 0,
        sine: 0,
        counterSine: 0,
        changed: null,
        lastFrame: null,
        active: false,
        entered: null,
        expand: 0,
        barsEnter: 0,
        peakRing: [0, 0, 0, 0, 0, 0]
    })

    // Live theme colors
    readonly property color bgColor: { _themeRev; return _color("background", "#1f1f1f"); }
    readonly property color fgColor: { _themeRev; return _color("foreground", "#f2f2f2"); }
    readonly property color accentColor: { _themeRev; return _color("accent", "#66C7FF"); }
    readonly property color recordingColor: { _themeRev; return _color("recording", accentColor); }
    readonly property color transcribingColor: { _themeRev; return _color("transcribing", accentColor); }

    // Derived theme-harmonized glow tones
    readonly property color glowPrimary: isProcessing ? transcribingColor : accentColor
    readonly property color glowHighlight: _mixColor(glowPrimary, fgColor, 0.38)
    readonly property color glowDeep: _mixColor(glowPrimary, isProcessing ? accentColor : recordingColor, 0.45)

    Connections {
        target: root.theme
        ignoreUnknownSignals: true
        function onConfigChanged() {
            root._themeRev++;
            pillCanvas.requestPaint();
        }
    }

    function _color(role, fallback) {
        if (theme && theme.color) return theme.color(role, fallback);
        return fallback;
    }

    function _mixColor(c1, c2, t) {
        const a = Qt.color(c1);
        const b = Qt.color(c2);
        return Qt.rgba(
            a.r + (b.r - a.r) * t,
            a.g + (b.g - a.g) * t,
            a.b + (b.b - a.b) * t,
            1.0
        );
    }

    function _withAlpha(c, alpha) {
        const q = Qt.color(c);
        return Qt.rgba(q.r, q.g, q.b, _clamp(alpha, 0.0, 1.0));
    }

    function _clamp(v, lo, hi) {
        return Math.min(Math.max(v, lo), hi);
    }

    // Perceptual dBFS mapping (-52 dBFS silence -> 0, -6 dBFS loud -> 1)
    function _perceptual(linear) {
        if (!(linear > 0)) return 0.0;
        return _clamp((20 * Math.log10(linear) + 52) / 46, 0.0, 1.0);
    }

    function _refreshWindow() {
        if (!Quickshell.env("HYPRLAND_INSTANCE_SIGNATURE")) return;
        if (!winQuery.running) {
            winQuery.running = true;
        }
    }

    function _applyWindowQuery(raw) {
        try {
            const parts = String(raw || "").split("\n---SPLIT---\n");
            if (parts.length < 3) return;
            const aw = JSON.parse(parts[0] || "{}");
            const mons = JSON.parse(parts[1] || "[]");
            const opt = JSON.parse(parts[2] || "{}");

            if (!aw || !aw.mapped || aw.hidden || !Array.isArray(aw.at) || !Array.isArray(aw.size)) {
                hasWindow = false;
                return;
            }
            const w = Number(aw.size[0]);
            const h = Number(aw.size[1]);
            if (!(w > 0 && h > 0)) {
                hasWindow = false;
                return;
            }

            let monX = 0;
            let monY = 0;
            if (Array.isArray(mons)) {
                for (let i = 0; i < mons.length; i++) {
                    if (mons[i] && (mons[i].id === aw.monitor || mons[i].focused)) {
                        monX = Number(mons[i].x) || 0;
                        monY = Number(mons[i].y) || 0;
                        if (mons[i].id === aw.monitor) break;
                    }
                }
            }

            winX = Number(aw.at[0]) - monX;
            winY = Number(aw.at[1]) - monY;
            winW = w;
            winH = h;
            const r = Number(opt && opt.int);
            winRadius = isFinite(r) && r >= 0 ? r : 0;
            hasWindow = true;
        } catch (e) {
            // Keep last valid geometry on transient IPC parse failure.
        }
    }

    function _initHyprEvents() {
        if (_hyprEvents || !Quickshell.env("HYPRLAND_INSTANCE_SIGNATURE")) return;
        try {
            _hyprEvents = Qt.createQmlObject(
                'import QtQuick; import Quickshell.Hyprland; '
                + 'QtObject { id: tracker; signal geometryChanged(); '
                + 'property Connections events: Connections { target: Hyprland; '
                + 'function onRawEvent(event) { '
                + 'if (!event) return; '
                + 'const n = event.name; '
                + 'if (n === "activewindow" || n === "activewindowv2" || n === "movewindow" '
                + '|| n === "movewindowv2" || n === "fullscreen" || n === "changefloatingmode" '
                + '|| n === "workspace" || n === "workspacev2" || n === "configreloaded") '
                + 'tracker.geometryChanged(); } } }',
                root, "voxtype-edge-glow-window-tracker"
            );
        } catch (e) {
            console.warn("voxtype edge-glow: Hyprland event tracker unavailable:", e);
        }
    }

    Connections {
        target: root._hyprEvents
        enabled: root._hyprEvents !== null && root.pillActive
        function onGeometryChanged() { root._refreshWindow(); }
    }

    Process {
        id: winQuery
        command: [
            "sh", "-c",
            "hyprctl -j activewindow; printf '\\n---SPLIT---\\n'; hyprctl -j monitors; printf '\\n---SPLIT---\\n'; hyprctl -j getoption decoration:rounding"
        ]
        stdout: StdioCollector {
            waitForEnd: true
            onStreamFinished: root._applyWindowQuery(text)
        }
    }

    function _resetWave() {
        const w = _wave;
        w.entered = null;
        w.expand = 0;
        w.barsEnter = 0;
        w.lastFrame = null;
        w.values = [2, 2, 2, 2, 2, 2];
        w.levels = [0, 0, 0, 0, 0, 0];
        w.energy = 0;
        w.start = [2, 2, 2, 2, 2, 2];
        w.changed = null;
        w.sine = 0;
        w.counterSine = 0;
        w.motion = 0;
        w.previousLoudness = 0;
        w.latest = [2, 2, 2, 2, 2, 2];
        w.voiceLevel = -1;
        w.voiceBass = -1;
        w.peakRing = [0, 0, 0, 0, 0, 0];
        voiceGlow = 0.0;
    }

    function _syncMode() {
        const w = _wave;
        if (!pillActive) {
            w.active = false;
            return;
        }
        const nextMode = isLive ? "recording" : "processing";
        if (nextMode !== w.mode) {
            w.start = w.values.slice();
            w.mode = nextMode;
            w.changed = null;
        }
        if (!w.active) {
            _resetWave();
            w.mode = nextMode;
            w.active = true;
        }
    }

    onDaemonStateChanged: _syncMode()

    onPillActiveChanged: {
        _syncMode();
        if (pillActive) {
            _refreshWindow();
            exitAnim.stop();
            enterAnim.restart();
            pillCanvas.requestPaint();
        } else {
            enterAnim.stop();
            exitAnim.restart();
        }
    }

    Component.onCompleted: {
        _initHyprEvents();
        _syncMode();
        if (pillActive) {
            _refreshWindow();
            enterAnim.restart();
            pillCanvas.requestPaint();
        }
    }

    ParallelAnimation {
        id: enterAnim
        NumberAnimation {
            target: root
            property: "pillOpacity"
            to: 1.0
            duration: 80
            easing.type: Easing.OutCubic
        }
        NumberAnimation {
            target: root
            property: "pillTranslateY"
            to: 0.0
            duration: 80
            easing.type: Easing.OutCubic
        }
        NumberAnimation {
            target: root
            property: "glowOpacity"
            to: 1.0
            duration: 180
            easing.type: Easing.OutCubic
        }
    }

    ParallelAnimation {
        id: exitAnim
        NumberAnimation {
            target: root
            property: "pillOpacity"
            to: 0.0
            duration: 100
            easing.type: Easing.InCubic
        }
        NumberAnimation {
            target: root
            property: "pillTranslateY"
            to: root.travelPx
            duration: 100
            easing.type: Easing.InCubic
        }
        NumberAnimation {
            target: root
            property: "glowOpacity"
            to: 0.0
            duration: 180
            easing.type: Easing.InCubic
        }
    }

    Connections {
        target: root.audio
        enabled: root.audio !== null && root.visible && root.isLive
        function onFrameReceived(peak, rms, vad, tsMs) {
            const w = root._wave;
            const pPeak = root._perceptual(peak);
            const pRms = root._perceptual(rms);
            w.peakRing.shift();
            w.peakRing.push(pPeak);
            for (let i = 0; i < 6; i++) {
                w.latest[i] = 2 + 16 * w.peakRing[i];
            }
            w.voiceLevel = pPeak;
            w.voiceBass = pRms;
        }
        function onDisconnected() {
            const w = root._wave;
            w.latest = [2, 2, 2, 2, 2, 2];
            w.voiceLevel = 0;
            w.voiceBass = 0;
        }
    }

    Timer {
        id: frameTimer
        interval: 16
        repeat: true
        running: root.visible && (root.pillActive || root.glowOpacity > 0.001)
        onTriggered: {
            const now = Date.now() / 1000.0;
            const w = root._wave;
            if (w.entered === null) w.entered = now;
            if (w.changed === null) w.changed = now;

            const tEnter = root._clamp((now - w.entered) / 0.08, 0, 1);
            const enter = 1 - Math.pow(1 - tEnter, 3);
            w.expand = enter;
            w.barsEnter = enter;

            const dt = w.lastFrame === null ? 1 / 60 : root._clamp(now - w.lastFrame, 0, 0.05);
            w.lastFrame = now;

            // Fluid phase oscillators for the bottom-weighted glow waves
            const flowSpeed = root.isProcessing
                ? 3.2
                : (1.35 + 1.85 * root.voiceGlow);
            root.glowPhase = (root.glowPhase + dt * flowSpeed) % (Math.PI * 2);
            root.glowPhase2 = (root.glowPhase2 + dt * flowSpeed * 1.47) % (Math.PI * 2);

            if (!root.pillActive) return;

            w.motion *= Math.exp(-dt / 0.25);
            const speed = 1 + 0.6 * Math.min(w.motion, 1);
            w.sine = (w.sine + dt * 2 * Math.PI * 0.8 * speed) % (2 * Math.PI);
            w.counterSine = (w.counterSine + dt * 2 * Math.PI * 1.13 * speed) % (2 * Math.PI);

            if (w.mode === "recording") {
                const raw = w.latest.map(v => (v - 2) / 16);
                const loudness = (w.voiceLevel >= 0 && w.voiceBass >= 0)
                    ? 0.6 * (0.5 * w.voiceLevel + 0.5 * w.voiceBass)
                    : raw.reduce((a, b) => a + b, 0) / raw.length;
                w.motion += Math.abs(loudness - w.previousLoudness);
                w.previousLoudness = loudness;

                const tau = loudness > w.energy ? 0.03 : 0.12;
                w.energy += (loudness - w.energy) * (1 - Math.exp(-dt / tau));
                root.voiceGlow = root._clamp(w.energy * 1.75, 0.0, 1.0);

                for (let i = 0; i < 6; i++) {
                    const t = raw[i] > w.levels[i] ? 0.075 : 0.14;
                    w.levels[i] += (raw[i] - w.levels[i]) * (1 - Math.exp(-dt / t));
                }
                for (let i = 0; i < 6; i++) {
                    const amplitude = 14 * Math.tanh(1.3 * (0.75 * w.energy + 0.25 * w.levels[i]));
                    const mix = 0.70 + 0.20 * Math.sin(w.sine + 1.25 * i)
                              + 0.10 * Math.sin(w.counterSine - 0.85 * i);
                    w.values[i] = 2 + amplitude * mix;
                }
            } else {
                const amplitude = 12;
                const progress = root._clamp((now - w.changed) / 0.22, 0, 1);
                const ease = progress * progress * (3 - 2 * progress);
                root.voiceGlow += (0.55 - root.voiceGlow) * (1 - Math.exp(-dt / 0.15));
                for (let i = 0; i < 6; i++) {
                    const target = 2 + amplitude * (0.70 + 0.20 * Math.sin(w.sine + 1.25 * i)
                                 + 0.10 * Math.sin(w.counterSine - 0.85 * i));
                    w.values[i] = w.start[i] + (target - w.start[i]) * ease;
                }
            }

            pillCanvas.requestPaint();
        }
    }

    // ----- Active-window bottom-weighted fluid border glow -----

    Item {
        id: windowGlowContainer
        visible: root.hasWindow && root.glowOpacity > 0.001
        x: root.winX
        y: root.winY
        width: root.winW
        height: root.winH
        opacity: root.glowOpacity
        clip: true

        readonly property real bottomQuarterH: Math.max(80, height * 0.28)
        readonly property real waveShift1: Math.sin(root.glowPhase) * width * 0.28
        readonly property real waveShift2: Math.cos(root.glowPhase2) * width * 0.24
        readonly property real waveShift3: Math.sin(root.glowPhase * 0.7 - 1.1) * width * 0.32

        // 1. Fluid inner edge light pooling along the bottom quarter of the window
        Item {
            id: fluidPoolSource
            visible: false
            width: windowGlowContainer.width
            height: windowGlowContainer.bottomQuarterH
            anchors.bottom: parent.bottom

            // Wide base glow hugging the bottom edge
            Rectangle {
                width: parent.width * 0.88
                height: 22 + root.voiceGlow * 34
                radius: height / 2
                x: (parent.width - width) / 2 + windowGlowContainer.waveShift3 * 0.35
                y: parent.height - height * 0.45
                color: root._withAlpha(root.glowPrimary, 0.58 + root.voiceGlow * 0.30)
            }

            // Primary travelling luminous lobe
            Rectangle {
                width: parent.width * (0.42 + root.voiceGlow * 0.12)
                height: 26 + root.voiceGlow * 46
                radius: height / 2
                x: (parent.width - width) / 2 + windowGlowContainer.waveShift1
                y: parent.height - height * 0.42
                color: root._withAlpha(root.glowHighlight, 0.65 + root.voiceGlow * 0.28)
            }

            // Counter-moving secondary lobe for liquid interference
            Rectangle {
                width: parent.width * 0.36
                height: 20 + root.voiceGlow * 38
                radius: height / 2
                x: (parent.width - width) / 2 + windowGlowContainer.waveShift2
                y: parent.height - height * 0.38
                color: root._withAlpha(root.glowDeep, 0.60 + root.voiceGlow * 0.28)
            }

            // Left lower-corner curl climbing up the bottom quarter
            Rectangle {
                width: 18 + root.voiceGlow * 18
                height: parent.height * (0.62 + 0.22 * Math.sin(root.glowPhase + 0.6) + root.voiceGlow * 0.18)
                radius: width / 2
                x: -width * 0.45
                y: parent.height - height + 10
                color: root._withAlpha(root.glowPrimary, 0.48 + root.voiceGlow * 0.30)
            }

            // Right lower-corner curl climbing up the bottom quarter
            Rectangle {
                width: 18 + root.voiceGlow * 18
                height: parent.height * (0.62 + 0.22 * Math.cos(root.glowPhase2 - 0.5) + root.voiceGlow * 0.18)
                radius: width / 2
                x: parent.width - width * 0.55
                y: parent.height - height + 10
                color: root._withAlpha(root.glowDeep, 0.48 + root.voiceGlow * 0.30)
            }
        }

        // Blurred liquid bloom rising smoothly from the bottom edge & lower corners
        MultiEffect {
            id: fluidPoolBloom
            anchors.fill: fluidPoolSource
            source: fluidPoolSource
            blurEnabled: true
            blur: 0.92
            blurMax: 64
            opacity: root.isProcessing ? 0.72 : (0.50 + root.voiceGlow * 0.42)
        }

        // 2. Bottom-weighted glowing rim around the active window border
        Shape {
            id: rimBloomSource
            visible: false
            anchors.fill: parent
            preferredRendererType: Shape.CurveRenderer

            readonly property real thickness: 4 + root.voiceGlow * 3
            readonly property real outerR: Math.min(root.winRadius, width / 2, height / 2)
            readonly property real innerR: Math.max(0, outerR - thickness)

            ShapePath {
                strokeColor: "transparent"
                fillRule: ShapePath.OddEvenFill
                fillGradient: LinearGradient {
                    x1: rimBloomSource.width / 2 + windowGlowContainer.waveShift1 * 0.5
                    y1: 0
                    x2: rimBloomSource.width / 2 - windowGlowContainer.waveShift2 * 0.5
                    y2: rimBloomSource.height
                    GradientStop { position: 0.00; color: root._withAlpha(root.glowPrimary, 0.06) }
                    GradientStop { position: 0.58; color: root._withAlpha(root.glowPrimary, 0.18) }
                    GradientStop { position: 0.78; color: root._withAlpha(root.glowDeep, 0.65) }
                    GradientStop { position: 0.92; color: root._withAlpha(root.glowPrimary, 0.92) }
                    GradientStop { position: 1.00; color: root._withAlpha(root.glowHighlight, 1.00) }
                }
                PathRectangle {
                    x: 0; y: 0
                    width: rimBloomSource.width
                    height: rimBloomSource.height
                    radius: rimBloomSource.outerR
                }
                PathRectangle {
                    x: rimBloomSource.thickness
                    y: rimBloomSource.thickness
                    width: Math.max(0, rimBloomSource.width - 2 * rimBloomSource.thickness)
                    height: Math.max(0, rimBloomSource.height - 2 * rimBloomSource.thickness)
                    radius: rimBloomSource.innerR
                }
            }
        }

        MultiEffect {
            id: rimBloom
            anchors.fill: parent
            source: rimBloomSource
            blurEnabled: true
            blur: 0.75 + root.voiceGlow * 0.20
            blurMax: 32
            opacity: root.isProcessing ? 0.85 : (0.60 + root.voiceGlow * 0.35)
        }

        // 3. Crisp luminous border rim (delicate at top, vivid & fluid across bottom quarter)
        Shape {
            id: crispRim
            anchors.fill: parent
            preferredRendererType: Shape.CurveRenderer
            opacity: root.isProcessing ? 0.95 : (0.78 + root.voiceGlow * 0.22)

            readonly property real thickness: 2.0
            readonly property real outerR: Math.min(root.winRadius, width / 2, height / 2)
            readonly property real innerR: Math.max(0, outerR - thickness)

            ShapePath {
                strokeColor: "transparent"
                fillRule: ShapePath.OddEvenFill
                fillGradient: LinearGradient {
                    x1: crispRim.width / 2 + windowGlowContainer.waveShift2 * 0.45
                    y1: 0
                    x2: crispRim.width / 2 + windowGlowContainer.waveShift1 * 0.45
                    y2: crispRim.height
                    GradientStop { position: 0.00; color: root._withAlpha(root.glowPrimary, 0.14) }
                    GradientStop { position: 0.62; color: root._withAlpha(root.glowPrimary, 0.28) }
                    GradientStop { position: 0.80; color: root._withAlpha(root.glowPrimary, 0.78) }
                    GradientStop { position: 0.94; color: root._withAlpha(root.glowHighlight, 0.96) }
                    GradientStop { position: 1.00; color: root._withAlpha(root.glowHighlight, 1.00) }
                }
                PathRectangle {
                    x: 0; y: 0
                    width: crispRim.width
                    height: crispRim.height
                    radius: crispRim.outerR
                }
                PathRectangle {
                    x: crispRim.thickness
                    y: crispRim.thickness
                    width: Math.max(0, crispRim.width - 2 * crispRim.thickness)
                    height: Math.max(0, crispRim.height - 2 * crispRim.thickness)
                    radius: crispRim.innerR
                }
            }
        }
    }

    // ----- Compact bottom-center recording pill -----

    Canvas {
        id: pillCanvas
        width: root.pillCanvasWidth
        height: root.pillCanvasHeight
        x: Math.round((root.width - width) / 2)
        y: Math.round(root.height - height - root.bottomMargin)
        opacity: root.pillOpacity
        transform: Translate { y: root.pillTranslateY }

        function drawPillPath(ctx, px, py, pw, ph) {
            const r = ph / 2;
            ctx.beginPath();
            ctx.arc(px + pw - r, py + r, r, -Math.PI / 2, Math.PI / 2);
            ctx.arc(px + r, py + r, r, Math.PI / 2, 3 * Math.PI / 2);
            ctx.closePath();
        }

        function rgbaStr(c, alpha) {
            const q = Qt.color(c);
            const r = Math.round(q.r * 255);
            const g = Math.round(q.g * 255);
            const b = Math.round(q.b * 255);
            return "rgba(" + r + "," + g + "," + b + "," + alpha.toFixed(3) + ")";
        }

        onPaint: {
            const ctx = getContext("2d");
            ctx.clearRect(0, 0, width, height);

            const w = root._wave;
            const pw = Math.min(44 + 15 * w.expand, width - 1);
            const ph = Math.min(7 + 24 * w.expand, height - 1);
            const px = (width - pw) / 2;
            const py = (height - ph) / 2;

            ctx.save();
            drawPillPath(ctx, px, py, pw, ph);
            ctx.fillStyle = rgbaStr(root.bgColor, 0.96);
            ctx.fill();
            ctx.strokeStyle = rgbaStr(root.fgColor, 0.45);
            ctx.lineWidth = 1;
            ctx.stroke();

            // Clip bars to an inset capsule throughout the entry animation
            drawPillPath(ctx, px + 2, py + 2, Math.max(pw - 4, 1), Math.max(ph - 4, 1));
            ctx.clip();

            ctx.strokeStyle = rgbaStr(root.fgColor, w.barsEnter);
            ctx.lineWidth = 2;
            ctx.lineCap = "round";

            const center = py + ph / 2;
            const v = w.values;
            const bars = [v[0], v[0], v[1], v[2], v[3], v[4], v[5], v[5]];
            const taper = [0.30, 0.55, 0.80, 1.0, 1.0, 0.80, 0.55, 0.30];

            for (let i = 0; i < bars.length; i++) {
                const barH = Math.max(Math.min((2 + (bars[i] - 2) * taper[i]) * w.barsEnter, ph - 6), 1);
                const barX = width / 2 - 14 + i * 4;
                const half = Math.max(barH / 2 - 1, 0);
                ctx.beginPath();
                ctx.moveTo(barX, center - half);
                ctx.lineTo(barX, center + Math.max(barH / 2 - 1, 0.01));
                ctx.stroke();
            }

            ctx.restore();
        }
    }
}
