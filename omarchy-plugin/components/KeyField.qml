import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import qs.Commons
import qs.Commons as ShellTheme
import qs.Ui

// Uniform masked API key input for every cloud provider and remote preset.
// Saves via `voxtype keys set <id>` over stdin only (never argv, never logged,
// input cleared immediately on submit).
ColumnLayout {
  id: root

  property string targetId: ""
  property string providerName: ""
  property bool keyReady: false
  property string keyFrom: ""
  property string helpText: ""
  property bool saving: false
  property bool checking: false
  property string noticeText: ""
  property string errorText: ""
  property string checkState: ""
  property string checkMessage: ""
  property bool replacing: false

  signal saveRequested(string id, string value)
  signal checkRequested(string id)
  signal removeRequested(string id)
  signal editorFocusChanged(bool active)

  readonly property color dim: Qt.darker(ShellTheme.Color.foreground, 1.5)
  readonly property bool showInput: !root.keyReady || root.replacing

  spacing: Style.spacing.xs

  RowLayout {
    Layout.fillWidth: true
    visible: root.keyReady && !root.replacing
    spacing: Style.spacing.xs

    Text {
      objectName: "keySavedLabel_" + root.targetId
      text: root.keyFrom !== "" ? ("API key saved (" + root.keyFrom + ")") : "API key saved"
      color: ShellTheme.Color.foreground
      font.family: Style.font.family
      font.pixelSize: Style.font.bodySmall
      Layout.fillWidth: true
      elide: Text.ElideRight
    }

    Button {
      objectName: "keyCheckButton_" + root.targetId
      text: root.checking ? "Checking..." : "Check"
      bordered: true
      enabled: !root.checking && !root.saving
      onClicked: root.checkRequested(root.targetId)
    }

    Button {
      objectName: "keyReplaceButton_" + root.targetId
      text: "Replace"
      bordered: true
      enabled: !root.saving
      onClicked: {
        root.replacing = true
        keyInput.forceActiveFocus()
      }
    }

    Button {
      objectName: "keyRemoveButton_" + root.targetId
      text: "Remove"
      bordered: true
      enabled: !root.saving && !root.checking
      onClicked: root.removeRequested(root.targetId)
    }
  }

  RowLayout {
    Layout.fillWidth: true
    visible: root.showInput
    spacing: Style.spacing.xs

    TextField {
      id: keyInput
      objectName: "keyInput_" + root.targetId
      Layout.fillWidth: true
      echoMode: TextInput.Password
      placeholderText: "Paste " + (root.providerName !== "" ? root.providerName + " " : "") + "API key"
      enabled: !root.saving
      color: ShellTheme.Color.foreground
      placeholderTextColor: root.dim
      font.family: Style.font.family
      font.pixelSize: Style.font.bodySmall
      onActiveFocusChanged: root.editorFocusChanged(activeFocus)
      onAccepted: submitKey()

      function submitKey() {
        var val = String(text || "").trim()
        if (val === "" || root.saving) return
        text = ""
        root.replacing = false
        root.saveRequested(root.targetId, val)
      }
    }

    Button {
      objectName: "keySaveButton_" + root.targetId
      text: root.saving ? "Saving..." : "Save"
      bordered: true
      enabled: !root.saving && String(keyInput.text || "").trim() !== ""
      onClicked: keyInput.submitKey()
    }

    Button {
      visible: root.keyReady && root.replacing
      text: "Cancel"
      bordered: true
      onClicked: {
        keyInput.text = ""
        root.replacing = false
      }
    }
  }

  Text {
    visible: root.checkMessage !== ""
    Layout.fillWidth: true
    text: root.checkState !== "" ? (root.checkState + ": " + root.checkMessage) : root.checkMessage
    color: root.checkState === "Ready" ? ShellTheme.Color.accent : ShellTheme.Color.urgent
    font.family: Style.font.family
    font.pixelSize: Style.font.caption
    wrapMode: Text.WordWrap
  }

  Text {
    visible: root.noticeText !== ""
    Layout.fillWidth: true
    text: root.noticeText
    color: ShellTheme.Color.accent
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

  Text {
    visible: root.helpText !== ""
    Layout.fillWidth: true
    text: root.helpText
    color: root.dim
    font.family: Style.font.family
    font.pixelSize: Style.font.caption
    wrapMode: Text.WordWrap
  }
}
