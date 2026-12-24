import QtQuick
import QtQuick.Layouts
import qs.Commons
import qs.Commons as ShellTheme
import qs.Ui

// Hosted slot for Option B (Voxtype Cloud free tier).
// Gated on `cli.has("cloud-trial")`. Never offers `voxtype keys set` and never
// calls `voxtype cloud trial` before the user reads the device-ID disclosure
// and clicks the consent button.
ColumnLayout {
  id: root

  property var cloudStatus: null
  property var deviceInfo: null
  property bool selected: false
  property bool fromFirstRun: false
  property bool loadingDeviceId: false
  property bool startingTrial: false
  property bool busy: false
  property string trialError: ""
  property string modelValue: "whisper-large-v3-turbo"
  property bool bridgeValue: false
  property bool consentOpen: false

  signal requestDeviceId()
  signal confirmStartTrial(bool activate)
  signal selectHostedRequested()
  signal setSettingRequested(string key, string value)
  signal refreshUsageRequested()

  readonly property color dim: Qt.darker(ShellTheme.Color.foreground, 1.5)
  readonly property bool started: root.cloudStatus !== null
    && root.cloudStatus.license_key_source !== undefined
    && root.cloudStatus.license_key_source !== null
    && String(root.cloudStatus.license_key_source) !== ""
  readonly property string deviceError: root.cloudStatus && root.cloudStatus.device_error
    ? String(root.cloudStatus.device_error) : ""

  readonly property string usageLine: {
    if (!root.started) return ""
    var u = root.cloudStatus ? root.cloudStatus.usage : null
    if (u && typeof u === "object") {
      if (u.monthly_audio_seconds !== undefined && u.monthly_audio_seconds !== null) {
        var left = Math.max(0, Math.round(Number(u.remaining_audio_seconds || 0) / 60))
        var total = Math.max(1, Math.round(Number(u.monthly_audio_seconds) / 60))
        var reset = u.resets_at ? String(u.resets_at).slice(0, 10) : ""
        return "Free tier: " + left + " of " + total + " minutes left this month"
          + (reset !== "" ? (" (resets " + reset + ")") : "")
      }
      var used = Math.max(0, Math.round(Number(u.audio_seconds_used || 0) / 60))
      return "Free tier: " + used + " minutes used this month"
    }
    return "Free tier: started on this computer"
  }

  readonly property string monthlyLabel: {
    var u = root.cloudStatus ? root.cloudStatus.usage : null
    if (u && u.monthly_audio_seconds) {
      return String(Math.round(Number(u.monthly_audio_seconds) / 60))
    }
    return "160"
  }

  spacing: Style.spacing.xs

  Text {
    text: "HOSTED"
    color: root.dim
    font.family: Style.font.family
    font.pixelSize: Style.font.caption
    font.bold: true
  }

  BorderSurface {
    objectName: "hostedCloudCard"
    Layout.fillWidth: true
    implicitHeight: cardCol.implicitHeight + contentTopInset + contentBottomInset
    color: Util.alpha(ShellTheme.Color.foreground, 0.04)
    radius: Style.cornerRadius
    borderSpec: Border.flat(Util.alpha(ShellTheme.Color.foreground, 0.10), 1)
    padding: Style.spacing.rowPaddingX

    ColumnLayout {
      id: cardCol
      anchors.left: parent.left
      anchors.right: parent.right
      anchors.top: parent.top
      anchors.leftMargin: parent.contentLeftInset
      anchors.rightMargin: parent.contentRightInset
      anchors.topMargin: parent.contentTopInset
      spacing: Style.spacing.sm

      RowLayout {
        Layout.fillWidth: true
        spacing: Style.spacing.controlGap

        Button {
          objectName: "hostedSelectButton"
          visible: root.started && !root.fromFirstRun
          text: root.selected ? "●" : "○"
          bordered: false
          enabled: !root.busy
          onClicked: {
            if (!root.selected) root.selectHostedRequested()
          }
        }

        ColumnLayout {
          Layout.fillWidth: true
          spacing: 2

          Text {
            objectName: "hostedTitle"
            text: "Voxtype Cloud"
            color: ShellTheme.Color.foreground
            font.family: Style.font.family
            font.pixelSize: Style.font.body
            font.bold: true
          }

          Text {
            objectName: "hostedSubtitle"
            Layout.fillWidth: true
            text: root.started
              ? root.usageLine
              : ("Free: " + root.monthlyLabel + " minutes of audio a month, meetings included. No account or key.")
            color: root.dim
            font.family: Style.font.family
            font.pixelSize: Style.font.caption
            wrapMode: Text.WordWrap
          }

          Text {
            objectName: "hostedPrivacy"
            Layout.fillWidth: true
            text: "Audio is transcribed and discarded. Voxtype Cloud keeps no recordings or transcripts."
            color: root.dim
            font.family: Style.font.family
            font.pixelSize: Style.font.caption
            wrapMode: Text.WordWrap
          }
        }

        Text {
          objectName: "hostedStateChip"
          text: root.started ? "Ready" : "Free tier"
          color: root.started ? ShellTheme.Color.accent : root.dim
          font.family: Style.font.family
          font.pixelSize: Style.font.caption
          font.bold: true
        }
      }

      // Device error (e.g., missing /etc/machine-id): show and disable Start.
      Text {
        objectName: "hostedDeviceError"
        visible: root.deviceError !== ""
        Layout.fillWidth: true
        text: root.deviceError
        color: ShellTheme.Color.urgent
        font.family: Style.font.family
        font.pixelSize: Style.font.caption
        wrapMode: Text.WordWrap
      }

      // Start button (not yet started, consent not open).
      RowLayout {
        visible: !root.started && !root.consentOpen
        spacing: Style.spacing.controlGap

        Button {
          id: startFreeBtn
          objectName: "hostedStartButton"
          text: root.loadingDeviceId ? "Preparing..." : "Start free tier"
          bordered: true
          enabled: root.deviceError === "" && !root.loadingDeviceId && !root.startingTrial
          onClicked: {
            root.consentOpen = true
            root.requestDeviceId()
          }
        }
      }

      // Inline consent disclosure before sending any registration request.
      BorderSurface {
        objectName: "hostedConsentBox"
        visible: !root.started && root.consentOpen
        Layout.fillWidth: true
        implicitHeight: consentCol.implicitHeight + contentTopInset + contentBottomInset
        color: Util.alpha(ShellTheme.Color.foreground, 0.04)
        radius: Style.cornerRadius
        borderSpec: Border.flat(Util.alpha(ShellTheme.Color.foreground, 0.10), 1)
        padding: Style.spacing.rowPaddingX

        ColumnLayout {
          id: consentCol
          anchors.left: parent.left
          anchors.right: parent.right
          anchors.top: parent.top
          anchors.leftMargin: parent.contentLeftInset
          anchors.rightMargin: parent.contentRightInset
          anchors.topMargin: parent.contentTopInset
          spacing: Style.spacing.xs

          Text {
            text: "Start the Voxtype Cloud free tier?"
            color: ShellTheme.Color.foreground
            font.family: Style.font.family
            font.pixelSize: Style.font.bodySmall
            font.bold: true
          }

          Text {
            objectName: "hostedDisclosureText"
            Layout.fillWidth: true
            text: root.deviceInfo && root.deviceInfo.disclosure
              ? (String(root.deviceInfo.disclosure)
                 + (root.deviceInfo.short ? ("\nThis computer's device ID begins " + String(root.deviceInfo.short) + ".") : ""))
              : "Loading disclosure..."
            color: root.dim
            font.family: Style.font.family
            font.pixelSize: Style.font.caption
            wrapMode: Text.WordWrap
          }

          RowLayout {
            spacing: Style.spacing.controlGap

            Button {
              objectName: "hostedConfirmStartButton"
              text: root.startingTrial ? "Starting..." : "Start free tier"
              bordered: true
              enabled: !root.startingTrial && root.deviceInfo !== null && !root.loadingDeviceId
              onClicked: root.confirmStartTrial(root.fromFirstRun)
            }

            Button {
              objectName: "hostedCancelConsentButton"
              text: "Not now"
              bordered: true
              enabled: !root.startingTrial
              onClicked: root.consentOpen = false
            }
          }
        }
      }

      // Error message from `cloud trial` or `usage_error`.
      Text {
        objectName: "hostedTrialError"
        visible: root.trialError !== ""
        Layout.fillWidth: true
        text: root.trialError
        color: ShellTheme.Color.urgent
        font.family: Style.font.family
        font.pixelSize: Style.font.caption
        wrapMode: Text.WordWrap
      }

      // Settings under the Hosted row when started and selected.
      ColumnLayout {
        visible: root.started && root.selected && !root.fromFirstRun
        Layout.fillWidth: true
        Layout.leftMargin: Style.spacing.lg
        spacing: Style.spacing.xs

        Text {
          text: "Model"
          color: root.dim
          font.family: Style.font.family
          font.pixelSize: Style.font.caption
          font.bold: true
        }

        RowLayout {
          spacing: Style.spacing.xs

          Button {
            objectName: "hostedModelWhisper"
            text: (root.modelValue === "whisper-large-v3-turbo" ? "● " : "○ ") + "Whisper large-v3-turbo, about 100 languages"
            bordered: true
            enabled: !root.busy
            onClicked: root.setSettingRequested("voxtype-cloud.model", "whisper-large-v3-turbo")
          }

          Button {
            objectName: "hostedModelGigaam"
            text: (root.modelValue === "gigaam-v4" ? "● " : "○ ") + "GigaAM-v4, English and Russian"
            bordered: true
            enabled: !root.busy
            onClicked: root.setSettingRequested("voxtype-cloud.model", "gigaam-v4")
          }
        }

        RowLayout {
          spacing: Style.spacing.controlGap

          Button {
            objectName: "hostedBridgeToggle"
            text: (root.bridgeValue ? "✓ " : "") + "Cloud while downloading"
            bordered: true
            enabled: !root.busy
            onClicked: root.setSettingRequested("voxtype-cloud.bridge", root.bridgeValue ? "false" : "true")
          }

          Button {
            objectName: "hostedRefreshUsage"
            text: "Refresh usage"
            bordered: true
            onClicked: root.refreshUsageRequested()
          }
        }
      }
    }
  }
}
