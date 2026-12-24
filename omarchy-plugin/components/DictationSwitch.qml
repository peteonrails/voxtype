import QtQuick
import QtQuick.Layouts
import qs.Commons
import qs.Commons as ShellTheme
import qs.Ui

// One control labelled "Dictation" whose two halves name what each side runs
// ("Local · Parakeet" / "Cloud · ElevenLabs"). Writes `dictation.source`
// immediately (live, no restart).
BorderSurface {
  id: root

  property string source: "local"
  property string localLabel: ""
  property string cloudLabel: ""
  property bool localReady: true
  property bool cloudReady: false
  property bool busy: false
  property string errorText: ""

  signal sourceRequested(string next)

  readonly property color dim: Qt.darker(ShellTheme.Color.foreground, 1.5)
  readonly property string localText: root.localLabel !== "" ? ("Local · " + root.localLabel) : "Local"
  readonly property string cloudText: root.cloudLabel !== "" ? ("Cloud · " + root.cloudLabel) : "Cloud"

  implicitHeight: content.implicitHeight + contentTopInset + contentBottomInset
  color: Util.alpha(ShellTheme.Color.foreground, 0.04)
  radius: Style.cornerRadius
  borderSpec: Border.flat(Util.alpha(ShellTheme.Color.foreground, 0.10), 1)
  padding: Style.spacing.rowPaddingX

  ColumnLayout {
    id: content
    anchors.left: parent.left
    anchors.right: parent.right
    anchors.top: parent.top
    anchors.leftMargin: root.contentLeftInset
    anchors.rightMargin: root.contentRightInset
    anchors.topMargin: root.contentTopInset
    spacing: Style.spacing.xs

    RowLayout {
      Layout.fillWidth: true
      spacing: Style.spacing.controlGap

      Text {
        text: "Dictation"
        color: ShellTheme.Color.foreground
        font.family: Style.font.family
        font.pixelSize: Style.font.body
        font.bold: true
      }

      Item { Layout.fillWidth: true }

      RowLayout {
        spacing: Style.spacing.xs

        Button {
          id: localBtn
          objectName: "dictationSwitchLocal"
          text: root.localText
          bordered: true
          selected: root.source === "local"
          enabled: !root.busy
          onClicked: {
            if (root.source !== "local") root.sourceRequested("local")
          }
        }

        Button {
          id: cloudBtn
          objectName: "dictationSwitchCloud"
          text: root.cloudText
          bordered: true
          selected: root.source === "cloud"
          enabled: !root.busy
          onClicked: {
            if (root.source !== "cloud") root.sourceRequested("cloud")
          }
        }
      }
    }

    Text {
      Layout.fillWidth: true
      text: "Where speech becomes text. A profile can use the other one from its own shortcut."
      color: root.dim
      font.family: Style.font.family
      font.pixelSize: Style.font.caption
      wrapMode: Text.WordWrap
    }

    Text {
      visible: root.errorText !== ""
      Layout.fillWidth: true
      text: root.errorText
      color: ShellTheme.Color.urgent
      font.family: Style.font.family
      font.pixelSize: Style.font.caption
      wrapMode: Text.WordWrap
    }
  }
}
