import QtQuick
import QtQuick.Layouts
import qs.Commons
import qs.Commons as ShellTheme
import qs.Ui

// Option B Cloud page:
// - One status line at the top with ONE explicit "Dictate with Cloud" button
//   (the only control on this page that flips dictation.source).
// - Grouped radio list: Hosted (empty slot in public builds), Your own account,
//   and Whisper services (Groq, More services -> OpenAI/Together/Mistral/AI API, Your own server).
// - Uniform KeyField (stdin-only `voxtype keys set`) + Check button + primary
//   settings under the selected row.
ColumnLayout {
  id: root

  property var providers: []
  property string dictationSource: "local"
  property string localLabel: "Parakeet"
  property bool fellBack: false
  property bool fromFirstRun: false
  property bool showPostCloudNotice: false
  property string recommendedLocalLabel: "Parakeet"
  property bool busy: false
  property string errorText: ""
  property var errors: ({})
  property var choicesFor: function(key) { return [] }
  property string keySaving: ""
  property string keyChecking: ""
  property var keyNotices: ({})
  property var keyErrors: ({})
  property var keyCheckResults: ({})
  // Empty slot for private builds; public builds leave this null.
  property Component hostedSlot: null

  property bool showMoreServices: false
  property var expandedMoreSettings: ({})

  signal dictateWithCloudRequested()
  signal useRequested(var provider)
  signal saveKeyRequested(string id, string value)
  signal checkKeyRequested(string id)
  signal removeKeyRequested(string id)
  signal setRequested(string key, string value)
  signal unsetRequested(string key)
  signal downloadLocalRequested()
  signal dismissPostCloudNotice()
  signal editorFocusChanged(bool active)

  readonly property color dim: Qt.darker(ShellTheme.Color.foreground, 1.5)

  readonly property var selectedProvider: {
    var list = root.providers || []
    for (var i = 0; i < list.length; i++)
      if (list[i].configured) return list[i]
    return null
  }

  readonly property var ownAccountProviders: {
    var out = []
    var list = root.providers || []
    for (var i = 0; i < list.length; i++) {
      var p = list[i]
      if (!p.preset && p.engine !== "remote" && p.engine !== "voxtype-cloud") out.push(p)
    }
    return out
  }

  readonly property var primaryWhisperProviders: {
    var out = []
    var list = root.providers || []
    for (var i = 0; i < list.length; i++) {
      var p = list[i]
      if (p.id === "groq") out.push(p)
    }
    return out
  }

  readonly property var moreWhisperProviders: {
    var out = []
    var list = root.providers || []
    for (var i = 0; i < list.length; i++) {
      var p = list[i]
      if (p.preset && p.id !== "groq") out.push(p)
    }
    return out
  }

  readonly property var customServerProviders: {
    var out = []
    var list = root.providers || []
    for (var i = 0; i < list.length; i++) {
      var p = list[i]
      if (!p.preset && p.engine === "remote") out.push(p)
    }
    return out
  }

  function stateWord(provider) {
    if (!provider) return "Not set up"
    var check = root.keyCheckResults[provider.id]
    if (check && check.state) return check.state
    if (provider.ready) return "Ready"
    if (provider.engine === "remote" && !provider.preset) return "Not set up"
    return "Needs a key"
  }

  spacing: Style.spacing.panelGap

  // ------------------------------------------------ post-first-run notice
  BorderSurface {
    objectName: "postCloudNotice"
    visible: root.showPostCloudNotice
    Layout.fillWidth: true
    implicitHeight: postNoticeRow.implicitHeight + contentTopInset + contentBottomInset
    color: Util.alpha(ShellTheme.Color.foreground, 0.04)
    radius: Style.cornerRadius
    borderSpec: Border.flat(Util.alpha(ShellTheme.Color.foreground, 0.10), 1)
    padding: Style.spacing.rowPaddingX

    RowLayout {
      id: postNoticeRow
      anchors.left: parent.left
      anchors.right: parent.right
      anchors.top: parent.top
      anchors.leftMargin: parent.contentLeftInset
      anchors.rightMargin: parent.contentRightInset
      anchors.topMargin: parent.contentTopInset
      spacing: Style.spacing.controlGap

      Text {
        Layout.fillWidth: true
        text: "Dictation switched to Cloud. Download " + root.recommendedLocalLabel
              + " anytime to also dictate locally without sending audio off this computer."
        color: ShellTheme.Color.foreground
        font.family: Style.font.family
        font.pixelSize: Style.font.bodySmall
        wrapMode: Text.WordWrap
      }

      Button {
        objectName: "postCloudDownloadButton"
        text: "Download " + root.recommendedLocalLabel
        bordered: true
        onClicked: root.downloadLocalRequested()
      }

      Button {
        text: "Dismiss"
        bordered: true
        onClicked: root.dismissPostCloudNotice()
      }
    }
  }

  // ------------------------------------------------ top status line
  BorderSurface {
    objectName: "cloudPageStatus"
    Layout.fillWidth: true
    implicitHeight: statusRow.implicitHeight + contentTopInset + contentBottomInset
    color: Util.alpha(ShellTheme.Color.foreground, 0.04)
    radius: Style.cornerRadius
    borderSpec: Border.flat(Util.alpha(ShellTheme.Color.foreground, 0.10), 1)
    padding: Style.spacing.rowPaddingX

    RowLayout {
      id: statusRow
      anchors.left: parent.left
      anchors.right: parent.right
      anchors.top: parent.top
      anchors.leftMargin: parent.contentLeftInset
      anchors.rightMargin: parent.contentRightInset
      anchors.topMargin: parent.contentTopInset
      spacing: Style.spacing.controlGap

      Text {
        objectName: "cloudPageStatusText"
        Layout.fillWidth: true
        text: {
          var sel = root.selectedProvider
          var selName = sel ? sel.label : ""
          if (root.dictationSource === "cloud" && !root.fellBack && selName !== "") {
            return sel.ready
              ? ("Dictating with Cloud (" + selName + ").")
              : ("Cloud (" + selName + ") is selected, " + root.stateWord(sel).toLowerCase() + ".")
          }
          var base = "Not in use. Dictation uses Local"
            + (root.localLabel !== "" ? (" (" + root.localLabel + ")") : "") + "."
          if (sel && sel.ready) return base + " " + selName + " is ready."
          return base
        }
        color: ShellTheme.Color.foreground
        font.family: Style.font.family
        font.pixelSize: Style.font.bodySmall
        wrapMode: Text.WordWrap
      }

      Button {
        id: dictateCloudBtn
        objectName: "dictateWithCloudButton"
        visible: root.dictationSource !== "cloud" || root.fellBack || root.fromFirstRun
        text: (root.fromFirstRun && root.selectedProvider)
          ? ("Dictate with " + root.selectedProvider.label)
          : "Dictate with Cloud"
        bordered: true
        enabled: !root.busy && root.selectedProvider !== null
        onClicked: root.dictateWithCloudRequested()
      }
    }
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

  // ------------------------------------------------ Hosted slot (private builds)
  Loader {
    objectName: "cloudHostedSlot"
    Layout.fillWidth: true
    active: root.hostedSlot !== null
    visible: active
    sourceComponent: root.hostedSlot
  }

  // ------------------------------------------------ Your own account
  Text {
    visible: root.ownAccountProviders.length > 0
    text: "YOUR OWN ACCOUNT"
    color: root.dim
    font.family: Style.font.family
    font.pixelSize: Style.font.caption
    font.bold: true
  }

  Repeater {
    model: root.ownAccountProviders
    delegate: providerRowComponent
  }

  // ------------------------------------------------ Whisper services
  Text {
    visible: root.primaryWhisperProviders.length > 0 || root.moreWhisperProviders.length > 0 || root.customServerProviders.length > 0
    text: "WHISPER SERVICES"
    color: root.dim
    font.family: Style.font.family
    font.pixelSize: Style.font.caption
    font.bold: true
  }

  Repeater {
    model: root.primaryWhisperProviders
    delegate: providerRowComponent
  }

  Button {
    objectName: "moreWhisperServicesButton"
    visible: root.moreWhisperProviders.length > 0
    text: root.showMoreServices ? "Hide more services" : ("More services (" + root.moreWhisperProviders.length + ")")
    bordered: false
    onClicked: root.showMoreServices = !root.showMoreServices
  }

  Repeater {
    model: root.showMoreServices ? root.moreWhisperProviders : []
    delegate: providerRowComponent
  }

  Repeater {
    model: root.customServerProviders
    delegate: providerRowComponent
  }

  Component {
    id: providerRowComponent

    BorderSurface {
      id: rowCard
      required property var modelData
      readonly property var provider: modelData
      readonly property bool selected: !!provider.configured
      readonly property string chipText: root.stateWord(provider)
      readonly property var checkInfo: root.keyCheckResults[provider.id] || null

      objectName: "providerRow_" + provider.id
      Layout.fillWidth: true
      implicitHeight: rowCol.implicitHeight + contentTopInset + contentBottomInset
      color: Util.alpha(ShellTheme.Color.foreground, 0.04)
      radius: Style.cornerRadius
      borderSpec: Border.flat(Util.alpha(ShellTheme.Color.foreground, 0.10), 1)
      padding: Style.spacing.rowPaddingX

      ColumnLayout {
        id: rowCol
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: parent.top
        anchors.leftMargin: rowCard.contentLeftInset
        anchors.rightMargin: rowCard.contentRightInset
        anchors.topMargin: rowCard.contentTopInset
        spacing: Style.spacing.sm

        RowLayout {
          Layout.fillWidth: true
          spacing: Style.spacing.controlGap

          Button {
            objectName: "providerSelect_" + provider.id
            text: rowCard.selected ? "●" : "○"
            bordered: false
            enabled: !root.busy
            onClicked: {
              if (!rowCard.selected) root.useRequested(provider)
            }
          }

          ColumnLayout {
            Layout.fillWidth: true
            spacing: 2

            Text {
              text: provider.label
              color: ShellTheme.Color.foreground
              font.family: Style.font.family
              font.pixelSize: Style.font.body
              font.bold: rowCard.selected
            }

            Text {
              visible: (provider.summary || "") !== ""
              Layout.fillWidth: true
              text: provider.summary || ""
              color: root.dim
              font.family: Style.font.family
              font.pixelSize: Style.font.caption
              wrapMode: Text.WordWrap
            }
          }

          Text {
            objectName: "providerChip_" + provider.id
            text: rowCard.chipText
            color: rowCard.chipText === "Ready"
              ? ShellTheme.Color.accent
              : (rowCard.chipText === "Key rejected" ? ShellTheme.Color.urgent : root.dim)
            font.family: Style.font.family
            font.pixelSize: Style.font.caption
            font.bold: true
          }
        }

        // Expanded details for the selected provider: uniform KeyField + settings.
        ColumnLayout {
          visible: rowCard.selected
          Layout.fillWidth: true
          Layout.leftMargin: Style.spacing.lg
          spacing: Style.spacing.sm

          KeyField {
            Layout.fillWidth: true
            targetId: provider.keyId || provider.id
            providerName: provider.label
            keyReady: !!provider.ready
            keyFrom: provider.keyFrom || ""
            helpText: provider.keyHelp || ""
            saving: root.keySaving === (provider.keyId || provider.id)
            checking: root.keyChecking === (provider.keyId || provider.id)
            noticeText: root.keyNotices[provider.keyId || provider.id] || ""
            errorText: root.keyErrors[provider.keyId || provider.id] || ""
            checkState: rowCard.checkInfo ? (rowCard.checkInfo.state || "") : ""
            checkMessage: rowCard.checkInfo ? (rowCard.checkInfo.message || "") : ""
            onSaveRequested: function(id, val) { root.saveKeyRequested(id, val) }
            onCheckRequested: function(id) { root.checkKeyRequested(id) }
            onRemoveRequested: function(id) { root.removeKeyRequested(id) }
            onEditorFocusChanged: function(active) { root.editorFocusChanged(active) }
          }
        }
      }
    }
  }
}
