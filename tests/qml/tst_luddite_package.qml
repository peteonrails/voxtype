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
                    const held = o.heldDb;
                    fakeAudio.frameReceived(1.0, 0.5, true, Date.now());
                    tests.check(o.heldDb === held && o._frames.peakDb === 0, "frames are latched on the timer tick");
                    o.lastLoudMs = Date.now() - 1500;
                    o.nowMs = Date.now();
                    tests.check(o.quiet, "a second without a loud frame warns");
                    o.lastFrameMs = Date.now() - 1500;
                    o.nowMs = Date.now();
                    tests.check(!o.quiet, "no frames at all is not a quiet input");
                    o.lastFrameMs = Date.now();

                    // Fake PipeWire sources, shaped like Quickshell's PwNode.
                    const node = function(name, card, dev, muted) {
                        return { name: name, description: name, audio: { muted: muted },
                                 properties: { "alsa.id": card, "alsa.device": dev } };
                    };
                    const def = node("alsa_input.default", "Audio", 2, false);
                    const line = node("alsa_input.line", "Audio", 1, false);
                    const cam = node("alsa_input.c920", "C920", 0, true);
                    const nodes = [line, def, cam];
                    tests.check(o._sourceFor("default", nodes, def) === def, "default is the default source");
                    tests.check(o._sourceFor("pipewire", nodes, def) === def, "the pipewire plugin is the default source");
                    tests.check(o._sourceFor("sysdefault:CARD=C920", nodes, def) === cam, "an ALSA card name finds its source");
                    tests.check(o._sourceFor("front:CARD=Audio,DEV=1", nodes, def) === line, "DEV= picks the device on the card");
                    tests.check(o._sourceFor("sysdefault:CARD=Audio", nodes, def) === null, "a card with two sources is ambiguous");
                    tests.check(o._sourceFor("alsa_input.line", nodes, def) === line, "a node name matches exactly");
                    tests.check(o._sourceFor("hw:9", nodes, def) === null, "an unknown device matches nothing");

                    o._mute = { sources: nodes, defaultSource: def };
                    tests.check(!o.muted, "no device published follows the unmuted default source");
                    o.session = { started_at_ms: o.session.started_at_ms, audio_device: "sysdefault:CARD=C920" };
                    tests.check(o.muted && !o.quiet, "the recording mic's mute replaces the quiet warning");
                    o.session = { started_at_ms: o.session.started_at_ms, audio_device: "sysdefault:CARD=Audio" };
                    tests.check(!o.muted, "an ambiguous device shows no mute state");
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
