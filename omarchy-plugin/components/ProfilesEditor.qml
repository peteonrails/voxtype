import QtQuick
import QtQuick.Controls
import qs.Commons
import qs.Commons as ShellTheme
import qs.Ui

// The Profiles section: one card per `[profiles.<name>]`, each choosing the
// engine its recordings use (Local, Cloud or one engine), with optional
// model, language and streaming overrides, and saying which shortcut starts
// it.
//
// A profile is reached through `voxtype record start --profile <name>`, so
// the card shows that command, any Hyprland binding that already runs it,
// and an example binding to copy. Every change goes out through the panel's
// `config set` queue; this file writes nothing itself.
Item {
  id: root

  // `profiles` from `config schema --json`: name -> table.
  property var profiles: ({})
  // [{ value, label }] for the engine picker, "" first (follow the flipper).
  property var engineOptions: []
  // The engine a new profile is created with: the setup dictation is not
  // using, since a second shortcut for the other setup is the common case.
  property string newProfileEngine: "cloud"
  // function(engineValue) -> [{ value, label }] of that engine's models, or
  // [] when it has no catalog (a cloud engine, or an unknown name).
  property var modelOptionsFor: function(engine) { return [] }
  // profile name -> [{ keys, where }] from the Hyprland config.
  property var bindings: ({})
  // The Hyprland config is Lua (Omarchy's bindings.lua), so the example
  // binding is an `o.bind` call rather than hyprland.conf's `bind =`.
  property bool luaBindings: false
  // key -> message from the last failed write.
  property var errors: ({})
  // key -> the warning the last write printed, such as a profile on Cloud
  // with no cloud engine set up. The write itself worked.
  property var warnings: ({})
  // A CLI without `config rename-profile` gets no Rename button.
  property bool canRename: true
  property bool busy: false
  property string copyNotice: ""
  property string copyNoticeToken: ""

  signal setRequested(string key, var value)
  signal unsetRequested(string key)
  signal createRequested(string name, string engine)
  signal renameRequested(string from, string to)
  signal deleteRequested(string name)
  signal copyRequested(string text, string token)
  signal editorFocusChanged(bool active)

  readonly property color dim: Qt.darker(ShellTheme.Color.foreground, 1.5)

  readonly property var names: {
    var out = []
    for (var name in root.profiles) out.push(String(name))
    out.sort()
    return out
  }

  // Bare TOML keys only, so the name needs no quoting on the command line or
  // in config.toml.
  function nameProblem(name, except) {
    var n = String(name || "").trim()
    if (n === "") return "Give the profile a name."
    if (!/^[A-Za-z0-9_-]+$/.test(n)) return "Use letters, digits, - and _ only."
    if (n !== except && root.profiles[n] !== undefined) return "A profile named " + n + " already exists."
    return ""
  }

  function fieldKey(name, field) {
    return "profiles." + name + "." + field
  }

  function shellArg(s) {
    var v = String(s || "")
    if (/^[A-Za-z0-9_./:@%+=,-]+$/.test(v)) return v
    return "'" + v.replace(/'/g, "'\\''") + "'"
  }

  function luaString(s) {
    return "\"" + String(s || "")
      .replace(/\\/g, "\\\\")
      .replace(/"/g, "\\\"")
      .replace(/\n/g, "\\n")
      .replace(/\r/g, "\\r") + "\""
  }

  function startCommand(name) {
    return "voxtype record start --profile " + root.shellArg(name)
  }

  function hyprExample(name) {
    var cmd = root.startCommand(name)
    if (root.luaBindings)
      return "o.bind(\"SUPER + CTRL + V\", " + root.luaString("Voxtype " + name + " (start)") + ", " + root.luaString(cmd) + ")\n"
        + "o.bind(\"SUPER + CTRL + V\", " + root.luaString("Voxtype " + name + " (stop)") + ", \"voxtype record stop\", { release = true })"
    return "bind = SUPER CTRL, V, exec, " + cmd + "\n"
      + "bindr = SUPER CTRL, V, exec, voxtype record stop"
  }

  function linesFor(map, name) {
    var prefix = "profiles." + name
    var lines = []
    for (var k in map)
      if ((k === prefix || k.indexOf(prefix + ".") === 0) && map[k]) lines.push(String(map[k]))
    return lines.join("\n")
  }

  function errorFor(name) { return root.linesFor(root.errors, name) }
  function warningFor(name) { return root.linesFor(root.warnings, name) }

  implicitHeight: column.implicitHeight

  Column {
    id: column
    anchors.left: parent.left
    anchors.right: parent.right
    spacing: Style.spacing.panelGap

    Column {
      width: parent.width
      spacing: Style.spacing.xxs

      PanelSectionHeader { text: "PROFILES" }

      Text {
        width: parent.width
        text: "A profile is a second way to dictate, started from its own shortcut. It can use the other setup (Cloud while plain dictation is Local, or the reverse) or one engine, with its own model, language and streaming."
        color: root.dim
        font.family: Style.font.family
        font.pixelSize: Style.font.caption
        wrapMode: Text.WordWrap
      }
    }

    // ------------------------------------------------------------ new profile
    BorderSurface {
      id: createCard
      objectName: "profileCreate"
      width: parent.width
      implicitHeight: createBody.implicitHeight + contentTopInset + contentBottomInset
      height: implicitHeight
      color: Util.alpha(ShellTheme.Color.foreground, 0.04)
      radius: Style.cornerRadius
      borderSpec: Border.flat(Util.alpha(ShellTheme.Color.foreground, 0.10), 1)
      padding: Style.spacing.rowPaddingX

      property string problem: ""

      Column {
        id: createBody
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: parent.top
        anchors.topMargin: createCard.contentTopInset
        anchors.leftMargin: createCard.contentLeftInset
        anchors.rightMargin: createCard.contentRightInset
        spacing: Style.spacing.md

        Row {
          width: parent.width
          spacing: Style.spacing.controlGap

          TextField {
            id: newName
            objectName: "profileNewName"
            width: parent.width - newEngine.width - addButton.width - parent.spacing * 2
            placeholderText: "New profile name, such as code or meeting"
            onActiveFocusChanged: root.editorFocusChanged(activeFocus)
            onAccepted: addButton.clicked()
            Keys.onEscapePressed: function(event) { newName.focus = false; event.accepted = true }
          }

          Dropdown {
            id: newEngine
            objectName: "profileNewEngine"
            width: Style.spacing.dropdownWidth
            showLabel: false
            options: {
              var out = []
              for (var i = 0; i < root.engineOptions.length; i++)
                if (String(root.engineOptions[i].value) !== "") out.push(root.engineOptions[i])
              return out
            }
            value: root.newProfileEngine
            onChanged: function(next) { newEngine.value = next }
          }

          Button {
            id: addButton
            objectName: "profileAdd"
            text: "Add profile"
            iconText: "󰐕"
            bordered: true
            enabled: !root.busy
            onClicked: {
              var name = newName.text.trim()
              createCard.problem = root.nameProblem(name, "")
              if (createCard.problem !== "") return
              root.createRequested(name, newEngine.value)
              newName.text = ""
              newEngine.value = Qt.binding(function() { return root.newProfileEngine })
            }
          }
        }

        Text {
          objectName: "profileCreateProblem"
          visible: createCard.problem !== ""
          width: parent.width
          text: createCard.problem
          color: ShellTheme.Color.urgent
          font.family: Style.font.family
          font.pixelSize: Style.font.caption
          wrapMode: Text.WordWrap
        }
      }
    }

    Text {
      visible: root.names.length === 0
      width: parent.width
      text: "No profiles yet."
      color: root.dim
      font.family: Style.font.family
      font.pixelSize: Style.font.bodySmall
    }

    // ------------------------------------------------------------ one per profile
    Repeater {
      model: root.names

      BorderSurface {
        id: card
        required property var modelData
        readonly property string name: String(modelData)
        readonly property var profile: root.profiles[card.name] || ({})
        readonly property string engineValue: card.profile.engine ? String(card.profile.engine) : ""
        readonly property var modelChoices: root.modelOptionsFor(card.engineValue)
        readonly property string modelValue: card.profile.model ? String(card.profile.model) : ""
        readonly property string languageValue: card.profile.language ? String(card.profile.language) : ""
        readonly property string streamingValue: card.profile.streaming === true ? "on"
          : card.profile.streaming === false ? "off" : ""
        readonly property var boundBy: root.bindings[card.name] || []
        property bool renaming: false
        property bool confirmingDelete: false
        property string renameProblem: ""

        objectName: "profile:" + card.name
        width: parent.width
        implicitHeight: cardBody.implicitHeight + contentTopInset + contentBottomInset
        height: implicitHeight
        color: Util.alpha(ShellTheme.Color.foreground, 0.04)
        radius: Style.cornerRadius
        borderSpec: Border.flat(Util.alpha(ShellTheme.Color.foreground, 0.10), 1)
        padding: Style.spacing.rowPaddingX

        Column {
          id: cardBody
          anchors.left: parent.left
          anchors.right: parent.right
          anchors.top: parent.top
          anchors.topMargin: card.contentTopInset
          anchors.leftMargin: card.contentLeftInset
          anchors.rightMargin: card.contentRightInset
          spacing: Style.spacing.md

          // Name, Rename, Delete.
          Item {
            width: parent.width
            implicitHeight: Math.max(nameText.implicitHeight, headerActions.implicitHeight, renameRow.implicitHeight)

            Text {
              id: nameText
              visible: !card.renaming
              anchors.left: parent.left
              anchors.verticalCenter: parent.verticalCenter
              text: card.name
              color: ShellTheme.Color.foreground
              font.family: Style.font.family
              font.pixelSize: Style.font.title
              font.bold: true
            }

            Row {
              id: renameRow
              visible: card.renaming
              anchors.left: parent.left
              anchors.verticalCenter: parent.verticalCenter
              spacing: Style.spacing.controlGap

              TextField {
                id: renameField
                objectName: "profileRenameField:" + card.name
                width: Style.space(200)
                text: card.name
                onActiveFocusChanged: root.editorFocusChanged(activeFocus)
                onAccepted: renameSave.clicked()
                Keys.onEscapePressed: function(event) { card.renaming = false; event.accepted = true }
              }
              Button {
                id: renameSave
                objectName: "profileRenameSave:" + card.name
                text: "Save"
                bordered: true
                enabled: !root.busy
                onClicked: {
                  var next = renameField.text.trim()
                  if (next === card.name) { card.renaming = false; return }
                  card.renameProblem = root.nameProblem(next, card.name)
                  if (card.renameProblem !== "") return
                  card.renaming = false
                  root.renameRequested(card.name, next)
                }
              }
              Button {
                text: "Cancel"
                onClicked: { card.renaming = false; card.renameProblem = "" }
              }
            }

            Row {
              id: headerActions
              anchors.right: parent.right
              anchors.verticalCenter: parent.verticalCenter
              spacing: Style.spacing.controlGap
              visible: !card.renaming

              Button {
                objectName: "profileRename:" + card.name
                visible: !card.confirmingDelete && root.canRename
                text: "Rename"
                iconText: "󰏫"
                bordered: true
                enabled: !root.busy
                onClicked: {
                  renameField.text = card.name
                  card.renameProblem = ""
                  card.renaming = true
                  renameField.forceActiveFocus()
                }
              }
              Button {
                objectName: "profileDelete:" + card.name
                visible: !card.confirmingDelete
                text: "Delete"
                iconText: "󰆴"
                bordered: true
                enabled: !root.busy
                onClicked: card.confirmingDelete = true
              }
              Text {
                visible: card.confirmingDelete
                anchors.verticalCenter: parent.verticalCenter
                text: "Delete " + card.name + "?"
                color: ShellTheme.Color.urgent
                font.family: Style.font.family
                font.pixelSize: Style.font.bodySmall
              }
              Button {
                objectName: "profileDeleteConfirm:" + card.name
                visible: card.confirmingDelete
                text: "Delete"
                bordered: true
                foreground: ShellTheme.Color.urgent
                onClicked: { card.confirmingDelete = false; root.deleteRequested(card.name) }
              }
              Button {
                visible: card.confirmingDelete
                text: "Keep"
                onClicked: card.confirmingDelete = false
              }
            }
          }

          Text {
            visible: card.renameProblem !== ""
            width: parent.width
            text: card.renameProblem
            color: ShellTheme.Color.urgent
            font.family: Style.font.family
            font.pixelSize: Style.font.caption
            wrapMode: Text.WordWrap
          }

          // Engine
          ProfileField {
            width: parent.width
            label: "Engine"
            help: "Local or Cloud follows that setup, so changing the setup changes this profile too. An engine name pins that engine."
            Dropdown {
              id: engineDropdown
              objectName: "profileEngine:" + card.name
              width: Style.spacing.dropdownWidth
              showLabel: false
              options: root.engineOptions
              value: card.engineValue
              enabled: !root.busy
              onChanged: function(next) {
                engineDropdown.value = Qt.binding(function() { return card.engineValue })
                if (next === card.engineValue) return
                if (next === "") root.unsetRequested(root.fieldKey(card.name, "engine"))
                else root.setRequested(root.fieldKey(card.name, "engine"), next)
              }
            }
          }

          // Model
          ProfileField {
            width: parent.width
            label: "Model"
            help: card.modelChoices.length > 0 ? "Default uses the model the engine is set up with."
              : "Default uses the model the engine is set up with. Type a model name to override it."
            Dropdown {
              id: modelDropdown
              objectName: "profileModel:" + card.name
              visible: card.modelChoices.length > 0
              width: Style.spacing.dropdownWidth
              showLabel: false
              options: {
                var out = [{ value: "", label: "Default" }]
                for (var i = 0; i < card.modelChoices.length; i++) out.push(card.modelChoices[i])
                // Keep a model the catalog no longer lists on screen.
                var known = card.modelValue === ""
                for (var j = 0; j < card.modelChoices.length; j++)
                  if (String(card.modelChoices[j].value) === card.modelValue) known = true
                if (!known) out.push({ value: card.modelValue, label: card.modelValue })
                return out
              }
              value: card.modelValue
              enabled: !root.busy
              onChanged: function(next) {
                modelDropdown.value = Qt.binding(function() { return card.modelValue })
                if (next === card.modelValue) return
                if (next === "") root.unsetRequested(root.fieldKey(card.name, "model"))
                else root.setRequested(root.fieldKey(card.name, "model"), next)
              }
            }
            TextField {
              id: modelField
              objectName: "profileModelText:" + card.name
              visible: card.modelChoices.length === 0
              width: Style.spacing.dropdownWidth
              text: card.modelValue
              placeholderText: "Default"
              onActiveFocusChanged: root.editorFocusChanged(activeFocus)
              onEditingFinished: {
                var next = modelField.text.trim()
                if (next === card.modelValue) return
                if (next === "") root.unsetRequested(root.fieldKey(card.name, "model"))
                else root.setRequested(root.fieldKey(card.name, "model"), next)
              }
            }
          }

          // Language
          ProfileField {
            width: parent.width
            label: "Language"
            help: "A language code such as en or cs, or auto. Default uses the engine's language."
            TextField {
              id: languageField
              objectName: "profileLanguage:" + card.name
              width: Style.spacing.dropdownWidth
              text: card.languageValue
              placeholderText: "Default"
              onActiveFocusChanged: root.editorFocusChanged(activeFocus)
              onEditingFinished: {
                var next = languageField.text.trim()
                if (next === card.languageValue) return
                if (next === "") root.unsetRequested(root.fieldKey(card.name, "language"))
                else root.setRequested(root.fieldKey(card.name, "language"), next)
              }
            }
          }

          // Streaming
          ProfileField {
            width: parent.width
            label: "Streaming"
            help: "Types text while you speak, on engines that stream. Default uses the engine's setting."
            Row {
              objectName: "profileStreaming:" + card.name
              spacing: Style.spacing.xxs
              Repeater {
                model: [{ value: "", label: "Default" }, { value: "on", label: "On" }, { value: "off", label: "Off" }]
                Button {
                  required property var modelData
                  objectName: "profileStreaming:" + card.name + ":" + (modelData.value || "default")
                  text: modelData.label
                  bordered: true
                  selected: card.streamingValue === modelData.value
                  enabled: !root.busy
                  onClicked: {
                    if (card.streamingValue === modelData.value) return
                    var key = root.fieldKey(card.name, "streaming")
                    if (modelData.value === "") root.unsetRequested(key)
                    else root.setRequested(key, modelData.value === "on")
                  }
                }
              }
            }
          }

          Text {
            objectName: "profileWarning:" + card.name
            visible: text !== ""
            width: parent.width
            text: root.warningFor(card.name)
            color: ShellTheme.Color.foreground
            font.family: Style.font.family
            font.pixelSize: Style.font.caption
            wrapMode: Text.WordWrap
          }

          Text {
            objectName: "profileError:" + card.name
            visible: text !== ""
            width: parent.width
            text: root.errorFor(card.name)
            color: ShellTheme.Color.urgent
            font.family: Style.font.family
            font.pixelSize: Style.font.caption
            wrapMode: Text.WordWrap
          }

          PanelSeparator {}

          // How it is started.
          Column {
            width: parent.width
            spacing: Style.spacing.xxs

            PanelSectionHeader { text: "SHORTCUT" }

            Text {
              objectName: "profileBinding:" + card.name
              width: parent.width
              text: {
                if (card.boundBy.length === 0)
                  return "No Hyprland binding starts this profile yet. Add one like this to "
                    + (root.luaBindings ? "~/.config/hypr/bindings.lua:" : "your Hyprland config:")
                var parts = []
                for (var i = 0; i < card.boundBy.length; i++)
                  parts.push(card.boundBy[i].keys + "  (" + card.boundBy[i].where + ")")
                return "Started by " + parts.join(", ")
              }
              color: card.boundBy.length === 0 ? root.dim : ShellTheme.Color.foreground
              font.family: Style.font.family
              font.pixelSize: Style.font.caption
              wrapMode: Text.WordWrap
            }

            Item {
              width: parent.width
              implicitHeight: Math.max(exampleText.implicitHeight, copyExample.implicitHeight)

              TextEdit {
                id: exampleText
                objectName: "profileExample:" + card.name
                anchors.left: parent.left
                anchors.right: copyExample.left
                anchors.rightMargin: Style.spacing.controlGap
                anchors.verticalCenter: parent.verticalCenter
                readOnly: true
                selectByMouse: true
                wrapMode: TextEdit.WrapAnywhere
                text: root.hyprExample(card.name)
                color: ShellTheme.Color.foreground
                selectionColor: Util.alpha(ShellTheme.Color.accent, 0.35)
                font.family: Style.font.family
                font.pixelSize: Style.font.caption
              }

              Button {
                id: copyExample
                objectName: "profileCopy:" + card.name
                anchors.right: parent.right
                anchors.verticalCenter: parent.verticalCenter
                text: "Copy"
                iconText: "󰆏"
                bordered: true
                tooltipText: root.luaBindings ? "Copy an o.bind push-to-talk pair for bindings.lua"
                  : "Copy a Hyprland push-to-talk binding for this profile"
                onClicked: root.copyRequested(exampleText.text, "profile:" + card.name)
              }
            }

            Text {
              visible: root.copyNoticeToken === "profile:" + card.name && root.copyNotice !== ""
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
  }

  // A label and help on the left, the control on the right. An inline
  // component has its own scope, so it names its colors rather than reading
  // the editor's.
  component ProfileField: Item {
    id: field
    property string label: ""
    property string help: ""
    default property alias control: slot.data
    implicitHeight: Math.max(fieldText.implicitHeight, slot.implicitHeight)

    Column {
      id: fieldText
      anchors.left: parent.left
      anchors.right: slot.left
      anchors.rightMargin: Style.spacing.controlGap
      anchors.verticalCenter: parent.verticalCenter
      spacing: 0

      Text {
        text: field.label
        color: ShellTheme.Color.foreground
        font.family: Style.font.family
        font.pixelSize: Style.font.body
      }
      Text {
        width: parent.width
        text: field.help
        color: Qt.darker(ShellTheme.Color.foreground, 1.5)
        font.family: Style.font.family
        font.pixelSize: Style.font.caption
        wrapMode: Text.WordWrap
      }
    }

    // A Row sizes itself to its visible children, so a field holding two
    // alternative controls (the model picker or its text field) is as wide
    // as the one on screen.
    Row {
      id: slot
      anchors.right: parent.right
      anchors.verticalCenter: parent.verticalCenter
    }
  }
}
