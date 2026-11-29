import QtQuick
import qs.Commons
import qs.Commons as ShellTheme
import qs.Ui

// The Build page: which voxtype build is installed and what it can run.
// Read-only. The TUI's Build page lists the builds on disk and switches
// between them, which needs a JSON inventory no CLI offers yet, so switching
// is handed to `voxtype configure`.
Item {
  id: root

  property string voxtypeVersion: ""
  property string daemonVersionLabel: ""
  property string accelState: ""
  property string accelBackend: ""
  property string accelEvidence: ""
  // Local engines this voxtype knows, and name -> compiled from `info engines`.
  property var engineChoices: []
  property var engineAvailability: ({})
  property var engineLabel: function(name) { return name }

  signal openTuiRequested()

  readonly property color dim: Qt.darker(ShellTheme.Color.foreground, 1.5)

  readonly property string accelText: {
    if (root.accelState === "gpu") return "GPU" + (root.accelBackend !== "" ? " (" + root.backendLabel(root.accelBackend) + ")" : "")
    if (root.accelState === "cpu-fallback") return "CPU: the GPU was asked for but not used"
    if (root.accelState === "cpu-only") return "CPU (this build has no GPU support)"
    if (root.accelState === "not-running") return "Not known while voxtype is stopped"
    return "Not known"
  }

  function backendLabel(name) {
    var known = { vulkan: "Vulkan", cuda: "CUDA", migraphx: "MIGraphX", metal: "Metal" }
    return known[name] || String(name)
  }

  readonly property var engineRows: {
    var out = []
    for (var i = 0; i < root.engineChoices.length; i++) {
      var name = String(root.engineChoices[i])
      if (root.engineAvailability[name] === undefined) continue
      out.push({ name: name, compiled: root.engineAvailability[name] === true })
    }
    return out
  }

  implicitHeight: body.implicitHeight

  Column {
    id: body
    objectName: "buildPage"
    anchors.left: parent.left
    anchors.right: parent.right
    spacing: Style.spacing.panelGap

    Repeater {
      model: [
        { label: "Version", value: root.voxtypeVersion !== "" ? root.voxtypeVersion : "Not known" },
        { label: "Running", value: root.daemonVersionLabel !== "" ? root.daemonVersionLabel : "Not known" },
        { label: "Runs on", value: root.accelText }
      ]

      Item {
        required property var modelData
        width: body.width
        implicitHeight: Math.max(factLabel.implicitHeight, factValue.implicitHeight) + Style.spacing.sm * 2

        Text {
          id: factLabel
          anchors.left: parent.left
          anchors.leftMargin: Style.spacing.md
          anchors.verticalCenter: parent.verticalCenter
          width: Style.space(200)
          text: modelData.label
          color: ShellTheme.Color.foreground
          font.family: Style.font.family
          font.pixelSize: Style.font.body
        }

        Text {
          id: factValue
          anchors.left: factLabel.right
          anchors.right: parent.right
          anchors.verticalCenter: parent.verticalCenter
          text: modelData.value
          color: root.dim
          font.family: Style.font.family
          font.pixelSize: Style.font.body
          wrapMode: Text.WordWrap
        }
      }
    }

    PanelSectionHeader { text: "Engines in this build" }

    Repeater {
      model: root.engineRows

      Item {
        required property var modelData
        width: body.width
        implicitHeight: engineName.implicitHeight + Style.spacing.xs * 2

        Text {
          id: engineName
          anchors.left: parent.left
          anchors.leftMargin: Style.spacing.md
          anchors.verticalCenter: parent.verticalCenter
          width: Style.space(200)
          text: root.engineLabel(modelData.name)
          color: ShellTheme.Color.foreground
          font.family: Style.font.family
          font.pixelSize: Style.font.body
        }

        Text {
          anchors.left: engineName.right
          anchors.verticalCenter: parent.verticalCenter
          text: modelData.compiled ? "In this build" : "Not in this build"
          color: modelData.compiled ? ShellTheme.Color.foreground : root.dim
          font.family: Style.font.family
          font.pixelSize: Style.font.body
        }
      }
    }

    Text {
      width: parent.width
      text: "Package installs ship several builds: Whisper or the other engines, each for the processor or a graphics card. voxtype configure lists the ones on this computer and switches between them."
      color: root.dim
      font.family: Style.font.family
      font.pixelSize: Style.font.caption
      wrapMode: Text.WordWrap
    }

    Button {
      objectName: "buildOpenTui"
      text: "Switch build in the terminal"
      iconText: "󰆍"
      bordered: true
      onClicked: root.openTuiRequested()
    }
  }
}
