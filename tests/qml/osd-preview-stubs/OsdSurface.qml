// Stand-in for OsdSurface.qml in tests/quickshell-osd-preview.sh: the real
// one is a layer-shell PanelWindow, which the offscreen platform cannot host.
// Reports what shell.qml wired into it, then ends the run.
import QtQuick

QtObject {
    property var screen: null
    property bool activeOutput: true
    property string daemonState: "idle"
    property bool osdSuppressed: false
    property var session: null
    property var outcome: null
    property var audio: null
    property var style: null

    property Timer report: Timer {
        interval: 1500
        running: true
        onTriggered: {
            console.log("OSD_SURFACE state=" + daemonState);
            Qt.quit();
        }
    }
}
