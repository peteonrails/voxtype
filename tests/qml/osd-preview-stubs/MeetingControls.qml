// Stand-in for MeetingControls.qml in tests/quickshell-osd-preview.sh: logs whether
// shell.qml created it.
import QtQuick

QtObject {
    property var screen: null
    property bool open: false
    Component.onCompleted: console.log("LOADED MeetingControls")
}
