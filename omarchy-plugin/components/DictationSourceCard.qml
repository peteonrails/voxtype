import QtQuick
import qs.Commons
import qs.Commons as ShellTheme
import qs.Ui

// The Local/Cloud flipper, pinned at the top of the Engine section, with one
// tile per setup under it.
//
// Two separate questions live here and must not be confused. The flipper
// answers "which setup does plain dictation use" and writes
// `dictation.source`. The tiles answer "which setup am I editing below", and
// write nothing: both setups stay configured whichever one is in use, so
// editing the cloud setup must never move dictation to it.
Item {
  id: root

  // "local" or "cloud": what `dictation.source` resolves to.
  property string source: "local"
  // Which setup the section below edits.
  property string setupView: "local"

  property string localTitle: ""
  property string localDetail: ""
  property string cloudTitle: ""
  property string cloudDetail: ""
  property bool cloudConfigured: false

  property string errorText: ""
  property string noticeText: ""
  // What the running daemon dictates with now ("Dictating: Local (Whisper
  // small)"), or "" when that is not known.
  property string dictatingText: ""
  // dictatingText says the daemon cannot dictate ("Not ready (...)").
  property bool dictatingProblem: false

  // The cloud providers (the panel's cloudProviders), for the switcher
  // beside the flipper: picking one makes it the cloud setup without opening
  // it, as one click on its row in the cloud setup does.
  property var providers: []

  signal sourceRequested(string source)
  signal setupViewRequested(string view)
  signal providerRequested(string id)

  readonly property string currentProvider: {
    for (var i = 0; i < root.providers.length; i++)
      if (root.providers[i] && root.providers[i].configured) return String(root.providers[i].id)
    return ""
  }

  readonly property var providerOptions: {
    var out = root.currentProvider === "" ? [{ value: "", label: "Pick a cloud provider" }] : []
    for (var i = 0; i < root.providers.length; i++)
      if (root.providers[i]) out.push({ value: String(root.providers[i].id), label: String(root.providers[i].label) })
    return out
  }

  readonly property color dim: Qt.darker(ShellTheme.Color.foreground, 1.5)
  readonly property bool cloudFallsBack: root.source === "cloud" && !root.cloudConfigured

  readonly property string statusText: {
    if (root.cloudFallsBack)
      return "Cloud is selected, but no cloud provider is set up, so dictation stays local. Pick one under Cloud setup."
    // The live line above already says which setup is in use.
    if (root.dictatingText !== "") return "A profile can use the other setup from its own shortcut."
    var using = root.source === "cloud" ? "Cloud" : "Local"
    var what = root.source === "cloud" ? root.cloudTitle : root.localTitle
    return "Dictation uses " + using + (what !== "" ? " (" + what + ")" : "")
      + ". A profile can use the other setup from its own shortcut."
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
        implicitHeight: Math.max(heading.implicitHeight, flipper.implicitHeight)

        Column {
          id: heading
          anchors.left: parent.left
          anchors.verticalCenter: parent.verticalCenter
          width: parent.width - controls.width - Style.spacing.controlGap
          spacing: Style.spacing.xxs

          PanelSectionHeader { text: "DICTATION SOURCE" }

          Text {
            objectName: "dictatingNow"
            visible: root.dictatingText !== ""
            width: parent.width
            text: root.dictatingText
            color: root.dictatingProblem ? ShellTheme.Color.urgent : ShellTheme.Color.foreground
            font.family: Style.font.family
            font.pixelSize: Style.font.body
            font.bold: true
            wrapMode: Text.WrapAtWordBoundaryOrAnywhere
          }

          Text {
            objectName: "sourceStatus"
            width: parent.width
            text: root.statusText
            color: root.cloudFallsBack ? ShellTheme.Color.urgent : root.dim
            font.family: Style.font.family
            font.pixelSize: Style.font.caption
            wrapMode: Text.WordWrap
          }
        }

        Row {
          id: controls
          anchors.right: parent.right
          anchors.verticalCenter: parent.verticalCenter
          spacing: Style.spacing.controlGap

          Dropdown {
            id: providerSwitcher
            objectName: "providerSwitcher"
            anchors.verticalCenter: parent.verticalCenter
            visible: root.providers.length > 0
            width: Style.space(180)
            showLabel: false
            options: root.providerOptions
            value: root.currentProvider
            onChanged: function(next) {
              providerSwitcher.value = Qt.binding(function() { return root.currentProvider })
              if (next !== "" && next !== root.currentProvider) root.providerRequested(next)
            }
          }

          Row {
            id: flipper
            objectName: "sourceFlipper"
            anchors.verticalCenter: parent.verticalCenter
            spacing: Style.spacing.xxs

            Repeater {
              model: [{ value: "local", label: "Local", icon: "󰍹" }, { value: "cloud", label: "Cloud", icon: "󰅟" }]

              Button {
                required property var modelData
                objectName: "source:" + modelData.value
                text: modelData.label
                iconText: modelData.icon
                bordered: true
                selected: root.source === modelData.value
                tooltipText: modelData.value === "local"
                  ? "Dictate with the model on this computer"
                  : "Dictate with the cloud provider you set up"
                onClicked: if (root.source !== modelData.value) root.sourceRequested(modelData.value)
              }
            }
          }
        }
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

      Text {
        objectName: "sourceNotice"
        visible: root.noticeText !== ""
        width: parent.width
        text: root.noticeText
        color: ShellTheme.Color.foreground
        font.family: Style.font.family
        font.pixelSize: Style.font.caption
        wrapMode: Text.WordWrap
      }

      Row {
        id: tiles
        width: parent.width
        spacing: Style.spacing.controlGap

        Repeater {
          model: [
            { view: "local", heading: "LOCAL SETUP" },
            { view: "cloud", heading: "CLOUD SETUP" }
          ]

          CursorSurface {
            id: tile
            required property var modelData
            readonly property bool editing: root.setupView === modelData.view
            readonly property bool inUse: modelData.view === "local"
              ? (root.source === "local" || root.cloudFallsBack)
              : (root.source === "cloud" && root.cloudConfigured)
            readonly property string title: modelData.view === "local" ? root.localTitle : root.cloudTitle
            readonly property string detail: modelData.view === "local" ? root.localDetail : root.cloudDetail

            objectName: "setupTile:" + modelData.view
            width: (tiles.width - tiles.spacing) / 2
            implicitHeight: tileBody.implicitHeight + Style.spacing.md * 2
            height: implicitHeight
            current: tile.editing
            bordered: true
            hasCursor: tileMouse.containsMouse && !tile.editing

            Column {
              id: tileBody
              anchors.left: parent.left
              anchors.right: parent.right
              anchors.verticalCenter: parent.verticalCenter
              anchors.leftMargin: Style.spacing.controlPaddingX
              anchors.rightMargin: Style.spacing.controlPaddingX
              spacing: Style.spacing.xxs

              Item {
                width: parent.width
                implicitHeight: Math.max(tileHeading.implicitHeight, badge.implicitHeight)

                PanelSectionHeader {
                  id: tileHeading
                  anchors.left: parent.left
                  anchors.verticalCenter: parent.verticalCenter
                  text: tile.modelData.heading
                }

                Text {
                  id: badge
                  objectName: "inUse:" + tile.modelData.view
                  anchors.right: parent.right
                  anchors.verticalCenter: parent.verticalCenter
                  visible: tile.inUse
                  text: "IN USE"
                  color: ShellTheme.Color.accent
                  font.family: Style.font.family
                  font.pixelSize: Style.font.caption
                  font.bold: true
                }
              }

              Text {
                objectName: "setupTitle:" + tile.modelData.view
                width: parent.width
                text: tile.title !== "" ? tile.title : "Not set up"
                color: tile.title !== "" ? ShellTheme.Color.foreground : root.dim
                font.family: Style.font.family
                font.pixelSize: Style.font.body
                font.bold: tile.title !== ""
                elide: Text.ElideRight
              }

              Text {
                objectName: "setupDetail:" + tile.modelData.view
                width: parent.width
                visible: tile.detail !== ""
                text: tile.detail
                color: root.dim
                font.family: Style.font.family
                font.pixelSize: Style.font.caption
                elide: Text.ElideRight
              }
            }

            MouseArea {
              id: tileMouse
              anchors.fill: parent
              hoverEnabled: true
              cursorShape: Qt.PointingHandCursor
              onClicked: root.setupViewRequested(tile.modelData.view)
            }
          }
        }
      }
    }
  }
}
