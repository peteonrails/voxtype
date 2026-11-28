// Run through tests/quickshell-luddite-package.sh: offscreen, no compositor,
// no daemon and no PipeWire. Loads the shipped luddite package the way the
// OSD host does (a Loader with theme, audio and session set afterwards) and
// drives it through each phase.
import QtQuick
import Quickshell
import "voxtype-shared" as VT

ShellRoot {
    id: tests
    property int passed: 0

    function check(condition, message) {
        if (!condition) throw new Error(message);
        passed++;
    }

    VT.StyleLoader { id: style }

    QtObject {
        id: fakeAudio
        signal frameReceived(real peak, real rms, bool vad, var tsMs)
    }

    FloatingWindow {
        implicitWidth: 640
        implicitHeight: 200
        visible: true

        Loader {
            id: loader
            anchors.fill: parent
            source: Quickshell.env("LUDDITE_QML")
            onLoaded: {
                item.theme = style;
                item.audio = fakeAudio;
            }
        }
    }

    Timer {
        id: driver
        interval: 200
        repeat: true
        running: true
        property int step: 0
        onTriggered: {
            try {
                const o = loader.item;
                tests.check(loader.status === Loader.Ready, "the package loads");
                if (step === 0) {
                    tests.check(!o.shown, "idle shows nothing");
                    tests.check(o.shell && o.shell.font_size === 12, "shell tokens reach the QML");
                    tests.check(o.borderColors.length === 2, "the popup border gradient is used");
                    o.session = { started_at_ms: Date.now() - 5000 };
                    o.daemonState = "recording";
                    fakeAudio.frameReceived(0.3, 0.1, true, Date.now());
                } else if (step === 1) {
                    tests.check(o.shown && o.recording, "recording shows the popup");
                    tests.check(o.elapsedSecs >= 5, "the clock counts from the session start");
                    tests.check(o.heldDb > -60, "the meter follows the peak");
                    tests.check(!o.quiet && !o.muted, "a loud frame is neither quiet nor muted");
                    o.lastLoudMs = Date.now() - 1500;
                    o.nowMs = Date.now();
                    tests.check(o.quiet, "a second without a loud frame warns");
                    o._mute = { muted: true };
                    tests.check(o.muted && !o.quiet, "mute replaces the quiet warning");
                    o._mute = null;
                    o.daemonState = "streaming";
                    tests.check(o.shown && o.recording, "streaming shows the dictating view");
                    o.daemonState = "transcribing";
                    tests.check(o.busy && o.shown && !o.quiet, "transcribing shows processing");
                } else {
                    o.daemonState = "idle";
                    tests.check(!o.shown, "idle hides the popup again");
                    console.info("LUDDITE_PASS " + tests.passed + " checks");
                    Qt.quit();
                    return;
                }
                step++;
            } catch (e) {
                console.error("LUDDITE_FAIL " + e);
                Qt.quit();
            }
        }
    }
}
