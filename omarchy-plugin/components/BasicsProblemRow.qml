import QtQuick
import qs.Commons
import qs.Commons as ShellTheme
import qs.Ui

// A problem that stops dictation, shown on Basics as a row of its own: what
// is wrong (in the urgent color), one sentence on why, and the button that
// fixes it. Enter on the row presses the button, as Enter does on the TUI's
// problem rows.
CursorSurface {
  id: root

  // { id, label, value, detail, action }
  property var problem: null
  property bool highlighted: false

  signal fixRequested(string id)

  readonly property color dim: Qt.darker(ShellTheme.Color.foreground, 1.5)

  function activate() {
    if (root.problem && root.problem.action) root.fixRequested(String(root.problem.id))
  }

  hasCursor: root.highlighted
  implicitHeight: body.implicitHeight + Style.spacing.md * 2
  height: implicitHeight

  Item {
    id: body
    anchors.left: parent.left
    anchors.right: parent.right
    anchors.verticalCenter: parent.verticalCenter
    anchors.leftMargin: Style.spacing.md
    anchors.rightMargin: Style.spacing.md
    implicitHeight: Math.max(labels.implicitHeight, fix.implicitHeight)

    Column {
      id: labels
      anchors.left: parent.left
      anchors.right: fix.left
      anchors.rightMargin: Style.spacing.controlGap
      anchors.verticalCenter: parent.verticalCenter
      spacing: Style.spacing.xxs

      Row {
        spacing: Style.spacing.md

        Text {
          text: root.problem ? "! " + String(root.problem.label) : ""
          color: ShellTheme.Color.foreground
          font.family: Style.font.family
          font.pixelSize: Style.font.body
        }

        Text {
          objectName: "problemValue"
          text: root.problem ? String(root.problem.value) : ""
          color: ShellTheme.Color.urgent
          font.family: Style.font.family
          font.pixelSize: Style.font.body
        }
      }

      Text {
        width: parent.width
        visible: text !== ""
        text: root.problem && root.problem.detail ? String(root.problem.detail) : ""
        color: root.dim
        font.family: Style.font.family
        font.pixelSize: Style.font.caption
        wrapMode: Text.WordWrap
      }
    }

    Button {
      id: fix
      objectName: "problemFix"
      anchors.right: parent.right
      anchors.verticalCenter: parent.verticalCenter
      visible: root.problem !== null && !!root.problem.action
      text: root.problem && root.problem.action ? String(root.problem.action) : ""
      bordered: true
      hasCursor: root.highlighted
      onClicked: root.activate()
    }
  }
}
