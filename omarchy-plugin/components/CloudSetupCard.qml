import QtQuick
import qs.Commons
import qs.Commons as ShellTheme
import qs.Ui

// The cloud setup: which provider Cloud dictates with, whether each one has
// an API key, and how to add one.
//
// The panel builds `providers` from the schema's cloud engine list (so a new
// cloud engine appears without work here) and, for `remote`, the Whisper
// remote presets. Use writes the cloud setup only; it never flips dictation
// to Cloud by itself (the flipper above does that).
//
// The panel never handles a key. It says where voxtype looks for one, and
// `voxtype doctor` checks it.
Item {
  id: root

  // [{ id, label, kind: "engine"|"preset"|"custom", engine, preset,
  //    compiled, keyText, keyState: "ok"|"missing"|"" , configured }]
  property var providers: []
  property bool busy: false
  property string errorText: ""
  property string copyNotice: ""
  // The flipper is on Cloud but nothing is set up; say so above the list.
  property bool pendingFlip: false

  signal useRequested(var provider)
  signal copyRequested(string text, string token)

  readonly property color dim: Qt.darker(ShellTheme.Color.foreground, 1.5)

  readonly property var configuredProvider: {
    for (var i = 0; i < root.providers.length; i++)
      if (root.providers[i] && root.providers[i].configured) return root.providers[i]
    return null
  }

  // Where the resolver looks, by the id it names the key after: the engine
  // for a cloud engine, the preset for a Whisper remote preset.
  function keyId(p) {
    if (!p) return ""
    return p.kind === "preset" ? String(p.preset) : String(p.engine)
  }

  function envVar(p) {
    if (!p) return ""
    if (p.kind === "custom") return "VOXTYPE_WHISPER_API_KEY"
    if (p.engine === "soniox") return "SONIOX_API_KEY"
    return "VOXTYPE_" + root.keyId(p).toUpperCase().replace(/[^A-Z0-9]/g, "_") + "_API_KEY"
  }

  function keyFile(p) {
    return "~/.config/voxtype/keys/" + root.keyId(p)
  }

  function keyCommand(p) {
    return "mkdir -p ~/.config/voxtype/keys && (umask 077; cat > " + root.keyFile(p) + ")"
  }

  implicitHeight: card.implicitHeight

  BorderSurface {
    id: card
    anchors.left: parent.left
    anchors.right: parent.right
    implicitHeight: body.implicitHeight + contentTopInset + contentBottomInset
    height: implicitHeight
    color: Util.alpha(ShellTheme.Color.foreground, 0.04)
    radius: Style.cornerRadius
    borderSpec: Border.flat(Util.alpha(ShellTheme.Color.foreground, 0.10), 1)
    padding: Style.spacing.rowPaddingX

    Column {
      id: body
      anchors.left: parent.left
      anchors.right: parent.right
      anchors.top: parent.top
      anchors.topMargin: card.contentTopInset
      anchors.leftMargin: card.contentLeftInset
      anchors.rightMargin: card.contentRightInset
      spacing: Style.spacing.lg

      Column {
        width: parent.width
        spacing: Style.spacing.xxs

        PanelSectionHeader { text: "CLOUD PROVIDER" }

        Text {
          width: parent.width
          text: "Cloud dictation sends your audio to the provider you pick, billed to your account there. Your local setup stays as it is."
          color: root.dim
          font.family: Style.font.family
          font.pixelSize: Style.font.caption
          wrapMode: Text.WordWrap
        }

        Text {
          objectName: "cloudPendingFlip"
          visible: root.pendingFlip
          width: parent.width
          text: "Pick a provider to dictate with Cloud."
          color: ShellTheme.Color.accent
          font.family: Style.font.family
          font.pixelSize: Style.font.caption
          font.bold: true
          wrapMode: Text.WordWrap
        }
      }

      Text {
        visible: root.providers.length === 0
        width: parent.width
        text: "This voxtype build lists no cloud providers."
        color: root.dim
        font.family: Style.font.family
        font.pixelSize: Style.font.caption
        wrapMode: Text.WordWrap
      }

      Column {
        width: parent.width
        spacing: Style.spacing.xxs

        Repeater {
          model: root.providers

          CursorSurface {
            id: providerRow
            required property var modelData
            readonly property bool configured: modelData.configured === true
            readonly property bool compiled: modelData.compiled !== false

            objectName: "provider:" + modelData.id
            width: parent.width
            implicitHeight: Math.max(Style.space(34), providerText.implicitHeight + Style.spacing.controlGap)
            height: implicitHeight
            current: providerRow.configured
            foreground: ShellTheme.Color.foreground

            Column {
              id: providerText
              anchors.left: parent.left
              anchors.leftMargin: Style.spacing.controlPaddingX
              anchors.right: providerActions.left
              anchors.rightMargin: Style.spacing.controlGap
              anchors.verticalCenter: parent.verticalCenter
              spacing: 0

              Text {
                width: parent.width
                text: String(providerRow.modelData.label)
                color: providerRow.compiled ? ShellTheme.Color.foreground : root.dim
                font.family: Style.font.family
                font.pixelSize: Style.font.body
                font.bold: providerRow.configured
                elide: Text.ElideRight
              }

              Text {
                objectName: "providerKey:" + providerRow.modelData.id
                width: parent.width
                visible: text !== ""
                text: !providerRow.compiled ? "Not in this voxtype build"
                  : String(providerRow.modelData.keyText || "")
                color: String(providerRow.modelData.keyState) === "missing" ? ShellTheme.Color.urgent : root.dim
                font.family: Style.font.family
                font.pixelSize: Style.font.caption
                elide: Text.ElideRight
              }
            }

            Row {
              id: providerActions
              anchors.right: parent.right
              anchors.rightMargin: Style.spacing.controlPaddingX
              anchors.verticalCenter: parent.verticalCenter
              spacing: Style.spacing.controlGap

              Text {
                anchors.verticalCenter: parent.verticalCenter
                visible: providerRow.configured
                text: "configured"
                color: ShellTheme.Color.accent
                font.family: Style.font.family
                font.pixelSize: Style.font.caption
                font.bold: true
              }

              Button {
                objectName: "useProvider:" + providerRow.modelData.id
                anchors.verticalCenter: parent.verticalCenter
                visible: !providerRow.configured && providerRow.compiled
                enabled: !root.busy
                opacity: root.busy ? 0.45 : 1.0
                text: "Use"
                tooltipText: "Use " + providerRow.modelData.label + " for Cloud"
                bordered: true
                onClicked: root.useRequested(providerRow.modelData)
              }
            }
          }
        }
      }

      Text {
        visible: root.errorText !== ""
        width: parent.width
        text: root.errorText
        color: ShellTheme.Color.urgent
        font.family: Style.font.family
        font.pixelSize: Style.font.caption
        wrapMode: Text.WordWrap
      }

      // How to add a key, for the provider in use. The command is selectable
      // and has a Copy button; nothing is written for the user.
      Column {
        objectName: "keyHelp"
        visible: root.configuredProvider !== null
        width: parent.width
        spacing: Style.spacing.xxs

        PanelSectionHeader {
          text: root.configuredProvider ? "API KEY FOR " + String(root.configuredProvider.label).toUpperCase() : ""
        }

        Text {
          width: parent.width
          text: root.configuredProvider === null ? ""
            : root.configuredProvider.engine === "soniox"
              ? "Set the API key in the Soniox settings below, or set SONIOX_API_KEY in the voxtype service's environment. voxtype doctor checks it."
            : root.configuredProvider.kind === "custom"
              ? "Point remote_api_key_file in the Whisper settings at a file holding the key, or set "
                + root.envVar(root.configuredProvider) + " in the voxtype service's environment. voxtype doctor checks it."
              : "Save the key in " + root.keyFile(root.configuredProvider)
                + ", readable only by you, or set " + root.envVar(root.configuredProvider)
                + " in the voxtype service's environment. To save it, run this in a terminal, paste the key, then press Ctrl+D. voxtype doctor checks it."
          color: root.dim
          font.family: Style.font.family
          font.pixelSize: Style.font.caption
          wrapMode: Text.WordWrap
        }

        Item {
          visible: root.configuredProvider !== null && root.configuredProvider.kind !== "custom"
            && root.configuredProvider.engine !== "soniox"
          width: parent.width
          implicitHeight: Math.max(keyCommandText.implicitHeight, copyKeyCommand.implicitHeight)

          TextEdit {
            id: keyCommandText
            objectName: "keyCommand"
            anchors.left: parent.left
            anchors.right: copyKeyCommand.left
            anchors.rightMargin: Style.spacing.controlGap
            anchors.verticalCenter: parent.verticalCenter
            readOnly: true
            selectByMouse: true
            wrapMode: TextEdit.WrapAnywhere
            text: root.configuredProvider ? root.keyCommand(root.configuredProvider) : ""
            color: ShellTheme.Color.foreground
            selectionColor: Util.alpha(ShellTheme.Color.accent, 0.35)
            font.family: Style.font.family
            font.pixelSize: Style.font.caption
          }

          Button {
            id: copyKeyCommand
            objectName: "copyKeyCommand"
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            text: "Copy"
            iconText: "󰆏"
            bordered: true
            onClicked: root.copyRequested(keyCommandText.text, "key")
          }
        }

        Text {
          visible: root.copyNotice !== ""
          width: parent.width
          text: root.copyNotice
          color: root.dim
          font.family: Style.font.family
          font.pixelSize: Style.font.caption
          wrapMode: Text.WordWrap
        }
      }
    }
  }
}
