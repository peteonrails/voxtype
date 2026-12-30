import QtQuick
import QtQuick.Layouts
import Quickshell.Io
import "MeetingText.js" as MT

// Past meetings, newest first, for when no meeting is on screen: title, date
// and time, length, speakers and a Summary badge. Clicking one opens it like
// an ended meeting. `voxtype meeting list --json` gives the list, with
// `has_summary` and `speaker_count` on each entry. A voxtype from before those
// fields leaves them out; then each row reads its own folder for them
// (transcript.json, metadata.json, summary.md), only for rows actually built.
Item {
  id: root

  property var theme
  property var meetings: []
  property bool loading: false
  property string error: ""
  property bool hasMore: false
  // The action running now, from MeetingCli.busy.
  property string busy: ""
  // Meeting currently being summarized by the daemon; cannot be deleted yet.
  property string summarizingMeetingId: ""
  // Armed two-click delete confirmation: the meeting ID awaiting a second click.
  property string armedDeleteId: ""
  property int deleteArmMs: 4000
  // Row currently showing an inline rename text field.
  property string renamingId: ""

  signal openRequested(string meetingId)
  signal moreRequested()
  signal deleteRequested(string meetingId)
  signal renameRequested(string meetingId, string title)
  signal contextMenuRequested(string meetingId, string title, bool canDelete, var anchor, real clickX, real clickY)
  // MeetingSearch, from the controller; null hides the search box.
  property var search: null
  readonly property bool searchOn: root.search !== null && root.search.query !== ""
  // A search result: the meeting, and for a transcript line where it is.
  signal resultRequested(string meetingId, int segmentId, real startMs)

  function isUnfinished(m) {
    var st = String(m && m.status ? m.status : "")
    return st === "active" || st === "paused" || st === "interrupted"
  }

  function armDelete(meetingId) {
    var id = String(meetingId || "")
    if (id === "") return
    root.renamingId = ""
    root.armedDeleteId = id
    deleteArmTimer.restart()
  }

  function disarmDelete() {
    deleteArmTimer.stop()
    root.armedDeleteId = ""
  }

  function handleDeleteClick(meetingId) {
    if (root.busy === "delete") return
    var id = String(meetingId || "")
    if (id === "") return
    if (root.armedDeleteId === id) {
      root.disarmDelete()
      root.deleteRequested(id)
    } else {
      root.armDelete(id)
    }
  }

  function beginRename(meetingId) {
    var id = String(meetingId || "")
    if (id === "") return
    root.disarmDelete()
    root.renamingId = id
  }

  function cancelRename() {
    if (root.renamingId === "") return
    root.renamingId = ""
    root.forceActiveFocus()
  }

  Timer {
    id: deleteArmTimer
    interval: root.deleteArmMs
    onTriggered: root.armedDeleteId = ""
  }

  onSearchOnChanged: {
    if (root.searchOn) {
      root.disarmDelete()
      root.renamingId = ""
    }
  }
  onVisibleChanged: {
    if (!root.visible) {
      root.disarmDelete()
      root.renamingId = ""
    }
  }

  // Where the list was when older meetings were asked for: a longer list
  // replaces the model, which would otherwise jump back to the top.
  property real keepY: -1
  onMeetingsChanged: {
    if (root.armedDeleteId !== "") {
      var found = false
      for (var i = 0; i < root.meetings.length; i++) {
        if (String(root.meetings[i].id) === root.armedDeleteId) { found = true; break }
      }
      if (!found) root.disarmDelete()
    }
    if (root.keepY < 0) return
    var y = root.keepY
    root.keepY = -1
    Qt.callLater(function() { list.contentY = y })
  }

  // chrono writes nanoseconds; JavaScript dates take milliseconds at most.
  function parseTime(iso) {
    if (!iso) return NaN
    return Date.parse(String(iso).replace(/(\.\d{3})\d+/, "$1"))
  }

  function when(iso) {
    var t = root.parseTime(iso)
    return isNaN(t) ? "" : Qt.formatDateTime(new Date(t), "ddd d MMM yyyy, hh:mm")
  }

  function duration(m) {
    if (m.duration_secs === undefined || m.duration_secs === null) {
      // The list shows only with no meeting on screen, so an active one here
      // is a recording a crash left unfinished; the daemon marks those
      // interrupted when it next starts.
      var st = String(m.status)
      return st === "active" || st === "paused" || st === "interrupted" ? "unfinished" : ""
    }
    var mins = Math.round(Number(m.duration_secs) / 60)
    if (mins < 1) return "under a minute"
    if (mins < 60) return mins + " min"
    return Math.floor(mins / 60) + " h " + (mins % 60 < 10 ? "0" : "") + (mins % 60) + " min"
  }

  function speakerCount(text) {
    var data = null
    try { data = JSON.parse(text) } catch (e) { return -1 }
    var segs = data && data.segments ? data.segments : []
    var seen = ({})
    var n = 0
    for (var i = 0; i < segs.length; i++) {
      var s = segs[i]
      var key = s.speaker_label || s.speaker_id || (s.source === "microphone" ? "You" : s.source === "loopback" ? "Remote" : "Unknown")
      var fold = String(key).toLowerCase()
      if (seen[fold]) continue
      seen[fold] = true
      n++
    }
    return n
  }

  ColumnLayout {
    anchors.fill: parent
    spacing: root.theme.md

    Text {
      Layout.fillWidth: true
      text: root.searchOn ? "Search results" : "Recent meetings"
      color: root.theme.fg
      font.family: root.theme.fontFamily
      font.pixelSize: root.theme.body
      font.bold: true
    }

    MeetingTextField {
      id: searchField
      objectName: "meetingSearchField"
      Layout.fillWidth: true
      visible: root.search !== null
      theme: root.theme
      placeholderText: "Search meetings"
      onTextChanged: searchDelay.restart()
      onAccepted: { searchDelay.stop(); root.search.search(searchField.text) }
      Keys.onEscapePressed: function(event) {
        if (searchField.text === "") { event.accepted = false; return }
        searchField.text = ""
        event.accepted = true
      }
    }

    Timer {
      id: searchDelay
      interval: 300
      onTriggered: if (root.search) root.search.search(searchField.text)
    }

    Text {
      objectName: "searchStatus"
      Layout.fillWidth: true
      visible: root.searchOn && text !== ""
      text: {
        if (!root.search) return ""
        if (root.search.error !== "") return root.search.error
        if (root.search.searching && root.search.results.length === 0) return "Searching…"
        if (root.search.answered === root.search.query && root.search.results.length === 0)
          return "No meetings match \u201c" + root.search.query + "\u201d."
        return ""
      }
      color: root.search && root.search.error !== "" ? root.theme.urgent : root.theme.dim
      font.family: root.theme.fontFamily
      font.pixelSize: root.theme.bodySmall
      wrapMode: Text.WordWrap
    }

    ListView {
      id: results
      objectName: "searchResults"
      Layout.fillWidth: true
      Layout.fillHeight: true
      visible: root.searchOn
      clip: true
      spacing: root.theme.xs
      model: root.search ? root.search.results : []
      boundsBehavior: Flickable.StopAtBounds

      delegate: Rectangle {
        id: hit
        required property var modelData
        required property int index
        objectName: "searchResult_" + index
        readonly property bool line: String(modelData.kind) === "segment"
        readonly property string where: {
          var parts = [root.when(modelData.date)]
          if (hit.line) {
            parts.push(MT.clockMs(modelData.start_ms))
            if (modelData.speaker) parts.push(String(modelData.speaker))
          } else {
            parts.push(modelData.kind === "title" ? "in the title" : modelData.kind === "notes" ? "in your notes" : "in the summary")
          }
          return parts.join(" · ")
        }

        width: ListView.view.width
        implicitHeight: hitColumn.implicitHeight + root.theme.md * 2
        radius: Math.min(root.theme.radius, 6)
        color: hitMouse.containsMouse ? root.theme.alpha(root.theme.fg, 0.08) : "transparent"

        ColumnLayout {
          id: hitColumn
          anchors.left: parent.left
          anchors.right: parent.right
          anchors.verticalCenter: parent.verticalCenter
          anchors.leftMargin: root.theme.padX
          anchors.rightMargin: root.theme.padX
          spacing: root.theme.xxs

          Text {
            objectName: "searchResultTitle"
            Layout.fillWidth: true
            text: modelData.title ? String(modelData.title) : "Untitled meeting"
            color: root.theme.fg
            font.family: root.theme.fontFamily
            font.pixelSize: root.theme.body
            elide: Text.ElideRight
          }
          Text {
            objectName: "searchResultWhere"
            Layout.fillWidth: true
            text: hit.where
            color: root.theme.dim
            font.family: root.theme.fontFamily
            font.pixelSize: root.theme.caption
            elide: Text.ElideRight
          }
          Text {
            objectName: "searchResultSnippet"
            Layout.fillWidth: true
            textFormat: Text.StyledText
            text: MT.highlight(modelData.snippet_plain !== undefined ? modelData.snippet_plain : modelData.snippet,
                               modelData.snippet_plain !== undefined ? modelData.highlights : [], root.theme.accent)
            color: root.theme.fg
            font.family: root.theme.fontFamily
            font.pixelSize: root.theme.bodySmall
            wrapMode: Text.WordWrap
            maximumLineCount: 3
            elide: Text.ElideRight
          }
        }

        MouseArea {
          id: hitMouse
          anchors.fill: parent
          hoverEnabled: true
          cursorShape: Qt.PointingHandCursor
          onClicked: root.resultRequested(String(hit.modelData.meeting_id),
                                          hit.line && hit.modelData.segment_id !== null ? Number(hit.modelData.segment_id) : -1,
                                          hit.line && hit.modelData.start_ms !== null ? Number(hit.modelData.start_ms) : -1)
        }
      }
    }

    Text {
      objectName: "meetingListError"
      Layout.fillWidth: true
      visible: !root.searchOn && root.error !== ""
      text: root.error
      color: root.theme.urgent
      font.family: root.theme.fontFamily
      font.pixelSize: root.theme.bodySmall
      wrapMode: Text.WordWrap
    }

    Text {
      objectName: "meetingListEmpty"
      Layout.fillWidth: true
      visible: !root.searchOn && !root.loading && root.error === "" && root.meetings.length === 0
      text: "No meetings yet. Meetings you record appear here, newest first."
      color: root.theme.dim
      font.family: root.theme.fontFamily
      font.pixelSize: root.theme.bodySmall
      wrapMode: Text.WordWrap
    }

    ListView {
      id: list
      objectName: "meetingList"
      Layout.fillWidth: true
      Layout.fillHeight: true
      visible: !root.searchOn
      clip: true
      spacing: root.theme.xs
      model: root.meetings
      boundsBehavior: Flickable.StopAtBounds

      delegate: Rectangle {
        id: row
        required property var modelData
        required property int index
        objectName: "meetingRow_" + index
        readonly property string meetingId: String(modelData.id)
        readonly property string rawTitle: modelData.title ? String(modelData.title) : ""
        readonly property string title: row.rawTitle !== "" ? row.rawTitle : "Untitled meeting"
        readonly property bool unfinished: root.isUnfinished(modelData)
        readonly property bool canDelete: !row.unfinished
          && (root.summarizingMeetingId === "" || root.summarizingMeetingId !== row.meetingId)
        readonly property bool deleteArmed: root.armedDeleteId === row.meetingId
        readonly property bool renaming: root.renamingId === row.meetingId
        // From the list when it says; -1 / null until the folder is read.
        readonly property bool listed: modelData.speaker_count !== undefined && modelData.has_summary !== undefined
        property int speakers: modelData.speaker_count !== undefined ? Number(modelData.speaker_count) : -1
        property bool summary: modelData.has_summary !== undefined ? modelData.has_summary === true
          : (modelData.summary !== undefined && modelData.summary !== null)
        // Only an older voxtype's list needs the folder read.
        readonly property string folder: !row.listed && modelData.storage_path ? String(modelData.storage_path) : ""
        readonly property string details: {
          var parts = [root.when(modelData.started_at)]
          var d = root.duration(modelData)
          if (d !== "") parts.push(d)
          if (row.speakers > 0) parts.push(row.speakers + (row.speakers === 1 ? " speaker" : " speakers"))
          return parts.join(" · ")
        }

        function commitRename() {
          if (!row.renaming) return
          var next = String(renameField.text).trim()
          root.renamingId = ""
          root.forceActiveFocus()
          if (next === "" || next === row.rawTitle) return
          root.renameRequested(row.meetingId, next)
        }

        function cancelRename(restoreFocus) {
          if (!row.renaming) return
          root.renamingId = ""
          if (restoreFocus) root.forceActiveFocus()
        }

        width: ListView.view.width
        implicitHeight: rowColumn.implicitHeight + root.theme.md * 2
        radius: Math.min(root.theme.radius, 6)
        color: rowHover.hovered || row.renaming ? root.theme.alpha(root.theme.fg, 0.08) : "transparent"

        HoverHandler { id: rowHover }

        MouseArea {
          id: rowMouse
          anchors.fill: parent
          acceptedButtons: Qt.LeftButton | Qt.RightButton
          cursorShape: row.renaming ? Qt.ArrowCursor : Qt.PointingHandCursor
          onClicked: function(mouse) {
            if (mouse.button === Qt.RightButton) {
              if (row.unfinished || row.renaming) return
              if (root.renamingId !== "") root.cancelRename()
              root.contextMenuRequested(row.meetingId, row.title, row.canDelete, row, mouse.x, mouse.y)
              return
            }
            if (root.renamingId !== "") {
              root.cancelRename()
              return
            }
            root.openRequested(row.meetingId)
          }
        }

        FileView {
          path: row.folder !== "" ? row.folder + "/transcript.json" : ""
          printErrors: false
          onLoaded: row.speakers = root.speakerCount(text())
        }
        FileView {
          path: row.folder !== "" && !row.summary ? row.folder + "/metadata.json" : ""
          printErrors: false
          onLoaded: {
            try {
              var m = JSON.parse(text())
              if (m && m.summary) row.summary = true
            } catch (e) {}
          }
        }
        FileView {
          path: row.folder !== "" && !row.summary ? row.folder + "/summary.md" : ""
          printErrors: false
          onLoaded: row.summary = true
        }

        ColumnLayout {
          id: rowColumn
          anchors.left: parent.left
          anchors.right: parent.right
          anchors.verticalCenter: parent.verticalCenter
          anchors.leftMargin: root.theme.padX
          anchors.rightMargin: root.theme.padX
          spacing: root.theme.xxs

          RowLayout {
            Layout.fillWidth: true
            spacing: root.theme.md
            Text {
              objectName: "meetingRowTitle"
              Layout.fillWidth: true
              visible: !row.renaming
              text: row.title
              color: root.theme.fg
              font.family: root.theme.fontFamily
              font.pixelSize: root.theme.body
              elide: Text.ElideRight
            }
            MeetingTextField {
              id: renameField
              objectName: "meetingRowRenameField"
              Layout.fillWidth: true
              visible: row.renaming
              theme: root.theme
              placeholderText: "Meeting title"
              onVisibleChanged: {
                if (visible) {
                  text = row.rawTitle
                  forceActiveFocus()
                  selectAll()
                }
              }
              onAccepted: row.commitRename()
              Keys.onEscapePressed: function(event) {
                row.cancelRename(true)
                event.accepted = true
              }
              onActiveFocusChanged: {
                if (!activeFocus && row.renaming) row.cancelRename(false)
              }
            }
            Rectangle {
              objectName: "meetingRowSummary"
              visible: row.summary && !row.renaming
              Layout.alignment: Qt.AlignVCenter
              implicitWidth: badge.implicitWidth + root.theme.md * 2
              implicitHeight: badge.implicitHeight + root.theme.xxs * 2
              radius: height / 2
              color: root.theme.alpha(root.theme.accent, 0.2)
              border.width: 1
              border.color: root.theme.alpha(root.theme.accent, 0.6)
              Text {
                id: badge
                anchors.centerIn: parent
                text: "Summary"
                color: root.theme.fg
                font.family: root.theme.fontFamily
                font.pixelSize: root.theme.caption
              }
            }
            Rectangle {
              id: deletePill
              objectName: "meetingRowDelete"
              visible: row.canDelete && !row.renaming
              Layout.alignment: Qt.AlignVCenter
              property alias text: deleteLabel.text
              implicitWidth: deleteLabel.implicitWidth + root.theme.md * 2
              implicitHeight: deleteLabel.implicitHeight + root.theme.xxs * 2
              radius: height / 2
              color: row.deleteArmed
                ? (deleteMouse.containsMouse ? root.theme.alpha(root.theme.urgent, 0.35) : root.theme.alpha(root.theme.urgent, 0.25))
                : (deleteMouse.containsMouse ? root.theme.alpha(root.theme.urgent, 0.16) : root.theme.alpha(root.theme.fg, 0.06))
              border.width: 1
              border.color: row.deleteArmed
                ? root.theme.urgent
                : (deleteMouse.containsMouse ? root.theme.alpha(root.theme.urgent, 0.6) : root.theme.alpha(root.theme.fg, 0.25))
              opacity: root.busy === "delete" ? 0.5 : 1.0
              Text {
                id: deleteLabel
                objectName: "meetingRowDeleteLabel"
                anchors.centerIn: parent
                text: row.deleteArmed ? "Confirm delete" : "Delete"
                color: row.deleteArmed ? root.theme.fg : (deleteMouse.containsMouse ? root.theme.urgent : root.theme.dim)
                font.family: root.theme.fontFamily
                font.pixelSize: root.theme.caption
                font.bold: row.deleteArmed
              }
              MouseArea {
                id: deleteMouse
                anchors.fill: parent
                hoverEnabled: true
                enabled: root.busy !== "delete"
                acceptedButtons: Qt.LeftButton
                cursorShape: Qt.PointingHandCursor
                onClicked: root.handleDeleteClick(row.meetingId)
              }
            }
          }

          Text {
            objectName: "meetingRowDetails"
            Layout.fillWidth: true
            text: row.details
            color: root.theme.dim
            font.family: root.theme.fontFamily
            font.pixelSize: root.theme.caption
            elide: Text.ElideRight
          }
        }
      }

      footer: Item {
        width: ListView.view.width
        implicitHeight: more.visible ? more.implicitHeight + root.theme.lg * 2 : 0
        MeetingButton {
          id: more
          objectName: "meetingListMore"
          theme: root.theme
          anchors.centerIn: parent
          visible: root.hasMore
          text: root.loading ? "Loading…" : "Show older meetings"
          bordered: true
          enabled: !root.loading
          onClicked: {
            root.keepY = list.contentY
            root.moreRequested()
          }
        }
      }
    }
  }
}
