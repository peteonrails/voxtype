import QtQuick
import qs.Commons
import qs.Commons as ShellTheme
import qs.Ui

// Unified local model catalog across all VoxASR model families (Whisper,
// Parakeet, Cohere, Nemotron, Canary, Moonshine, Paraformer, SenseVoice,
// Dolphin, Omnilingual, Qwen3-ASR, GigaAM, Kyutai, Voxtral).
//
// Filtered by `selectedFamily` ("all" shows every family tagged with its
// family label). Clicking Use writes the right underlying engine + model
// transparently, and Download fetches weights using the entry's download_arg.
Item {
  id: root

  // Flattened local model entries built by Panel.qml from `info models --json`.
  property var allModels: []
  property string selectedFamily: "all"
  property string selectedFamilyLabel: "All families"
  property string activeEngine: ""
  property string modelValue: ""
  property bool retiredEngine: false
  property var languageByEngine: ({})

  // Download state, owned by VoxtypeCli and passed down. Only one download runs
  // at a time, so every other row's button goes flat while one is in flight.
  property string downloadingModel: ""
  property string downloadingEngine: ""
  property real downloadPct: -1
  property string downloadFile: ""
  property bool downloadCancelling: false
  property bool otherDownloadBusy: false
  readonly property bool downloadBusy: downloadingModel !== "" || otherDownloadBusy

  // "engine:model" → message from the download that failed.
  property var downloadErrors: ({})

  // Only an https link is offered; anything else in the catalog is ignored
  // rather than handed to the desktop's URL opener.
  function licenseLink(url) {
    var text = url ? String(url).trim() : ""
    return /^https:\/\/\S+$/.test(text) ? text : ""
  }

  // Indirected so a test can observe the click without opening a browser.
  property var openUrl: function(url) { Qt.openUrlExternally(url) }

  signal modelChangeRequested(string name, string language, string engine)
  signal downloadRequested(string name, string engine)
  signal cancelDownloadRequested()

  readonly property color dim: Qt.darker(ShellTheme.Color.foreground, 1.5)
  readonly property bool haveModelInfo: root.allModels && root.allModels.length !== undefined && root.allModels.length > 0

  function languageForEngine(engine) {
    if (!root.languageByEngine) return ""
    var v = root.languageByEngine[String(engine || "")]
    return v === undefined || v === null ? "" : String(v)
  }

  function selectionLanguage(languages, savedLanguage) {
    if (!languages || languages.length === undefined || languages.length === 0) return ""
    for (var i = 0; i < languages.length; i++)
      if (String(languages[i]) === savedLanguage) return savedLanguage
    return String(languages[0])
  }

  readonly property var modelRows: {
    if (!root.allModels || root.allModels.length === undefined) return []
    var filter = String(root.selectedFamily || "all")
    var out = []
    for (var i = 0; i < root.allModels.length; i++) {
      var entry = root.allModels[i]
      if (!entry) continue
      var name = String(entry.name)
      var eng = String(entry.engine || "")
      var isConfigured = !root.retiredEngine && eng === root.activeEngine && name === root.modelValue
      // Legacy ONNX checkpoints are listed only while actively configured.
      if (entry.legacy === true && !isConfigured) continue
      var fam = String(entry.family || "")
      if (filter !== "" && filter !== "all" && fam !== filter) continue
      var savedLang = root.languageForEngine(eng)
      out.push({
        name: name,
        engine: eng,
        family: fam,
        familyLabel: String(entry.familyLabel || fam),
        language: root.selectionLanguage(entry.languages, savedLang),
        savedLanguage: savedLang,
        installed: entry.installed === true,
        inUse: isConfigured,
        license: entry.license ? String(entry.license) : "",
        licenseUrl: root.licenseLink(entry.licenseUrl)
      })
    }
    return out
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

      PanelSectionHeader {
        objectName: "modelCatalogHeading"
        text: (root.selectedFamily === "" || root.selectedFamily === "all")
          ? "ALL LOCAL MODELS"
          : (String(root.selectedFamilyLabel || root.selectedFamily).toUpperCase() + " MODELS")
      }

      Text {
        visible: root.modelRows.length === 0
        width: parent.width
        text: root.haveModelInfo
          ? "No downloadable models in this family."
          : "Model list unavailable — voxtype info models --json returned nothing."
        color: root.dim
        font.family: Style.font.family
        font.pixelSize: Style.font.caption
        wrapMode: Text.WordWrap
      }

      Column {
        width: parent.width
        spacing: Style.spacing.xxs

        Repeater {
          model: root.modelRows

          Column {
            id: entry
            required property var modelData

            readonly property string modelName: String(modelData.name)
            readonly property string modelEngine: String(modelData.engine || "")
            readonly property bool downloading: root.downloadingModel === entry.modelName
              && (root.downloadingEngine === "" || root.downloadingEngine === entry.modelEngine)
            readonly property string errorText: String(root.downloadErrors[entry.modelEngine + ":" + entry.modelName] || "")
            readonly property string selectionLanguage: String(modelData.language || "")
            readonly property string savedLanguage: String(modelData.savedLanguage || "")
            readonly property bool changesLanguage: entry.modelEngine === "gguf"
              && selectionLanguage !== "" && selectionLanguage !== savedLanguage

            width: parent.width
            spacing: Style.spacing.xxs

            CursorSurface {
              id: modelRow

              readonly property bool inUse: entry.modelData.inUse === true

              width: parent.width
              implicitHeight: Math.max(Style.space(30),
                                       nameRow.implicitHeight + Style.spacing.controlGap)
              height: implicitHeight
              current: modelRow.inUse
              foreground: ShellTheme.Color.foreground

              Row {
                id: nameRow
                anchors.left: parent.left
                anchors.leftMargin: Style.spacing.controlPaddingX
                anchors.verticalCenter: parent.verticalCenter
                spacing: Style.spacing.sm

                Text {
                  id: nameText
                  anchors.verticalCenter: parent.verticalCenter
                  text: entry.modelName
                  color: ShellTheme.Color.foreground
                  font.family: Style.font.family
                  font.pixelSize: Style.font.body
                  font.bold: modelRow.inUse
                }

                Text {
                  objectName: "modelFamilyTag:" + entry.modelName
                  anchors.verticalCenter: parent.verticalCenter
                  visible: (root.selectedFamily === "" || root.selectedFamily === "all")
                    && String(entry.modelData.familyLabel || "") !== ""
                  text: String(entry.modelData.familyLabel || "")
                  color: root.dim
                  font.family: Style.font.family
                  font.pixelSize: Style.font.caption
                }
              }

              Row {
                anchors.right: parent.right
                anchors.rightMargin: Style.spacing.controlPaddingX
                anchors.verticalCenter: parent.verticalCenter
                spacing: Style.spacing.controlGap

                Text {
                  anchors.verticalCenter: parent.verticalCenter
                  visible: !entry.downloading
                  text: entry.modelData.installed ? "installed" : "not downloaded"
                  color: root.dim
                  font.family: Style.font.family
                  font.pixelSize: Style.font.caption
                }

                Text {
                  anchors.verticalCenter: parent.verticalCenter
                  visible: modelRow.inUse && !entry.downloading
                  text: "configured"
                  color: ShellTheme.Color.accent
                  font.family: Style.font.family
                  font.pixelSize: Style.font.caption
                  font.bold: true
                }

                Button {
                  objectName: "useModel:" + entry.modelName
                  anchors.verticalCenter: parent.verticalCenter
                  visible: entry.modelData.installed && !modelRow.inUse && !entry.downloading
                  text: "Use"
                  tooltipText: "Use " + entry.modelName + (entry.changesLanguage ? " with language " + entry.selectionLanguage : "")
                  bordered: true
                  onClicked: root.modelChangeRequested(
                    entry.modelName,
                    entry.changesLanguage ? entry.selectionLanguage : "",
                    entry.modelEngine
                  )
                }

                Button {
                  objectName: "downloadModel:" + entry.modelName
                  anchors.verticalCenter: parent.verticalCenter
                  visible: !entry.modelData.installed && !entry.downloading
                  enabled: !root.downloadBusy
                  opacity: root.downloadBusy ? 0.45 : 1.0
                  text: "Download"
                  iconText: "󰇚"
                  tooltipText: "Download " + entry.modelName
                  bordered: true
                  onClicked: root.downloadRequested(entry.modelName, entry.modelEngine)
                }

                DownloadProgress {
                  anchors.verticalCenter: parent.verticalCenter
                  visible: entry.downloading
                  pct: root.downloadPct
                  file: root.downloadFile
                  cancelling: root.downloadCancelling
                  onCancelRequested: root.cancelDownloadRequested()
                }
              }
            }

            // Informational only: no acceptance step, nothing gated on it.
            Text {
              objectName: "modelLicense:" + entry.modelName
              visible: String(entry.modelData.licenseUrl || "") !== ""
              leftPadding: Style.spacing.controlPaddingX
              text: "License: " + (String(entry.modelData.license || "") !== ""
                                   ? entry.modelData.license : "terms")
              color: licenseMouse.containsMouse ? ShellTheme.Color.accent : root.dim
              font.family: Style.font.family
              font.pixelSize: Style.font.caption
              font.underline: true

              MouseArea {
                id: licenseMouse
                anchors.fill: parent
                hoverEnabled: true
                cursorShape: Qt.PointingHandCursor
                onClicked: root.openUrl(String(entry.modelData.licenseUrl))
              }
            }

            Text {
              visible: entry.changesLanguage
              width: parent.width
              text: "Use selects language " + entry.selectionLanguage + "; the saved hint is not supported by this checkpoint."
              color: root.dim
              font.family: Style.font.family
              font.pixelSize: Style.font.caption
              wrapMode: Text.WordWrap
            }

            Text {
              visible: entry.errorText !== ""
              width: parent.width
              leftPadding: Style.spacing.controlPaddingX
              text: entry.errorText
              color: ShellTheme.Color.urgent
              font.family: Style.font.family
              font.pixelSize: Style.font.caption
              wrapMode: Text.WordWrap
            }
          }
        }
      }
    }
  }
}
