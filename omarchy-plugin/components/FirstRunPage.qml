import QtQuick
import qs.Commons
import qs.Commons as ShellTheme
import qs.Ui

// What the panel opens on when voxtype cannot dictate yet: no local model on
// disk and no cloud setup. `setup first-run --json` decides that; this page
// offers the two ways out, the same two the daemon's notice offers.
//
//   Download a model  `setup first-run --download`: the recommended model
//                     for this computer, with progress, made the local setup.
//   Use the cloud     the Engine section's cloud setup.
//
// `leadingChoice` is an empty slot above the two choices, for an entry a
// build may add later. Nothing fills it here.
Item {
  id: root

  // The `setup first-run --json` object.
  property var status: null
  property bool downloading: false
  property real downloadPct: -1
  property string downloadFile: ""
  property bool downloadCancelling: false
  // Another download (a catalog row, an upgrade) holds the one slot.
  property bool otherDownloadBusy: false
  property string errorText: ""
  property var formatBytes: function(n) { return "" }
  // The engine's name for people ("Parakeet"), from the panel.
  property var engineLabel: function(name) { return name }
  property var recommendInfo: null
  property string selectedLanguage: ""

  property Component leadingChoice: null

  signal downloadRequested()
  signal cancelRequested()
  signal localRequested()
  signal cloudRequested()
  signal laterRequested()
  signal languageSelected(string code)
  signal calibrateRequested()

  readonly property color dim: Qt.darker(ShellTheme.Color.foreground, 1.5)
  readonly property var recommended: root.status && root.status.recommended ? root.status.recommended : null
  readonly property string recommendedName: root.recommended ? String(root.recommended.model || "") : ""
  readonly property string recommendedEngine: root.recommended ? String(root.recommended.engine || "") : ""
  readonly property string recommendedSize: root.recommended && root.recommended.download_bytes
    ? root.formatBytes(root.recommended.download_bytes) : ""
  readonly property var languageOptions: {
    var raw = root.recommendInfo ? root.recommendInfo.languages : null
    if (!raw || raw.length === undefined) return []
    var out = []
    for (var i = 0; i < raw.length; i++) {
      var l = raw[i]
      if (!l || !l.code) continue
      var code = String(l.code)
      var name = String(l.name || code)
      var nat = String(l.native_name || "")
      var lbl = (nat !== "" && nat !== name) ? (name + " — " + nat + " (" + code + ")") : (name + " (" + code + ")")
      out.push({ value: code, label: lbl })
    }
    return out
  }
  readonly property var recommendRec: (root.recommendInfo && root.recommendInfo.recommendation)
    ? root.recommendInfo.recommendation : root.recommendInfo
  readonly property string activeLanguage: root.selectedLanguage !== "" ? root.selectedLanguage
    : (root.recommendRec && root.recommendRec.requested_language ? String(root.recommendRec.requested_language) : "auto")

  Flickable {
    anchors.fill: parent
    contentHeight: page.implicitHeight
    clip: true
    boundsBehavior: Flickable.StopAtBounds

    Column {
      id: page
      objectName: "firstRunPage"
      anchors.horizontalCenter: parent.horizontalCenter
      width: Math.min(parent.width, Style.space(620))
      spacing: Style.spacing.panelGap
      topPadding: Style.spacing.xxl

      Column {
        width: parent.width
        spacing: Style.spacing.xxs

        Text {
          width: parent.width
          text: "Set up dictation"
          color: ShellTheme.Color.foreground
          font.family: Style.font.family
          font.pixelSize: Style.font.title
          font.bold: true
        }

        Text {
          width: parent.width
          text: "Voxtype needs a speech model on this computer or a cloud provider before it can dictate. You can set up the other one later, and switch between them at any time."
          color: root.dim
          font.family: Style.font.family
          font.pixelSize: Style.font.bodySmall
          wrapMode: Text.WordWrap
        }
      }

      Loader {
        objectName: "firstRunLeadingSlot"
        width: parent.width
        active: root.leadingChoice !== null
        visible: active
        sourceComponent: root.leadingChoice
      }

      // ------------------------------------------------------- language
      ChoiceCard {
        objectName: "firstRunLanguageCard"
        visible: root.languageOptions.length > 0
        width: parent.width
        heading: "DICTATION LANGUAGE"
        title: "Choose your primary language"
        detail: root.recommendRec && root.recommendRec.primary
          ? ("Matched to your hardware (" + String(root.recommendRec.device_tier || "auto")
             + " · " + String(root.recommendRec.primary.backend || "") + ").")
          : "Pick a language to tailor the recommended local speech model for your hardware."

        Dropdown {
          id: languageDropdown
          objectName: "firstRunLanguage"
          width: Math.min(parent.width, Style.space(320))
          showLabel: false
          options: root.languageOptions
          enabled: !root.downloading
          value: root.activeLanguage
          onChanged: function(next) {
            languageDropdown.value = Qt.binding(function() { return root.activeLanguage })
            if (next !== root.activeLanguage) root.languageSelected(next)
          }
        }
      }

      // ------------------------------------------------------- download
      ChoiceCard {
        objectName: "firstRunDownloadCard"
        width: parent.width
        heading: "ON THIS COMPUTER"
        title: {
          var name = root.recommendedEngine !== "" ? root.engineLabel(root.recommendedEngine) : "The recommended model"
          return root.recommendedSize !== "" ? (name + " · " + root.recommendedSize) : name
        }
        detail: {
          var why = root.recommended && root.recommended.reason ? String(root.recommended.reason) + " " : ""
          return why + "Your audio never leaves this computer."
        }

        Item {
          width: parent.width
          implicitHeight: Math.max(downloadRow.implicitHeight, progress.implicitHeight)

          Row {
            id: downloadRow
            visible: !root.downloading
            anchors.left: parent.left
            spacing: Style.spacing.controlGap

            Button {
              id: downloadButton
              objectName: "firstRunDownload"
              text: "Download and use"
              iconText: "󰇚"
              bordered: true
              enabled: !root.otherDownloadBusy
              opacity: root.otherDownloadBusy ? 0.45 : 1.0
              tooltipText: root.recommendedName !== "" ? "Download " + root.recommendedName : "Download the recommended model"
              onClicked: root.downloadRequested()
            }

            Button {
              objectName: "firstRunChooseOtherModel"
              text: "Choose another model"
              bordered: false
              enabled: !root.downloading
              onClicked: root.localRequested()
            }

            Button {
              objectName: "firstRunCalibrate"
              text: "Calibrate voice"
              bordered: false
              enabled: !root.downloading
              tooltipText: "Compare local models using your voice and microphone"
              onClicked: root.calibrateRequested()
            }
          }

          DownloadProgress {
            id: progress
            objectName: "firstRunProgress"
            anchors.left: parent.left
            visible: root.downloading
            pct: root.downloadPct
            file: root.downloadFile
            cancelling: root.downloadCancelling
            onCancelRequested: root.cancelRequested()
          }
        }

        Text {
          objectName: "firstRunError"
          visible: root.errorText !== ""
          width: parent.width
          text: root.errorText
          color: ShellTheme.Color.urgent
          font.family: Style.font.family
          font.pixelSize: Style.font.caption
          wrapMode: Text.WordWrap
        }
      }

      // ------------------------------------------------------- cloud
      ChoiceCard {
        objectName: "firstRunCloudCard"
        width: parent.width
        heading: "IN THE CLOUD"
        title: "A cloud speech provider"
        detail: "Nothing to download. Pick a provider and add its key."

        Button {
          objectName: "firstRunCloud"
          text: "Pick a provider and add its key"
          iconText: "󰅟"
          bordered: true
          enabled: !root.downloading
          onClicked: root.cloudRequested()
        }
      }

      Button {
        objectName: "firstRunLater"
        anchors.horizontalCenter: parent.horizontalCenter
        text: "Choose later"
        enabled: !root.downloading
        tooltipText: "Show all settings. This page comes back until dictation is set up."
        onClicked: root.laterRequested()
      }
    }
  }

  component ChoiceCard: BorderSurface {
    id: choice
    property string heading: ""
    property string title: ""
    property string detail: ""
    default property alias actions: actionsColumn.data

    implicitHeight: choiceBody.implicitHeight + contentTopInset + contentBottomInset
    height: implicitHeight
    color: Util.alpha(ShellTheme.Color.foreground, 0.04)
    radius: Style.cornerRadius
    borderSpec: Border.flat(Util.alpha(ShellTheme.Color.accent, 0.35), Math.max(1, Style.normalBorderWidth))
    padding: Style.spacing.panelPadding

    Column {
      id: choiceBody
      anchors.left: parent.left
      anchors.right: parent.right
      anchors.top: parent.top
      anchors.topMargin: choice.contentTopInset
      anchors.leftMargin: choice.contentLeftInset
      anchors.rightMargin: choice.contentRightInset
      spacing: Style.spacing.md

      PanelSectionHeader { text: choice.heading }

      Text {
        width: parent.width
        text: choice.title
        color: ShellTheme.Color.foreground
        font.family: Style.font.family
        font.pixelSize: Style.font.body
        font.bold: true
        wrapMode: Text.WrapAtWordBoundaryOrAnywhere
      }

      Text {
        width: parent.width
        text: choice.detail
        color: Qt.darker(ShellTheme.Color.foreground, 1.5)
        font.family: Style.font.family
        font.pixelSize: Style.font.caption
        wrapMode: Text.WordWrap
      }

      Column {
        id: actionsColumn
        width: parent.width
        spacing: Style.spacing.md
      }
    }
  }
}
