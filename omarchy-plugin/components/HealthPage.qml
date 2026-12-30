import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import qs.Commons
import qs.Commons as ShellTheme
import qs.Ui

// Configuration Advisor / Health page (`voxtype advise --json`), sharing the
// exact same report, review/apply/dismiss/undo actions, and R2 legacy binary
// cleanup flow as `voxtype advise` and the GTK4 Health tab.
Item {
  id: root

  property var report: null
  property var legacyArtifacts: []
  property var previews: ({})
  property var cleanupResult: null
  property string busy: ""
  property string noticeText: ""
  property string errorText: ""

  signal refreshRequested()
  signal reviewRequested(string suggestionId)
  signal applyRequested(string suggestionId)
  signal dismissRequested(string suggestionId, int snoozeDays)
  signal undoRequested()
  signal cleanupBinariesRequested()
  signal benchmarkRequested()
  signal calibrateRequested()

  readonly property color dim: Qt.darker(ShellTheme.Color.foreground, 1.5)
  readonly property var suggestions: {
    var raw = root.report ? root.report.suggestions : null
    if (!raw || raw.length === undefined) return []
    var out = []
    for (var i = 0; i < raw.length; i++) {
      if (raw[i] && raw[i].id) out.push(raw[i])
    }
    return out
  }

  readonly property bool healthy: !root.report || root.report.healthy === true
  readonly property bool hasUserFixableLegacy: {
    var raw = root.legacyArtifacts
    if (!raw || raw.length === undefined) return false
    for (var i = 0; i < raw.length; i++) {
      var item = raw[i]
      if (item && item.writable_by_user === true && item.safe_auto_fix === true && !item.owned_by_package) return true
    }
    return false
  }
  readonly property bool hasElevatedFixableLegacy: {
    var raw = root.legacyArtifacts
    if (!raw || raw.length === undefined) return false
    for (var i = 0; i < raw.length; i++) {
      var item = raw[i]
      if (item && item.writable_by_user !== true && item.safe_auto_fix === true && !item.owned_by_package) return true
    }
    return false
  }
  readonly property bool hasCleanableLegacy: hasUserFixableLegacy || hasElevatedFixableLegacy
  readonly property var packageOwnedLegacy: {
    var raw = root.legacyArtifacts
    if (!raw || raw.length === undefined) return []
    var seen = ({})
    var out = []
    for (var i = 0; i < raw.length; i++) {
      var item = raw[i]
      if (!item || !item.owned_by_package) continue
      var pkg = String(item.owned_by_package)
      if (seen[pkg]) continue
      seen[pkg] = true
      out.push({
        pkg: pkg,
        remediation: String(item.remediation_command || "")
      })
    }
    return out
  }
  readonly property var undoInfo: root.report && root.report.undo_available ? root.report.undo_available : null
  readonly property var benchmarkInfo: root.report && root.report.benchmark ? root.report.benchmark : null
  readonly property bool locked: root.busy !== ""

  function categoryLabel(cat) {
    if (cat === "output") return "Output driver"
    if (cat === "model") return "Model & language"
    if (cat === "acceleration") return "Acceleration"
    if (cat === "isolation") return "Isolation & residency"
    return String(cat || "")
  }

  function arrayCopy(raw) {
    var out = []
    if (raw && raw.length !== undefined)
      for (var i = 0; i < raw.length; i++) out.push(raw[i])
    return out
  }

  function previewLines(id) {
    var p = root.previews ? root.previews[id] : null
    var changes = p && p.changes ? p.changes : null
    if (!changes || changes.length === undefined) return ""
    var lines = []
    for (var i = 0; i < changes.length; i++) {
      var c = changes[i]
      if (!c) continue
      lines.push(String(c.key) + ": " + JSON.stringify(c.from) + " → " + JSON.stringify(c.to))
    }
    return lines.join("\n")
  }

  implicitHeight: column.implicitHeight

  Column {
    id: column
    anchors.left: parent.left
    anchors.right: parent.right
    spacing: Style.spacing.panelGap

    Column {
      width: parent.width
      spacing: Style.spacing.xxs

      PanelSectionHeader { text: "CONFIGURATION HEALTH" }

      Text {
        objectName: "healthSummaryText"
        width: parent.width
        text: {
          if (!root.report) return "Configuration advisor data unavailable."
          if (root.healthy) return "All good — no configuration suggestions."
          return root.suggestions.length === 1
            ? "1 configuration suggestion available."
            : (root.suggestions.length + " configuration suggestions available.")
        }
        color: root.healthy ? root.dim : ShellTheme.Color.foreground
        font.family: Style.font.family
        font.pixelSize: Style.font.bodySmall
        font.bold: !root.healthy
        wrapMode: Text.WordWrap
      }
    }

    Text {
      objectName: "healthNotice"
      visible: root.noticeText !== ""
      width: parent.width
      text: root.noticeText
      color: ShellTheme.Color.accent
      font.family: Style.font.family
      font.pixelSize: Style.font.caption
      wrapMode: Text.WordWrap
    }

    Text {
      objectName: "healthError"
      visible: root.errorText !== ""
      width: parent.width
      text: root.errorText
      color: ShellTheme.Color.urgent
      font.family: Style.font.family
      font.pixelSize: Style.font.caption
      wrapMode: Text.WordWrap
    }

    // Environment & verified runtime acceleration card
    BorderSurface {
      objectName: "healthEnvironmentCard"
      visible: root.report !== null
      width: parent.width
      implicitHeight: envBody.implicitHeight + contentTopInset + contentBottomInset
      height: implicitHeight
      color: Util.alpha(ShellTheme.Color.foreground, 0.04)
      radius: Style.cornerRadius
      borderSpec: Border.flat(Util.alpha(ShellTheme.Color.foreground, 0.10), 1)
      padding: Style.spacing.rowPaddingX

      Column {
        id: envBody
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: parent.top
        anchors.topMargin: parent.contentTopInset
        anchors.leftMargin: parent.contentLeftInset
        anchors.rightMargin: parent.contentRightInset
        spacing: Style.spacing.md

        PanelSectionHeader { text: "SYSTEM & VERIFIED ACCELERATION" }

        Text {
          width: parent.width
          text: {
            if (!root.report) return ""
            var det = root.report.detected || ({})
            var cfg = root.report.configured || ({})
            var sess = String(det.display_server || "unknown")
              + (det.desktop ? " (" + det.desktop + ")" : "")
            return "Session: " + sess + "  ·  Configured: " + String(cfg.engine || "")
              + (cfg.model ? " / " + cfg.model : "")
              + (cfg.language ? " (" + cfg.language + ")" : "")
          }
          color: root.dim
          font.family: Style.font.family
          font.pixelSize: Style.font.caption
          wrapMode: Text.WordWrap
        }

        Text {
          width: parent.width
          text: {
            if (!root.report || !root.report.verified_acceleration) return ""
            var va = root.report.verified_acceleration
            return "Acceleration: " + String(va.state || "unknown")
              + (va.device ? " (" + va.device + ")" : "")
              + (va.explanation ? " — " + va.explanation : "")
          }
          color: root.dim
          font.family: Style.font.family
          font.pixelSize: Style.font.caption
          wrapMode: Text.WordWrap
        }

        Text {
          visible: root.benchmarkInfo !== null
          width: parent.width
          text: {
            if (!root.benchmarkInfo) return ""
            var b = root.benchmarkInfo
            var rss = (b.resident_rss_mb && b.isolated_idle_rss_mb)
              ? (" (" + b.resident_rss_mb + " MiB resident vs " + b.isolated_idle_rss_mb + " MiB idle)")
              : ""
            return "Benchmark (" + b.model + "): " + b.resident_ms + " ms resident vs "
              + b.isolated_ms + " ms isolated" + rss
          }
          color: root.dim
          font.family: Style.font.family
          font.pixelSize: Style.font.caption
          wrapMode: Text.WordWrap
        }

        Flow {
          width: parent.width
          spacing: Style.spacing.controlGap

          Button {
            objectName: "healthRefresh"
            text: "Refresh"
            bordered: true
            enabled: !root.locked
            onClicked: root.refreshRequested()
          }

          Button {
            objectName: "healthCalibrate"
            text: "Guided voice calibration"
            bordered: true
            enabled: !root.locked
            onClicked: root.calibrateRequested()
          }

          Button {
            objectName: "healthBenchmark"
            text: root.busy === "benchmark" ? "Benchmarking…" : "Benchmark residency"
            bordered: true
            enabled: !root.locked
            onClicked: root.benchmarkRequested()
          }

          Button {
            objectName: "healthUndo"
            visible: root.undoInfo !== null
            text: root.undoInfo ? ("Undo '" + root.undoInfo.suggestion_id + "'") : "Undo"
            bordered: true
            enabled: !root.locked
            onClicked: root.undoRequested()
          }
        }
      }
    }

    // Result of `--cleanup-binaries`
    BorderSurface {
      objectName: "healthBinaryCleanupResult"
      visible: root.cleanupResult !== null
      width: parent.width
      implicitHeight: cleanupResBody.implicitHeight + contentTopInset + contentBottomInset
      height: implicitHeight
      color: Util.alpha(ShellTheme.Color.accent, 0.08)
      radius: Style.cornerRadius
      borderSpec: Border.flat(Util.alpha(ShellTheme.Color.accent, 0.35), 1)
      padding: Style.spacing.rowPaddingX

      Column {
        id: cleanupResBody
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: parent.top
        anchors.topMargin: parent.contentTopInset
        anchors.leftMargin: parent.contentLeftInset
        anchors.rightMargin: parent.contentRightInset
        spacing: Style.spacing.sm

        PanelSectionHeader { text: "1.X ARTIFACT CLEANUP" }

        Text {
          width: parent.width
          text: {
            if (!root.cleanupResult) return ""
            var rem = root.arrayCopy(root.cleanupResult.removed_paths).length
            var upd = root.arrayCopy(root.cleanupResult.updated_paths).length
            return "Removed " + rem + " stale path(s), updated " + upd + " systemd unit/drop-in(s)."
          }
          color: ShellTheme.Color.foreground
          font.family: Style.font.family
          font.pixelSize: Style.font.bodySmall
          wrapMode: Text.WordWrap
        }

        Repeater {
          model: root.cleanupResult ? root.arrayCopy(root.cleanupResult.errors) : []

          Text {
            required property var modelData
            width: parent.width
            text: String(modelData || "")
            color: ShellTheme.Color.urgent
            font.family: Style.font.family
            font.pixelSize: Style.font.caption
            wrapMode: Text.WordWrap
          }
        }

        Repeater {
          model: root.cleanupResult ? root.arrayCopy(root.cleanupResult.skipped_manual) : []

          Column {
            required property var modelData
            width: parent.width
            spacing: Style.spacing.xxs

            Text {
              visible: !!modelData.owned_by_package
              width: parent.width
              text: modelData.owned_by_package
                ? ("Owned by package " + String(modelData.owned_by_package) + " — upgrade or remove with your package manager instead of deleting files directly.")
                : ""
              color: ShellTheme.Color.foreground
              font.family: Style.font.family
              font.pixelSize: Style.font.caption
              font.bold: true
              wrapMode: Text.WordWrap
            }

            Text {
              width: parent.width
              text: String(modelData.detail || "")
              color: root.dim
              font.family: Style.font.family
              font.pixelSize: Style.font.caption
              wrapMode: Text.WordWrap
            }

            TextEdit {
              visible: text !== ""
              width: parent.width
              readOnly: true
              selectByMouse: true
              text: String(modelData.remediation_command || "")
              color: ShellTheme.Color.accent
              selectionColor: Util.alpha(ShellTheme.Color.accent, 0.45)
              font.family: Style.font.family
              font.pixelSize: Style.font.caption
              wrapMode: TextEdit.Wrap
            }
          }
        }
      }
    }

    // Suggestions
    Repeater {
      model: root.suggestions

      BorderSurface {
        id: card
        required property var modelData
        readonly property string suggestionId: String(modelData.id)
        readonly property bool isLegacyBinaries: suggestionId === "binary.legacy-1x-artifacts"
        readonly property string previewText: root.previewLines(suggestionId)

        objectName: "healthSuggestion:" + suggestionId
        width: parent.width
        implicitHeight: cardBody.implicitHeight + contentTopInset + contentBottomInset
        height: implicitHeight
        color: Util.alpha(ShellTheme.Color.foreground, 0.04)
        radius: Style.cornerRadius
        borderSpec: Border.flat(Util.alpha(ShellTheme.Color.accent, 0.35), 1)
        padding: Style.spacing.rowPaddingX

        Column {
          id: cardBody
          anchors.left: parent.left
          anchors.right: parent.right
          anchors.top: parent.top
          anchors.topMargin: card.contentTopInset
          anchors.leftMargin: card.contentLeftInset
          anchors.rightMargin: card.contentRightInset
          spacing: Style.spacing.sm

          RowLayout {
            width: parent.width
            spacing: Style.spacing.sm

            Text {
              Layout.fillWidth: true
              text: String(card.modelData.title || card.suggestionId)
              color: ShellTheme.Color.foreground
              font.family: Style.font.family
              font.pixelSize: Style.font.body
              font.bold: true
              wrapMode: Text.WordWrap
            }

            Text {
              text: root.categoryLabel(card.modelData.category)
                + " · " + String(card.modelData.confidence || "")
                + (card.modelData.is_estimate ? " · estimate" : " · measured")
              color: root.dim
              font.family: Style.font.family
              font.pixelSize: Style.font.caption
            }
          }

          Text {
            width: parent.width
            text: String(card.modelData.summary || "")
            color: ShellTheme.Color.foreground
            font.family: Style.font.family
            font.pixelSize: Style.font.bodySmall
            wrapMode: Text.WordWrap
          }

          Text {
            width: parent.width
            text: "Benefit: " + String(card.modelData.benefit || "")
              + "\nDownside: " + String(card.modelData.downside || "")
            color: root.dim
            font.family: Style.font.family
            font.pixelSize: Style.font.caption
            wrapMode: Text.WordWrap
          }

          Repeater {
            model: root.arrayCopy(card.modelData.evidence)
            Text {
              required property var modelData
              width: parent.width
              text: "• [" + String(modelData.source || "") + "] " + String(modelData.detail || "")
              color: root.dim
              font.family: Style.font.family
              font.pixelSize: Style.font.caption
              wrapMode: Text.WordWrap
            }
          }

          Repeater {
            model: root.arrayCopy(card.modelData.prerequisites)
            Column {
              required property var modelData
              width: parent.width
              spacing: Style.spacing.xxs

              Text {
                width: parent.width
                text: (modelData.met ? "✓ " : "✗ ") + String(modelData.description || "")
                color: modelData.met ? root.dim : ShellTheme.Color.foreground
                font.family: Style.font.family
                font.pixelSize: Style.font.caption
                wrapMode: Text.WordWrap
              }

              TextEdit {
                visible: text !== ""
                width: parent.width
                readOnly: true
                selectByMouse: true
                text: modelData.command ? String(modelData.command) : ""
                color: ShellTheme.Color.accent
                selectionColor: Util.alpha(ShellTheme.Color.accent, 0.45)
                font.family: Style.font.family
                font.pixelSize: Style.font.caption
                wrapMode: TextEdit.Wrap
              }
            }
          }

          TextEdit {
            objectName: "healthPreview:" + card.suggestionId
            visible: card.previewText !== ""
            width: parent.width
            readOnly: true
            selectByMouse: true
            text: card.previewText
            color: ShellTheme.Color.accent
            selectionColor: Util.alpha(ShellTheme.Color.accent, 0.45)
            font.family: Style.font.family
            font.pixelSize: Style.font.caption
            wrapMode: TextEdit.Wrap
          }

          Repeater {
            model: card.isLegacyBinaries ? root.packageOwnedLegacy : []

            Column {
              required property var modelData
              width: parent.width
              spacing: Style.spacing.xxs

              Text {
                width: parent.width
                text: "Owned by package " + String(modelData.pkg || "")
                  + " — upgrade to voxtype 2.0 or remove that package via your package manager."
                color: ShellTheme.Color.foreground
                font.family: Style.font.family
                font.pixelSize: Style.font.caption
                font.bold: true
                wrapMode: Text.WordWrap
              }

              TextEdit {
                visible: text !== ""
                width: parent.width
                readOnly: true
                selectByMouse: true
                text: String(modelData.remediation || "")
                color: ShellTheme.Color.accent
                selectionColor: Util.alpha(ShellTheme.Color.accent, 0.45)
                font.family: Style.font.family
                font.pixelSize: Style.font.caption
                wrapMode: TextEdit.Wrap
              }
            }
          }

          Flow {
            width: parent.width
            spacing: Style.spacing.controlGap

            Button {
              objectName: "healthCleanupBinaries:" + card.suggestionId
              visible: card.isLegacyBinaries && root.hasCleanableLegacy
              text: root.busy === "cleanup-binaries" ? "Cleaning up…" : "Clean up 1.x artifacts"
              bordered: true
              enabled: !root.locked
              onClicked: root.cleanupBinariesRequested()
            }

            Button {
              objectName: "healthReview:" + card.suggestionId
              visible: card.modelData.applicable === true
              text: "Preview"
              bordered: true
              enabled: !root.locked
              onClicked: root.reviewRequested(card.suggestionId)
            }

            Button {
              objectName: "healthApply:" + card.suggestionId
              visible: card.modelData.applicable === true
              text: root.busy === ("apply:" + card.suggestionId) ? "Applying…" : "Apply"
              bordered: true
              enabled: !root.locked
              onClicked: root.applyRequested(card.suggestionId)
            }

            Button {
              objectName: "healthDismiss:" + card.suggestionId
              text: "Dismiss"
              bordered: true
              enabled: !root.locked
              onClicked: root.dismissRequested(card.suggestionId, 0)
            }

            Button {
              objectName: "healthSnooze:" + card.suggestionId
              text: "Snooze 7d"
              bordered: true
              enabled: !root.locked
              onClicked: root.dismissRequested(card.suggestionId, 7)
            }
          }
        }
      }
    }
  }
}
