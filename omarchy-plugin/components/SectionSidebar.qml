import QtQuick
import qs.Commons
import qs.Commons as ShellTheme
import qs.Ui

// Left rail: the search box, then one row per page in the schema's order.
// A gap separates the page groups (Basics; the path a dictation takes; the
// status around it; the rest), as the TUI's page list does. While a search is
// active the rows dim, because the form is showing matches from every page
// rather than the selected one.
Item {
  id: root

  property var sections: []
  property string activeSection: ""
  // Pages that start a new group: a gap goes above each one.
  property var groupStarts: []
  property bool searching: false

  readonly property alias searchField: search
  readonly property bool searchActive: search.activeFocus

  signal sectionSelected(string section)
  signal searchChanged(string text)
  signal dismissRequested()

  // The search box is giving up the keyboard so the form's row cursor can have
  // it. Emitted for Down and Tab, the two keys that mean "on to the settings".
  signal traverseRequested()

  implicitWidth: Style.space(180)

  function focusSearch() {
    search.forceActiveFocus()
    search.selectAll()
  }

  Column {
    id: column
    anchors.left: parent.left
    anchors.right: parent.right
    anchors.top: parent.top
    anchors.bottom: parent.bottom
    spacing: Style.spacing.lg

    TextField {
      id: search
      width: parent.width
      placeholderText: "Search settings"
      onTextChanged: root.searchChanged(text)

      // The card's key catcher steps aside while this field has focus, so
      // Escape has to be handled here too.
      Keys.onEscapePressed: {
        if (search.text !== "") {
          search.text = ""
          return
        }
        root.dismissRequested()
      }

      // While this field holds the keyboard, j and k are letters. Down (or Tab)
      // is the way out of it and into the form.
      Keys.onDownPressed: function(event) {
        root.traverseRequested()
        event.accepted = true
      }

      Keys.onTabPressed: function(event) {
        root.traverseRequested()
        event.accepted = true
      }
    }

    // Fourteen pages and their gaps outgrow a short card, so the list
    // scrolls rather than running under the status line.
    Flickable {
      id: pageList
      width: parent.width
      height: Math.max(0, column.height - search.height - column.spacing
                          - (searchNote.visible ? searchNote.height + column.spacing : 0))
      contentHeight: pages.implicitHeight
      clip: true
      boundsBehavior: Flickable.StopAtBounds
      interactive: contentHeight > height

    Column {
      id: pages
      width: parent.width
      spacing: Style.spacing.xxs
      opacity: root.searching ? 0.45 : 1.0

      Repeater {
        model: root.sections

        Column {
          id: pageRow
          required property var modelData
          required property int index
          width: parent.width

          Item {
            width: 1
            height: pageRow.index > 0 && root.groupStarts.indexOf(String(pageRow.modelData)) !== -1
              ? Style.spacing.md : 0
          }

          Button {
            objectName: "page:" + String(pageRow.modelData)
            width: parent.width
            text: String(pageRow.modelData)
            leftAlign: true
            selected: !root.searching && String(pageRow.modelData) === root.activeSection
            onClicked: root.sectionSelected(String(pageRow.modelData))
          }
        }
      }
    }

    }

    Text {
      id: searchNote
      visible: root.searching
      width: parent.width
      text: "Showing matches from every section."
      color: Qt.darker(ShellTheme.Color.foreground, 1.6)
      font.family: Style.font.family
      font.pixelSize: Style.font.caption
      wrapMode: Text.WordWrap
    }
  }
}
