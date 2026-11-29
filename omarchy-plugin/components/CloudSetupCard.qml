import QtQuick
import qs.Commons
import qs.Commons as ShellTheme
import qs.Ui

// The cloud setup: every cloud provider this voxtype reports, which one Cloud
// dictates with, and each provider's own settings.
//
// The panel builds `providers` from `info engines --json` (each engine whose
// location is cloud, so a build without an engine does not list it) and, for
// `remote`, the Whisper remote presets the schema offers, plus any other
// OpenAI-compatible server. Nothing here names a provider.
//
// One click (or Enter) on a row makes that provider the cloud setup; it
// writes the setup only and never flips dictation to Cloud (the flipper
// does that). The current provider's settings open under its row, and any
// other provider's open with its Settings button. Each provider keeps its
// own config table, so switching away and back loses nothing.
//
// The panel never handles a key. "Add key" says where voxtype looks for one,
// and `voxtype doctor` checks it.
Item {
  id: root

  // [{ id, label, kind: "engine"|"preset"|"custom", engine, preset, compiled,
  //    model, streaming (true|false|null), keyText, keyState:
  //    "ok"|"missing"|"", configured, settingsKeys: [spec] }]
  property var providers: []
  property bool busy: false
  property string errorText: ""
  property string copyNotice: ""
  // The flipper is on Cloud but nothing is set up; say so above the list.
  property bool pendingFlip: false

  // For the inline settings, the panel's own form helpers.
  property var errors: ({})
  property var choicesFor: function(key) { return [] }

  signal useRequested(var provider)
  signal copyRequested(string text, string token)
  signal setRequested(string key, var value)
  signal unsetRequested(string key)
  signal editorFocusChanged(bool active)
  // A row took keyboard focus; the form scrolls it into view.
  signal revealRequested(var item)
  // A pasted key for `keys set <id>`.
  signal saveKeyRequested(string id, string value)

  // `keys status --json` by id: providers whose key the panel can save
  // through `voxtype keys set`. Empty on a CLI without it.
  property var keyTargets: ({})
  property string keySaving: ""
  property var keyNotices: ({})
  property var keyErrors: ({})

  readonly property color dim: Qt.darker(ShellTheme.Color.foreground, 1.5)

  // Rows opened by hand (provider id -> true): a provider's settings, or
  // where its key goes, before or without switching to it.
  property var openSettings: ({})
  property var openKeyHelp: ({})

  function toggled(map, id) {
    var next = ({})
    for (var k in map) if (k !== id) next[k] = map[k]
    if (!map[id]) next[id] = true
    return next
  }

  // Where the resolver looks, by the id it names the key after: the engine
  // for a cloud engine, the preset for a Whisper remote preset.
  function keyId(p) {
    if (!p) return ""
    return p.kind === "preset" ? String(p.preset) : String(p.engine)
  }

  function envVar(p) {
    if (!p) return ""
    if (p.envVar) return String(p.envVar)
    if (p.kind === "custom") return "VOXTYPE_WHISPER_API_KEY"
    if (p.engine === "soniox") return "SONIOX_API_KEY"
    return "VOXTYPE_" + root.keyId(p).toUpperCase().replace(/[^A-Z0-9]/g, "_") + "_API_KEY"
  }

  function keyFile(p) {
    if (p && p.keyFile) return String(p.keyFile)
    return "~/.config/voxtype/keys/" + root.keyId(p)
  }

  function keyCommand(p) {
    var file = root.keyFile(p)
    var dir = file.slice(0, file.lastIndexOf("/"))
    return "mkdir -p " + dir + " && (umask 077; cat > " + file + ")"
  }

  // Whether a row offers its own key command: Soniox reads its key from its
  // settings or SONIOX_API_KEY, and a custom server from its remote settings.
  function hasKeyFile(p) {
    return p && p.kind !== "custom" && p.engine !== "soniox"
  }

  function keyHelpText(p) {
    if (!p) return ""
    if (p.engine === "soniox")
      return "Set the API key in the Soniox settings, or set SONIOX_API_KEY in the voxtype service's environment. voxtype doctor checks it."
    if (p.kind === "custom")
      return "Point remote_api_key_file in this server's settings at a file holding the key, or set "
        + root.envVar(p) + " in the voxtype service's environment. voxtype doctor checks it."
    if (root.keyTargets[root.keyId(p)] !== undefined)
      return "Paste the key below to save it in " + root.keyFile(p) + ", readable only by you (mode 0600). Or set "
        + root.envVar(p) + " in the voxtype service's environment. voxtype doctor checks it."
    return "Save the key in " + root.keyFile(p) + ", readable only by you (mode 0600), or set " + root.envVar(p)
      + " in the voxtype service's environment. To save it, run this in a terminal, paste the key, then press Ctrl+D. voxtype doctor checks it."
  }

  function facts(p) {
    var parts = []
    if (p.model) parts.push(String(p.model))
    if (p.streaming === true) parts.push("streaming: text appears while you speak")
    else if (p.streaming === false) parts.push("batch: text arrives when you stop")
    return parts.join("  ·  ")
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
          text: "Click a provider to dictate with it when Cloud is on. Cloud dictation sends your audio to that provider, billed to your account there. Each provider keeps its own settings, and your local setup stays as it is."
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
        text: "This voxtype build reports no cloud providers."
        color: root.dim
        font.family: Style.font.family
        font.pixelSize: Style.font.caption
        wrapMode: Text.WordWrap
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

      Column {
        width: parent.width
        spacing: Style.spacing.xxs

        Repeater {
          model: root.providers

          Column {
            id: entry
            required property var modelData
            readonly property string pid: String(modelData.id)
            readonly property bool configured: modelData.configured === true
            readonly property bool missingKey: String(modelData.keyState) === "missing"
            readonly property bool settingsOpen: entry.configured || root.openSettings[entry.pid] === true
            readonly property bool keyHelpOpen: root.openKeyHelp[entry.pid] === true
              || (entry.configured && entry.missingKey)
            readonly property var settingsKeys: modelData.settingsKeys || []
            readonly property string keyTarget: root.keyId(modelData)
            readonly property bool canSaveKey: root.keyTargets[entry.keyTarget] !== undefined

            width: parent.width
            spacing: Style.spacing.xxs

            CursorSurface {
              id: providerRow
              objectName: "provider:" + entry.pid
              width: parent.width
              implicitHeight: Math.max(Style.space(38), providerText.implicitHeight + Style.spacing.controlGap)
              height: implicitHeight
              current: entry.configured
              hasCursor: !entry.configured && (rowMouse.containsMouse || providerRow.activeFocus)
              foreground: ShellTheme.Color.foreground
              activeFocusOnTab: true

              function choose() {
                if (!entry.configured && !root.busy) root.useRequested(entry.modelData)
              }

              onActiveFocusChanged: if (activeFocus) root.revealRequested(providerRow)
              Keys.onReturnPressed: providerRow.choose()
              Keys.onEnterPressed: providerRow.choose()
              Keys.onSpacePressed: providerRow.choose()

              // The whole row is the switch. The buttons on the right sit
              // above it, so they keep their own clicks.
              MouseArea {
                id: rowMouse
                anchors.fill: parent
                hoverEnabled: true
                cursorShape: entry.configured ? Qt.ArrowCursor : Qt.PointingHandCursor
                onClicked: providerRow.choose()
              }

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
                  text: String(entry.modelData.label)
                  color: ShellTheme.Color.foreground
                  font.family: Style.font.family
                  font.pixelSize: Style.font.body
                  font.bold: entry.configured
                  elide: Text.ElideRight
                }

                Text {
                  objectName: "providerFacts:" + entry.pid
                  width: parent.width
                  visible: text !== ""
                  text: root.facts(entry.modelData)
                  color: root.dim
                  font.family: Style.font.family
                  font.pixelSize: Style.font.caption
                  elide: Text.ElideRight
                }

                Text {
                  objectName: "providerKey:" + entry.pid
                  width: parent.width
                  visible: text !== ""
                  text: String(entry.modelData.keyText || "")
                  color: entry.missingKey ? ShellTheme.Color.urgent : root.dim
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

                Button {
                  objectName: "addKey:" + entry.pid
                  anchors.verticalCenter: parent.verticalCenter
                  visible: String(entry.modelData.keyState) !== "ok"
                  text: entry.missingKey ? "Add key" : "Key"
                  iconText: "󰌆"
                  bordered: true
                  selected: entry.keyHelpOpen
                  tooltipText: "Where the API key for " + entry.modelData.label + " goes"
                  onClicked: root.openKeyHelp = root.toggled(root.openKeyHelp, entry.pid)
                }

                Button {
                  objectName: "providerSettings:" + entry.pid
                  anchors.verticalCenter: parent.verticalCenter
                  visible: !entry.configured && entry.settingsKeys.length > 0
                  text: "Settings"
                  bordered: true
                  selected: entry.settingsOpen
                  tooltipText: "Change " + entry.modelData.label + "'s settings without switching to it"
                  onClicked: root.openSettings = root.toggled(root.openSettings, entry.pid)
                }

                Text {
                  objectName: "providerCurrent:" + entry.pid
                  anchors.verticalCenter: parent.verticalCenter
                  visible: entry.configured
                  text: "current"
                  color: ShellTheme.Color.accent
                  font.family: Style.font.family
                  font.pixelSize: Style.font.caption
                  font.bold: true
                }
              }
            }

            // Where the key goes.
            Column {
              objectName: "keyHelp:" + entry.pid
              visible: entry.keyHelpOpen
              width: parent.width
              leftPadding: Style.spacing.controlPaddingX
              spacing: Style.spacing.xxs

              Text {
                width: parent.width - parent.leftPadding
                text: root.keyHelpText(entry.modelData)
                color: root.dim
                font.family: Style.font.family
                font.pixelSize: Style.font.caption
                wrapMode: Text.WordWrap
              }

              Item {
                visible: root.hasKeyFile(entry.modelData) && !entry.canSaveKey
                width: parent.width - parent.leftPadding
                implicitHeight: Math.max(keyCommandText.implicitHeight, copyKeyCommand.implicitHeight)

                TextEdit {
                  id: keyCommandText
                  objectName: "keyCommand:" + entry.pid
                  anchors.left: parent.left
                  anchors.right: copyKeyCommand.left
                  anchors.rightMargin: Style.spacing.controlGap
                  anchors.verticalCenter: parent.verticalCenter
                  readOnly: true
                  selectByMouse: true
                  wrapMode: TextEdit.WrapAnywhere
                  text: root.keyCommand(entry.modelData)
                  color: ShellTheme.Color.foreground
                  selectionColor: Util.alpha(ShellTheme.Color.accent, 0.35)
                  font.family: Style.font.family
                  font.pixelSize: Style.font.caption
                }

                Button {
                  id: copyKeyCommand
                  objectName: "copyKeyCommand:" + entry.pid
                  anchors.right: parent.right
                  anchors.verticalCenter: parent.verticalCenter
                  text: "Copy"
                  iconText: "󰆏"
                  bordered: true
                  onClicked: root.copyRequested(keyCommandText.text, "key:" + entry.pid)
                }
              }

              // Paste the key and save it with `voxtype keys set`.
              Row {
                visible: entry.canSaveKey
                spacing: Style.spacing.controlGap

                TextField {
                  id: keyField
                  objectName: "keyField:" + entry.pid
                  width: Style.space(320)
                  password: true
                  placeholderText: "Paste the " + entry.modelData.label + " API key"
                  onActiveFocusChanged: root.editorFocusChanged(activeFocus)
                  onAccepted: keySave.clicked()
                  Keys.onEscapePressed: function(event) { keyField.text = ""; keyField.focus = false; event.accepted = true }
                }

                Button {
                  id: keySave
                  objectName: "keySave:" + entry.pid
                  anchors.verticalCenter: keyField.verticalCenter
                  text: root.keySaving === entry.keyTarget ? "Saving" : "Save key"
                  bordered: true
                  enabled: keyField.text.trim() !== "" && root.keySaving === ""
                  onClicked: {
                    var value = keyField.text.trim()
                    // The field never keeps the key once it is handed over.
                    keyField.text = ""
                    if (value !== "") root.saveKeyRequested(entry.keyTarget, value)
                  }
                }
              }

              Text {
                objectName: "keyNotice:" + entry.pid
                visible: text !== ""
                width: parent.width - parent.leftPadding
                text: root.keyNotices[entry.keyTarget] || ""
                color: ShellTheme.Color.foreground
                font.family: Style.font.family
                font.pixelSize: Style.font.caption
                wrapMode: Text.WordWrap
              }

              Text {
                objectName: "keyError:" + entry.pid
                visible: text !== ""
                width: parent.width - parent.leftPadding
                text: root.keyErrors[entry.keyTarget] || ""
                color: ShellTheme.Color.urgent
                font.family: Style.font.family
                font.pixelSize: Style.font.caption
                wrapMode: Text.WordWrap
              }

              Text {
                visible: root.copyNotice !== "" && root.copyNoticeToken === "key:" + entry.pid
                width: parent.width - parent.leftPadding
                text: root.copyNotice
                color: root.dim
                font.family: Style.font.family
                font.pixelSize: Style.font.caption
                wrapMode: Text.WordWrap
              }
            }

            // The provider's own settings, inline.
            Column {
              objectName: "providerSettingsRows:" + entry.pid
              visible: entry.settingsOpen && entry.settingsKeys.length > 0
              width: parent.width
              leftPadding: Style.spacing.lg
              spacing: Style.spacing.md

              Repeater {
                model: entry.settingsOpen ? entry.settingsKeys : []

                SettingDelegate {
                  required property var modelData
                  width: parent.width - parent.leftPadding
                  spec: modelData
                  choices: root.choicesFor(String(modelData.key))
                  errorText: root.errors[String(modelData.key)] || ""
                  onSetRequested: function(key, value) { root.setRequested(key, value) }
                  onUnsetRequested: function(key) { root.unsetRequested(key) }
                  onEditorFocusChanged: function(active) { root.editorFocusChanged(active) }
                }
              }
            }
          }
        }
      }
    }
  }

  // Which Copy the notice is about; the panel sets it with the notice.
  property string copyNoticeToken: ""
}
