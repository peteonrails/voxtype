import QtQuick
import qs.Commons
import qs.Commons as ShellTheme
import qs.Ui

// Local Models header, pinned above the Local section's scroller.
//
// In Voxtype 2.0 there is a single local speech runtime — VoxASR (native GGUF)
// — shown passively as informational text rather than a user-chosen engine
// picker. The dropdown on the right filters models by family ("All families",
// Whisper, Parakeet, Cohere, Moonshine, Paraformer, ...), while clicking Use
// on any model routes transparently to the right underlying config section.
Item {
  id: root

  property string backendLabel: "VoxASR"
  property string backendDescription: "Native GGUF speech runtime"
  property string activeEngine: ""
  property string activeModel: ""
  property bool retiredEngine: false

  // [{ id, label }, ...] from `voxtype info models --json` (`families`),
  // falling back to families inferred from the catalog on older CLIs.
  property var families: []
  property string selectedFamily: "all"

  property string heading: "LOCAL MODELS"
  property string description: "Filter models by family. Download adds weights only. Use activates that model and updates its settings below. Restart separately to apply."
  property string errorText: ""
  property bool showDetails: false
  property bool downloadBusy: false
  onErrorTextChanged: showDetails = false

  signal familyChangeRequested(string familyId)

  readonly property color dim: Qt.darker(ShellTheme.Color.foreground, 1.5)

  readonly property var familyOptions: {
    var out = [{ value: "all", label: "All families" }]
    if (root.families && root.families.length !== undefined) {
      for (var i = 0; i < root.families.length; i++) {
        var entry = root.families[i]
        if (!entry || !entry.id) continue
        out.push({
          value: String(entry.id),
          label: String(entry.label || entry.id)
        })
      }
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
    borderSpec: Border.flat(Util.alpha(ShellTheme.Color.accent, 0.35), Math.max(1, Style.normalBorderWidth))
    padding: Style.spacing.rowPaddingX

    Column {
      id: body
      anchors.left: parent.left
      anchors.right: parent.right
      anchors.top: parent.top
      anchors.topMargin: card.contentTopInset
      anchors.leftMargin: card.contentLeftInset
      anchors.rightMargin: card.contentRightInset
      spacing: Style.spacing.md

      Item {
        width: parent.width
        implicitHeight: Math.max(labels.implicitHeight, filterCol.implicitHeight)

        Column {
          id: labels
          anchors.left: parent.left
          anchors.verticalCenter: parent.verticalCenter
          width: parent.width - filterCol.width - Style.spacing.controlGap
          spacing: Style.spacing.xxs

          PanelSectionHeader { text: root.heading }

          Text {
            objectName: "localBackendInfo"
            width: parent.width
            text: root.backendDescription !== ""
              ? (root.backendLabel + " (" + root.backendDescription + ")")
              : root.backendLabel
            color: ShellTheme.Color.foreground
            font.family: Style.font.family
            font.pixelSize: Style.font.title
            font.bold: true
            wrapMode: Text.WordWrap
          }

          Text {
            objectName: "localActiveModel"
            visible: !root.retiredEngine && root.activeModel !== ""
            width: parent.width
            text: "Active model: " + root.activeModel
            color: root.dim
            font.family: Style.font.family
            font.pixelSize: Style.font.caption
            elide: Text.ElideMiddle
          }

          Text {
            objectName: "retiredEngineNotice"
            visible: root.retiredEngine
            width: parent.width
            text: "Current 1.x ONNX engine (" + root.activeEngine + ") is retired in 2.0 — migrate below or choose a VoxASR GGUF model."
            color: ShellTheme.Color.urgent
            font.family: Style.font.family
            font.pixelSize: Style.font.caption
            wrapMode: Text.WordWrap
          }

          Text {
            width: parent.width
            text: root.description
            color: root.dim
            font.family: Style.font.family
            font.pixelSize: Style.font.caption
            wrapMode: Text.WordWrap
          }
        }

        Column {
          id: filterCol
          anchors.right: parent.right
          anchors.verticalCenter: parent.verticalCenter
          width: Style.spacing.dropdownWidth
          spacing: Style.spacing.xxs

          PanelSectionHeader { text: "MODEL FAMILY" }

          Dropdown {
            id: familyDropdown
            objectName: "modelFamilyFilter"
            width: parent.width
            showLabel: false
            options: root.familyOptions
            enabled: !root.downloadBusy
            value: root.selectedFamily
            onChanged: function(next) {
              // Restore the binding so Panel remains the authority on the filter.
              familyDropdown.value = Qt.binding(function() { return root.selectedFamily })
              root.familyChangeRequested(String(next))
            }
          }
        }
      }

      Text {
        visible: root.errorText !== ""
        width: parent.width
        text: root.showDetails ? root.errorText : "Could not use this model. Configuration unchanged. Check details, then retry or choose another installed model."
        color: ShellTheme.Color.urgent
        font.family: Style.font.family
        font.pixelSize: Style.font.caption
        wrapMode: Text.WordWrap
      }
      Button {
        visible: root.errorText !== ""
        text: root.showDetails ? "Hide details" : "Show details"
        onClicked: root.showDetails = !root.showDetails
      }
    }
  }
}
