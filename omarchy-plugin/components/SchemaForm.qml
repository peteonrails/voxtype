import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import qs.Commons
import qs.Commons as ShellTheme
import qs.Ui

// The right-hand pane: one scroller holding whatever the current selection
// asks for. Normally that is the active section's keys; on the engine section
// the engine/model card leads; on the replacements section the map editor
// replaces the form entirely; and while a search is running it is every
// matching key from every section.
//
// Keys carrying an `engine` render only for the engine in effect, which is
// what makes per-engine settings reflow after an engine switch.
Item {
  id: root

  property var keys: []
  property string engine: ""
  property string activeSection: ""
  property string searchText: ""

  property var localBackend: ({ id: "voxasr", label: "VoxASR", description: "Native GGUF speech runtime" })
  property var modelFamilies: []
  property string selectedFamily: "all"
  property string selectedFamilyLabel: "All families"
  property bool localEngineRetired: false
  property var allLocalModels: []
  property var languageByEngine: ({})

  property var engines: ({})
  property var engineChoices: []
  property var engineAvailability: ({})
  property var engineInfo: ({})
  property var modelOptions: []
  property var deviceOptions: []
  property var styleOptions: []
  property var replacements: ({})

  // key → message from the last failed `config set`.
  property var errors: ({})
  property string engineError: ""
  property string replacementsError: ""

  property Item overlayHost: null
  property string replacementsSectionName: "Replacements"

  signal setRequested(string key, var value)
  signal unsetRequested(string key)
  signal familyChangeRequested(string familyId)
  signal modelSelectionRequested(string name, string language, string engine)
  signal downloadRequested(string name, string engine)
  signal replacementSetRequested(string from, string to)
  signal replacementUnsetRequested(string from)
  signal cancelDownloadRequested()
  signal upgradeAcceptRequested(string offerId)
  signal upgradeDeclineRequested()
  signal upgradeCleanupRequested()
  signal osdSwitchRequested()
  signal osdNotNowRequested()
  signal secretSetRequested(var spec, string value)
  signal secretClearRequested(var spec)
  signal calibrateRequested()

  // A row's field gave the keyboard back (Escape); the panel puts focus on the
  // card's key catcher so j/k drive the cursor again.
  signal focusReturned()

  // Counts the editors that currently own the keyboard, so the card's key
  // catcher can stand aside while any of them is focused.
  property int activeEditors: 0
  readonly property bool editorActive: activeEditors > 0

  function noteEditorFocus(active) {
    root.activeEditors = Math.max(0, root.activeEditors + (active ? 1 : -1))
  }

  readonly property string query: String(searchText).trim().toLowerCase()
  readonly property bool searching: query !== ""

  // ------------------------------------------------ the local and cloud setups
  //
  // With a CLI that knows `[dictation]`, the Engine section edits one of the
  // two setups at a time (the panel's DictationSourceCard picks which), and
  // its engine rows are that setup's engine rather than the one in effect.
  // Without it, `setupMode` stays false and nothing below changes.
  property bool setupMode: false
  property string setupView: "local"
  // The local setup's engine.
  property string localEngine: engine
  // The engine whose rows the cloud setup shows: the cloud engine, "whisper"
  // for remote, or "" when nothing is set up.
  property string cloudKeyEngine: ""
  // The cloud setup's provider card, shown above its engine's rows.
  property Component cloudCard: null
  // Keys the panel draws itself (the flipper's) and the form must not repeat.
  property var hiddenKeys: []

  readonly property bool editingCloud: setupMode && showEngineCard && setupView === "cloud"
  readonly property bool editingLocal: setupMode && showEngineCard && setupView !== "cloud"

  // The engine whose per-engine keys render: the edited setup's on the Engine
  // section, the one in effect everywhere else.
  readonly property string keyEngine: root.editingCloud ? root.cloudKeyEngine
    : root.editingLocal ? root.localEngine : root.engine

  function appliesToEngine(spec) {
    if (!spec) return false
    if (spec.engine === undefined || spec.engine === null || spec.engine === "") return true
    if (String(spec.engine) !== root.keyEngine) return false
    // Whisper's table holds both setups when the cloud one is remote: the
    // cloud setup shows the remote_* keys, the local setup the rest.
    if (String(spec.engine) === "whisper" && root.setupMode && root.showEngineCard) {
      var remoteKey = String(spec.key).indexOf("whisper.remote_") === 0
      if (root.editingCloud) return remoteKey
      return !remoteKey
    }
    return true
  }

  // `onnx_model_only` keys (Parakeet's decoder type) do nothing for a GGUF
  // model, which carries its own architecture. modelValue is the model of the
  // engine in effect, and appliesToEngine has already limited keys to that
  // engine. Schemas without the field show the key as before.
  function appliesToModel(spec) {
    if (spec.onnx_model_only !== true) return true
    return !/\.gguf$/i.test(String(root.modelValue || ""))
  }

  function matchesQuery(spec) {
    var haystack = [
      String(spec.key || ""),
      String(spec.label || ""),
      String(spec.description || ""),
      String(spec.section || "")
    ].join(" ").toLowerCase()
    return haystack.indexOf(root.query) !== -1
  }

  // The engine picker is pinned above this pane and the model picker lives in
  // the card at the top of it, so their form rows would be duplicates. Both are
  // resolved by the panel, which needs them for the runtime facts line too.
  property string modelKey: ""
  // What the catalog card's Use writes for the engine being browsed; the
  // panel decides which engines can be switched to from here.
  property string catalogModelKey: ""
  property string modelValue: ""

  // Download state, owned by VoxtypeCli and handed straight through to the
  // model card.
  property string downloadingModel: ""
  property string downloadingEngine: ""
  property real downloadPct: -1
  property string downloadFile: ""
  property bool downloadCancelling: false
  property bool downloadBusy: false
  property var downloadErrors: ({})

  // Model upgrade offers (see UpgradeOfferBanner). Shown on the Engine section.
  property var upgradeStatus: null
  property var legacyArtifacts: []
  property string upgradeBusyOfferId: ""
  property string upgradeBusyProfile: ""
  property var upgradeErrors: ({})
  property bool upgradeDeclining: false
  property bool upgradeCleaningUp: false
  property bool upgradeCleaningUpBinaries: false
  property bool upgradeDeclinedHere: false
  property string upgradeActionError: ""
  signal upgradeAcceptProfileRequested(string profile, string offerId)
  signal upgradeCleanupBinariesRequested()

  // The Quickshell OSD offer (see OsdOfferBanner). Shown at the top of the OSD
  // section and, like the model upgrade offers, on the Engine section the
  // panel opens on.
  property bool osdOfferActive: false
  property string osdConfigured: ""
  property bool osdSwitching: false
  property bool osdRestarting: false
  property bool osdDismissing: false
  property string osdOfferError: ""

  // key → extra help line under a row's description, and key → a notice about
  // what the panel just did with that row. Both are the panel's, not the
  // schema's: the Style row names the OSD frontend its styles belong to.
  property var rowNotes: ({})
  property var rowNotices: ({})
  // The schema's own notice for a key: `notice`, present only while the key's
  // current value asks for something that cannot run (LARD cleanup switched on
  // with no model installed). A voxtype that predates the field sends none.
  // The panel's notice about what it just did on the row wins.
  function schemaNotice(spec) {
    return spec && spec.notice ? String(spec.notice) : ""
  }
  // Placeholder text for a text field, by key.
  property var rowPlaceholders: ({})

  // The schema's `secrets` (see SecretRow): values kept outside config.toml,
  // today the calendar's private iCal link. Each is one entry of the form's
  // list, so the keyboard cursor and search reach it like any other row. The
  // rest is keyed by the secret's key: its status_command answer, the action
  // running for it, its last error and notice, and a count of saves.
  property var secrets: []
  property var secretStatus: ({})
  property string secretBusyKey: ""
  property string secretBusyAction: ""
  property var secretErrors: ({})
  property var secretNotices: ({})
  property var secretSaves: ({})

  readonly property string osdSection: {
    for (var i = 0; i < root.keys.length; i++) {
      var spec = root.keys[i]
      if (spec && String(spec.key) === "osd.frontend") return String(spec.section || "On-screen display")
    }
    return "On-screen display"
  }

  readonly property string engineSection: {
    for (var i = 0; i < root.keys.length; i++) {
      var spec = root.keys[i]
      if (spec && String(spec.key) === "engine") return String(spec.section || "Engine")
    }
    for (var j = 0; j < root.keys.length; j++) {
      var candidate = root.keys[j]
      if (candidate && candidate.engine) return String(candidate.section || "Engine")
    }
    return "Engine"
  }

  readonly property bool showReplacements: !searching && activeSection === replacementsSectionName
  readonly property bool showEngineCard: !searching && activeSection === engineSection
  readonly property bool showOsdOffer: !searching && osdOfferActive
    && (activeSection === osdSection || showEngineCard)

  readonly property var visibleKeys: {
    var out = []
    var listed = root.withSecrets(root.keys)
    for (var i = 0; i < listed.length; i++) {
      var spec = listed[i]
      if (!spec) continue
      if (!root.appliesToEngine(spec)) continue
      if (!root.appliesToModel(spec)) continue
      if (root.searching) {
        if (!root.matchesQuery(spec)) continue
      } else {
        if (String(spec.section || "") !== root.activeSection) continue
        if (root.showEngineCard && (String(spec.key) === "engine" || String(spec.key) === root.modelKey)) continue
      }
      if (root.hiddenKeys.indexOf(String(spec.key)) !== -1) continue
      out.push(spec)
    }
    // Stable grouping also works with older schemas: only advertised keys
    // become controls. Preserve the backend's order inside each group.
    var ordered = []
    var groups = ["Clean up text", "LARD disfluency cleanup", "Vocabulary", "Other text options", ""]
    for (var g = 0; g < groups.length; g++)
      for (var j = 0; j < out.length; j++)
        if (root.cleanupGroup(String(out[j].key)) === groups[g]) ordered.push(out[j])
    return ordered
  }

  // `keys` with each secret placed in its section: before the first key that
  // shares its parent (meeting.calendar.ics_link goes above
  // meeting.calendar.command), else after the section's last key.
  function withSecrets(keys) {
    var out = keys.slice()
    for (var i = 0; i < (root.secrets ? root.secrets.length : 0); i++) {
      var secret = root.secrets[i]
      if (!secret || !secret.key) continue
      var key = String(secret.key)
      var section = String(secret.section || "")
      var parent = key.lastIndexOf(".") > 0 ? key.slice(0, key.lastIndexOf(".") + 1) : ""
      var entry = {}
      for (var k in secret) entry[k] = secret[k]
      entry.type = "secret"
      entry.section = section
      var at = -1
      var last = -1
      for (var j = 0; j < out.length; j++) {
        if (!out[j] || String(out[j].section || "") !== section) continue
        last = j
        if (at === -1 && parent !== "" && String(out[j].key).indexOf(parent) === 0) at = j
      }
      if (at === -1) at = last === -1 ? out.length : last + 1
      out.splice(at, 0, entry)
    }
    return out
  }

  // These are independent canonical keys, not a synthetic master switch that
  // would overwrite a user's individual choices. Learned stages stay separate.
  function cleanupGroup(key) {
    if (["text.spoken_punctuation", "text.filter_filler_words", "text.collapse_restarts",
         "text.repair_sentence_breaks", "text.format_numbers"].indexOf(String(key)) !== -1)
      return "Clean up text"
    if (key === "text.lard_disfluency" || key === "text.lard_model_path")
      return "LARD disfluency cleanup"
    if (String(key).indexOf("vocabulary.") === 0)
      return "Vocabulary"
    if (String(key).indexOf("text.") === 0) return "Other text options"
    return ""
  }

  // Canonical URL from assets/models/lard-disfluency-v1.MODEL_CARD.md.
  readonly property string lardLicenseUrl: "https://creativecommons.org/licenses/by-sa/4.0/"

  function cleanupHeading(index) {
    var group = cleanupGroup(visibleKeys[index].key)
    if (group === "") return ""
    return index === 0 || cleanupGroup(visibleKeys[index - 1].key) !== group ? group : ""
  }

  function optionsForSource(source) {
    if (String(source) === "models") return root.modelOptions
    if (String(source) === "devices") return root.deviceOptions
    if (String(source) === "styles") return root.styleOptions
    return []
  }

  // An enum's choices are resolved here, off `keys`, rather than being read out
  // of the row's own modelData.
  //
  // A spec reaching a Repeater delegate as `modelData` keeps its scalars but its
  // arrays no longer answer to Array.isArray, so reading spec.choices in the
  // delegate silently produced an empty list: every enum row offered only the
  // value it already had, and no enum in the form could be changed except
  // through an open enum's "Custom value…" field. Looking the key up in `keys`
  // reads the object the schema was parsed into, where the array is still an
  // array — and the length walk below does not care either way.
  function choicesFor(key) {
    for (var i = 0; i < root.keys.length; i++) {
      var spec = root.keys[i]
      if (!spec || String(spec.key) !== key) continue
      var raw = spec.choices
      if (raw === undefined || raw === null) return []
      var out = []
      for (var j = 0; j < raw.length; j++) out.push(String(raw[j]))
      return out
    }
    return []
  }

  // ------------------------------------------------------- the GPU preset row
  //
  // Two schema keys presented as one decision. Both carry `engine: "whisper"`,
  // so the row appears exactly when its keys do — on the section that holds
  // them, for the engine that has them.

  function specFor(key) {
    for (var i = 0; i < root.keys.length; i++) {
      var spec = root.keys[i]
      if (!spec || String(spec.key) !== key) continue
      return root.appliesToEngine(spec) ? spec : null
    }
    return null
  }

  readonly property var gpuLoadingSpec: specFor("whisper.on_demand_loading")
  readonly property var gpuIsolationSpec: specFor("whisper.gpu_isolation")
  readonly property bool gpuPresetAvailable: gpuLoadingSpec !== null && gpuIsolationSpec !== null
  readonly property string gpuPresetSection: gpuPresetAvailable
    ? String(gpuIsolationSpec.section || "") : ""
  readonly property bool showGpuPreset: !searching && gpuPresetAvailable
    && gpuPresetSection !== "" && activeSection === gpuPresetSection

  // ------------------------------------------------------- the keyboard cursor
  //
  // One index over the rows this pane is showing: the preset row first when it
  // is present, then one per visible key. -1 is "no cursor", which is where it
  // sits until the user presses Down or j.

  property int highlightIndex: -1

  readonly property int leadingRows: showGpuPreset ? 1 : 0
  readonly property int rowCount: leadingRows + visibleKeys.length

  onActiveSectionChanged: root.highlightIndex = -1
  onSearchTextChanged: root.highlightIndex = -1

  // A schema refetch can shorten the list under the cursor.
  onRowCountChanged: {
    if (root.highlightIndex >= root.rowCount) root.highlightIndex = root.rowCount - 1
  }

  function clearHighlight() {
    root.highlightIndex = -1
  }

  function moveHighlight(delta) {
    if (root.rowCount === 0) return
    var next = root.highlightIndex < 0
      ? (delta > 0 ? 0 : root.rowCount - 1)
      : root.highlightIndex + delta
    root.highlightIndex = Math.max(0, Math.min(root.rowCount - 1, next))
    root.scrollTo(root.highlightIndex)
  }

  function activateHighlight() {
    if (root.highlightIndex < 0) return
    if (root.showGpuPreset && root.highlightIndex === 0) {
      gpuPreset.toggle()
      return
    }
    var row = rows.itemAt(root.highlightIndex - root.leadingRows)
    if (row && row.control && typeof row.control.activate === "function") row.control.activate()
  }

  // Drops a row's optimistic value. A schema re-read does not do it when the
  // key's spec comes back unchanged: the delegate is reused and an equal spec
  // is no change, so a value the config never took stayed on screen.
  function revertRow(key) {
    for (var i = 0; i < rows.count; i++) {
      var row = rows.itemAt(i)
      if (row && row.control && row.control.specKey === String(key))
        row.control.pendingValue = undefined
    }
  }

  // Scrolls so `item` (anywhere inside the scroller's content, such as a row
  // of the cloud card) is on screen: a row that takes keyboard focus, or one
  // a test is about to click.
  function reveal(item) {
    var flick = scroller.contentItem
    if (!item || !flick) return
    var top = item.mapToItem(column, 0, 0).y
    var bottom = top + item.height
    var pad = Style.spacing.panelGap
    if (top - pad < flick.contentY) flick.contentY = Math.max(0, top - pad)
    else if (bottom + pad > flick.contentY + flick.height)
      flick.contentY = Math.max(0, Math.min(flick.contentHeight - flick.height, bottom + pad - flick.height))
  }

  function rowItem(index) {
    if (root.showGpuPreset && index === 0) return gpuPreset
    return rows.itemAt(index - root.leadingRows)
  }

  // Rows are direct children of `column`, which is the flickable's content, so
  // a row's own y is already the content offset to scroll to.
  function scrollTo(index) {
    var item = root.rowItem(index)
    var flick = scroller.contentItem
    if (!item || !flick) return
    var pad = Style.spacing.panelGap
    var top = item.y
    var bottom = top + item.height
    if (top - pad < flick.contentY) {
      flick.contentY = Math.max(0, top - pad)
      return
    }
    if (bottom + pad > flick.contentY + flick.height) {
      flick.contentY = Math.max(0, Math.min(flick.contentHeight - flick.height,
                                           bottom + pad - flick.height))
    }
  }

  ColumnLayout {
    anchors.fill: parent
    spacing: Style.spacing.panelGap

    // Outside the scroller on purpose: shows passive VoxASR backend info and
    // keeps the Model family filter pinned while the model list is scrolled.
    EnginePicker {
      Layout.fillWidth: true
      visible: root.showEngineCard && !root.editingCloud
      backendLabel: root.localBackend && root.localBackend.label ? String(root.localBackend.label) : "VoxASR"
      backendDescription: root.localBackend && root.localBackend.description
        ? String(root.localBackend.description) : "Native GGUF speech runtime"
      activeEngine: root.localEngine
      activeModel: root.modelValue
      retiredEngine: root.localEngineRetired
      families: root.modelFamilies
      selectedFamily: root.selectedFamily
      heading: "LOCAL MODELS"
      description: root.setupMode
        ? "Filter models by family. Download adds weights only. Use makes a model your local model without switching Cloud dictation to Local. Restart to load a new model."
        : "Filter models by family. Download adds weights only. Use activates that model and updates its settings below. Restart separately to apply."
      errorText: root.engineError
      downloadBusy: root.downloadBusy
      onFamilyChangeRequested: function(familyId) { root.familyChangeRequested(familyId) }
    }

    ScrollView {
      id: scroller
      Layout.fillWidth: true
      Layout.fillHeight: true
      clip: true
      ScrollBar.horizontal.policy: ScrollBar.AlwaysOff

      Column {
        id: column
        width: scroller.availableWidth
        spacing: Style.spacing.panelGap

        // The cloud setup's provider list, in place of the model catalog.
        Loader {
          objectName: "cloudCardSlot"
          width: parent.width
          active: root.editingCloud && root.cloudCard !== null
          visible: active
          sourceComponent: root.cloudCard
        }

        // First thing in the Engine section, above the catalog it would change.
        UpgradeOfferBanner {
          id: upgradeBanner
          objectName: "upgradeOfferBanner"
          width: parent.width
          visible: root.showEngineCard && !root.editingCloud && active
          status: root.upgradeStatus
          legacyArtifacts: root.legacyArtifacts
          busyOfferId: root.upgradeBusyOfferId
          busyProfile: root.upgradeBusyProfile
          downloadPct: root.downloadPct
          downloadFile: root.downloadFile
          downloadCancelling: root.downloadCancelling
          downloadBusy: root.downloadBusy
          offerErrors: root.upgradeErrors
          declining: root.upgradeDeclining
          cleaningUp: root.upgradeCleaningUp
          cleaningUpBinaries: root.upgradeCleaningUpBinaries
          declinedHere: root.upgradeDeclinedHere
          actionError: root.upgradeActionError
          onAcceptRequested: function(offerId) { root.upgradeAcceptRequested(offerId) }
          onAcceptProfileRequested: function(profile, offerId) { root.upgradeAcceptProfileRequested(profile, offerId) }
          onCancelRequested: root.cancelDownloadRequested()
          onDeclineRequested: root.upgradeDeclineRequested()
          onCleanupRequested: root.upgradeCleanupRequested()
          onCleanupBinariesRequested: root.upgradeCleanupBinariesRequested()
        }

        OsdOfferBanner {
          objectName: "osdOfferBanner"
          width: parent.width
          active: root.showOsdOffer
          configured: root.osdConfigured
          switching: root.osdSwitching
          restarting: root.osdRestarting
          dismissing: root.osdDismissing
          errorText: root.osdOfferError
          onSwitchRequested: root.osdSwitchRequested()
          onNotNowRequested: root.osdNotNowRequested()
        }

        EngineModelCard {
          width: parent.width
          visible: root.showEngineCard && !root.editingCloud
          allModels: root.allLocalModels
          selectedFamily: root.selectedFamily
          selectedFamilyLabel: root.selectedFamilyLabel
          activeEngine: root.localEngine
          modelValue: root.modelValue
          retiredEngine: root.localEngineRetired
          languageByEngine: root.languageByEngine
          downloadingModel: root.downloadingModel
          downloadingEngine: root.downloadingEngine
          otherDownloadBusy: root.downloadBusy
          downloadPct: root.downloadPct
          downloadFile: root.downloadFile
          downloadCancelling: root.downloadCancelling
          downloadErrors: root.downloadErrors
          onModelChangeRequested: function(name, language, engine) {
            root.modelSelectionRequested(name, language, engine)
          }
          onDownloadRequested: function(name, engine) { root.downloadRequested(name, engine) }
          onCancelDownloadRequested: root.cancelDownloadRequested()
        }

        BorderSurface {
          objectName: "audioCalibrationCard"
          visible: !root.searching && root.activeSection === "Audio"
          width: parent.width
          implicitHeight: audioCalRow.implicitHeight + contentTopInset + contentBottomInset
          height: implicitHeight
          color: Util.alpha(ShellTheme.Color.foreground, 0.04)
          radius: Style.cornerRadius
          borderSpec: Border.flat(Util.alpha(ShellTheme.Color.foreground, 0.10), 1)
          padding: Style.spacing.rowPaddingX

          RowLayout {
            id: audioCalRow
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.top
            anchors.leftMargin: parent.contentLeftInset
            anchors.rightMargin: parent.contentRightInset
            anchors.topMargin: parent.contentTopInset
            spacing: Style.spacing.controlGap

            ColumnLayout {
              Layout.fillWidth: true
              spacing: 2

              PanelSectionHeader { text: "GUIDED VOICE CALIBRATION" }

              Text {
                Layout.fillWidth: true
                text: "Compare shortlisted local models using short phrases read into your microphone."
                color: Qt.darker(ShellTheme.Color.foreground, 1.5)
                font.family: Style.font.family
                font.pixelSize: Style.font.caption
                wrapMode: Text.WordWrap
              }
            }

            Button {
              objectName: "audioCalibrateButton"
              text: "Calibrate voice"
              bordered: true
              onClicked: root.calibrateRequested()
            }
          }
        }

        GpuIdlePresetRow {
          id: gpuPreset
          width: parent.width
          visible: root.showGpuPreset
          loadingSpec: root.gpuLoadingSpec
          isolationSpec: root.gpuIsolationSpec
          highlighted: root.highlightIndex === 0 && root.showGpuPreset
          errorText: root.gpuPresetAvailable
            ? (root.errors[String(root.gpuLoadingSpec.key)]
               || root.errors[String(root.gpuIsolationSpec.key)] || "")
            : ""
          onSetRequested: function(key, value) { root.setRequested(key, value) }
        }

        ReplacementsEditor {
          width: parent.width
          visible: root.showReplacements
          replacements: root.replacements
          errorText: root.replacementsError
          overlayHost: root.overlayHost
          onSetRequested: function(from, to) { root.replacementSetRequested(from, to) }
          onUnsetRequested: function(from) { root.replacementUnsetRequested(from) }
          onEditorFocusChanged: function(active) { root.noteEditorFocus(active) }
        }

        Text {
          width: parent.width
          visible: !root.showReplacements && root.visibleKeys.length === 0 && !root.editingCloud
            && !root.showEngineCard
          text: root.searching
            ? ("Nothing matches \"" + root.searchText.trim() + "\".")
            : "This section has no settings for the current engine."
          color: Qt.darker(ShellTheme.Color.foreground, 1.5)
          font.family: Style.font.family
          font.pixelSize: Style.font.bodySmall
          wrapMode: Text.WordWrap
        }

        Repeater {
          id: rows
          model: root.visibleKeys

          Column {
            id: entry
            required property var modelData
            required property int index

            readonly property bool isSecret: String(entry.modelData.type) === "secret"
            readonly property string secretKey: entry.isSecret ? String(entry.modelData.key) : ""
            readonly property var control: entry.isSecret ? secretLoader.item : setting
            readonly property bool highlighted: root.highlightIndex === root.leadingRows + entry.index

            width: parent.width
            spacing: Style.spacing.md

            // While searching, rows come from every section, so each one has to
            // say where it lives.
            PanelSectionHeader {
              visible: root.searching
              text: String(entry.modelData.section || "").toUpperCase()
            }

            PanelSectionHeader {
              visible: root.cleanupHeading(entry.index) !== ""
              text: root.cleanupHeading(entry.index)
            }

            Text {
              width: parent.width
              visible: root.cleanupHeading(entry.index) === "Clean up text"
              text: "Deterministic rules, no model download. Choose each stage independently; these controls do not enable LARD. Restart collapse is optional and stays off unless you enable it."
              color: Qt.darker(ShellTheme.Color.foreground, 1.5)
              font.family: Style.font.family
              font.pixelSize: Style.font.caption
              wrapMode: Text.WordWrap
            }

            Text {
              objectName: "vocabularyHeadingNote"
              width: parent.width
              visible: root.cleanupHeading(entry.index) === "Vocabulary"
              text: "Global terms bias every speech engine and correct final text; per-profile vocabulary adds on top."
              color: Qt.darker(ShellTheme.Color.foreground, 1.5)
              font.family: Style.font.family
              font.pixelSize: Style.font.caption
              wrapMode: Text.WordWrap
            }

            Text {
              objectName: "lardModelLicense"
              width: parent.width
              visible: root.cleanupHeading(entry.index) === "LARD disfluency cleanup"
              text: "Optional local English-only model, off by default. Runs only on English dictation (an English engine language, an English-only model, or Dictation language set to en) and requires the model, which voxtype setup lard downloads (or installs from a file with --source /path/to/model.vxdf). Enabling the switch does not download it. Missing or invalid models leave deterministic cleanup running. The model has a separate <a href=\"" + root.lardLicenseUrl + "\"><font color=\"" + ShellTheme.Color.foreground + "\">CC BY-SA 4.0 license</font></a>; Voxtype source remains MIT."
              textFormat: Text.RichText
              onLinkActivated: function(link) { Qt.openUrlExternally(link) }
              color: Qt.darker(ShellTheme.Color.foreground, 1.5)
              // RichText ignores linkColor; the anchor's font color follows the theme above.
              font.family: Style.font.family
              font.pixelSize: Style.font.caption
              wrapMode: Text.WordWrap
            }

            // The cursor paints the whole row, not just its control, because
            // the label is what tells you which setting you are about to
            // change.
            Loader {
              id: secretLoader
              width: parent.width
              active: entry.isSecret
              visible: active
              sourceComponent: SecretRow {
                width: secretLoader.width
                spec: entry.modelData
                status: root.secretStatus[entry.secretKey] || null
                busy: root.secretBusyKey === entry.secretKey ? root.secretBusyAction : ""
                errorText: root.secretErrors[entry.secretKey] || ""
                noticeText: root.secretNotices[entry.secretKey] || ""
                savedCount: root.secretSaves[entry.secretKey] || 0
                highlighted: entry.highlighted
                onSetRequested: function(value) { root.secretSetRequested(entry.modelData, value) }
                onClearRequested: root.secretClearRequested(entry.modelData)
                onEditorFocusChanged: function(active) { root.noteEditorFocus(active) }
                onEditorEscaped: root.focusReturned()
              }
            }

            CursorSurface {
              visible: !entry.isSecret
              width: parent.width
              height: visible ? setting.implicitHeight + Style.spacing.md * 2 : 0
              hasCursor: entry.highlighted

              SettingDelegate {
                id: setting
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.verticalCenter: parent.verticalCenter
                anchors.leftMargin: Style.spacing.md
                anchors.rightMargin: Style.spacing.md
                spec: entry.isSecret ? null : entry.modelData
                choices: root.choicesFor(String(entry.modelData.key))
                dynamicOptions: root.optionsForSource(entry.modelData.source)
                errorText: root.errors[String(entry.modelData.key)] || ""
                helpNote: root.rowNotes[String(entry.modelData.key)] || ""
                noticeText: root.rowNotices[String(entry.modelData.key)] || root.schemaNotice(entry.modelData)
                placeholder: root.rowPlaceholders[String(entry.modelData.key)] || ""
                highlighted: entry.highlighted
                onSetRequested: function(key, value) { root.setRequested(key, value) }
                onUnsetRequested: function(key) { root.unsetRequested(key) }
                onEditorFocusChanged: function(active) { root.noteEditorFocus(active) }
                onEditorEscaped: root.focusReturned()
              }
            }

            PanelSeparator {}
          }
        }
      }
    }
  }
}
