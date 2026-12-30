// Run through tests/quickshell-meeting-list-actions.sh: offscreen, no
// compositor or daemon. Verifies MeetingList delete confirmation arming,
// unfinished-row exclusion, inline rename, and MeetingView header delete.
import QtQuick
import QtTest
import Quickshell
import "voxtype-meetings" as M

ShellRoot {
    id: root

    FloatingWindow {
        id: win
        implicitWidth: 440
        implicitHeight: 720
        visible: true

        M.MeetingTheme { id: theme }

        M.MeetingFeed {
            id: fakeFeed
            autoConnect: false
        }

        M.MeetingAssistant {
            id: fakeAssistant
            feed: fakeFeed
            viewShown: false
        }

        M.MeetingView {
            id: view
            anchors.fill: parent
            theme: theme
            feed: fakeFeed
            assistant: fakeAssistant
            pastMeetings: [
                { id: "m-int", title: "Interrupted call", started_at: "2026-11-11T09:00:00Z", duration_secs: null, status: "interrupted", has_summary: false, speaker_count: 1 },
                { id: "m-act", title: "Stale active", started_at: "2026-11-11T08:00:00Z", duration_secs: null, status: "active", has_summary: false, speaker_count: 1 },
                { id: "m-pau", title: "Stale paused", started_at: "2026-11-11T07:00:00Z", duration_secs: null, status: "paused", has_summary: false, speaker_count: 1 },
                { id: "m-end1", title: "Design review", started_at: "2026-11-10T15:00:00Z", duration_secs: 2700, status: "completed", has_summary: true, speaker_count: 3 },
                { id: "m-end2", title: "1:1 with Sam", started_at: "2026-11-09T10:30:00Z", duration_secs: 1500, status: "completed", has_summary: false, speaker_count: 2 }
            ]

            property var openedIds: []
            property var deletedIds: []
            property var renamedEvents: []

            onOpenMeetingRequested: function(id) { openedIds = openedIds.concat([id]) }
            onDeleteMeetingRequested: function(id) { deletedIds = deletedIds.concat([id]) }
            onRenameMeetingRequested: function(id, title) { renamedEvents = renamedEvents.concat([{ id: id, title: title }]) }
        }

        TestCase {
            id: tc
            parent: view
            name: "MeetingListActions"
            when: false
            property int passed: 0
            property bool started: false

            function check(ok, msg) {
                if (!ok) throw new Error(msg)
                passed++
            }

            function find(item, name) {
                if (!item) return null
                if (item.objectName === name) return item
                const kids = item.children || []
                for (let i = 0; i < kids.length; i++) {
                    const hit = find(kids[i], name)
                    if (hit) return hit
                }
                if (item.contentItem && item.contentItem !== item && kids.indexOf(item.contentItem) === -1)
                    return find(item.contentItem, name)
                return null
            }

            function shown(item) {
                if (!item) return false
                for (let p = item; p; p = p.parent) if (!p.visible) return false
                return true
            }

            Timer {
                interval: 100
                running: !tc.started
                onTriggered: {
                    tc.started = true
                    try {
                        const pane = tc.find(view, "meetingListPane")
                        const lv = tc.find(view, "meetingList")
                        tc.check(pane !== null && lv !== null, "list pane present")
                        lv.forceLayout()
                        tc.wait(60)
                        tc.check(lv.count === 5, "five rows rendered: " + lv.count)

                        // 1. Unfinished rows (interrupted, active, paused) have no delete pill and no context menu.
                        for (let i = 0; i < 3; i++) {
                            const r = lv.itemAtIndex(i)
                            tc.check(!tc.shown(tc.find(r, "meetingRowDelete")), "unfinished row " + i + " has no delete pill")
                            tc.mouseClick(r, r.width / 3, r.height / 2, Qt.RightButton)
                            tc.wait(40)
                            tc.check(!tc.shown(tc.find(view, "meetingRowMenu")), "unfinished row " + i + " opens no menu")
                        }

                        // 2. Ended rows get Delete pill; 4s default arm timer; arm/switch/auto-disarm/confirm.
                        tc.check(pane.deleteArmMs === 4000, "list default arm timer is 4000ms")
                        const row3 = lv.itemAtIndex(3)
                        const row4 = lv.itemAtIndex(4)
                        const pill3 = tc.find(row3, "meetingRowDelete")
                        const pill4 = tc.find(row4, "meetingRowDelete")
                        tc.check(tc.shown(pill3) && pill3.text === "Delete", "ended row 3 has Delete pill")
                        tc.check(tc.shown(pill4) && pill4.text === "Delete", "ended row 4 has Delete pill")

                        pane.deleteArmMs = 150
                        tc.mouseClick(pill3, pill3.width / 2, pill3.height / 2)
                        tc.check(view.openedIds.length === 0, "clicking delete pill does not open row")
                        tc.check(view.deletedIds.length === 0, "first click only arms")
                        tc.check(pill3.text === "Confirm delete" && pane.armedDeleteId === "m-end1", "row 3 armed")

                        tc.mouseClick(pill4, pill4.width / 2, pill4.height / 2)
                        tc.check(pill3.text === "Delete" && pill4.text === "Confirm delete", "arming row 4 disarms row 3")
                        tc.wait(220)
                        tc.check(pill4.text === "Delete" && pane.armedDeleteId === "", "auto-disarm after timer")
                        tc.check(view.deletedIds.length === 0, "no delete emitted on timeout")

                        pane.deleteArmMs = 4000
                        tc.mouseClick(pill3, pill3.width / 2, pill3.height / 2)
                        tc.mouseClick(pill3, pill3.width / 2, pill3.height / 2)
                        tc.check(JSON.stringify(view.deletedIds) === '["m-end1"]', "second click emitted delete: " + JSON.stringify(view.deletedIds))

                        // 3. Context menu: Open, Rename (Escape, blur, Enter), Delete (two-click confirm).
                        const menu = tc.find(view, "meetingRowMenu")
                        tc.mouseClick(row4, row4.width / 3, row4.height / 2, Qt.RightButton)
                        tc.wait(40)
                        tc.check(tc.shown(menu), "context menu opened on ended row")
                        const mOpen = tc.find(menu, "rowMenuOpen")
                        const mRename = tc.find(menu, "rowMenuRename")
                        const mDel = tc.find(menu, "rowMenuDelete")
                        tc.check(tc.shown(mOpen) && tc.shown(mRename) && tc.shown(mDel), "menu has Open, Rename, Delete")

                        tc.mouseClick(mOpen, mOpen.width / 2, mOpen.height / 2)
                        tc.check(!tc.shown(menu) && JSON.stringify(view.openedIds) === '["m-end2"]', "menu Open emits openMeetingRequested")

                        // Menu Delete two-click flow
                        tc.mouseClick(row4, row4.width / 3, row4.height / 2, Qt.RightButton)
                        tc.wait(40)
                        tc.mouseClick(mDel, mDel.width / 2, mDel.height / 2)
                        tc.check(tc.shown(menu) && mDel.text === "Confirm delete" && mDel.danger, "menu Delete arms in place")
                        tc.mouseClick(mDel, mDel.width / 2, mDel.height / 2)
                        tc.check(!tc.shown(menu) && JSON.stringify(view.deletedIds) === '["m-end1","m-end2"]', "menu Confirm delete emits delete")

                        // Inline rename: Escape cancel, focus-loss cancel, Enter submit
                        tc.mouseClick(row4, row4.width / 3, row4.height / 2, Qt.RightButton)
                        tc.wait(40)
                        tc.mouseClick(mRename, mRename.width / 2, mRename.height / 2)
                        tc.wait(40)
                        const field = tc.find(row4, "meetingRowRenameField")
                        tc.check(tc.shown(field) && field.activeFocus && field.text === "1:1 with Sam", "rename field focused and prefilled")
                        field.text = "Nope"
                        tc.keyClick(Qt.Key_Escape)
                        tc.wait(40)
                        tc.check(!tc.shown(field) && view.renamedEvents.length === 0, "Escape cancels rename")

                        pane.beginRename("m-end2")
                        tc.wait(40)
                        tc.check(tc.shown(field) && field.activeFocus, "rename field focused again")
                        field.text = "Blur discard"
                        view.forceActiveFocus()
                        tc.wait(40)
                        tc.check(!tc.shown(field) && view.renamedEvents.length === 0, "focus loss cancels rename")

                        pane.beginRename("m-end2")
                        tc.wait(40)
                        field.text = "Quarterly Sync"
                        tc.keyClick(Qt.Key_Return)
                        tc.wait(40)
                        tc.check(!tc.shown(field) && view.renamedEvents.length === 1
                            && view.renamedEvents[0].id === "m-end2" && view.renamedEvents[0].title === "Quarterly Sync",
                            "Enter submits rename: " + JSON.stringify(view.renamedEvents))

                        // 4. Open meeting header Delete button: hidden while live or summarizing, shown when ended.
                        const headerDel = tc.find(view, "deleteMeetingButton")
                        tc.check(view.deleteArmMs === 4000, "header default arm timer is 4000ms")

                        fakeFeed.meetingId = "m-live"
                        fakeFeed.title = "Standup"
                        fakeFeed.status = "recording"
                        fakeFeed.ended = false
                        tc.wait(40)
                        tc.check(!tc.shown(headerDel), "header Delete hidden while recording")

                        fakeFeed.status = "idle"
                        fakeFeed.ended = true
                        fakeAssistant.summaryState = "summarizing"
                        fakeAssistant.summaryMeeting = "m-live"
                        tc.wait(40)
                        tc.check(!tc.shown(headerDel), "header Delete hidden while summarizing")

                        fakeAssistant.summaryState = "ready"
                        tc.wait(40)
                        tc.check(tc.shown(headerDel) && headerDel.text === "Delete" && !headerDel.danger, "header Delete shown once ended")

                        view.deleteArmMs = 150
                        tc.mouseClick(headerDel, headerDel.width / 2, headerDel.height / 2)
                        tc.check(headerDel.text === "Confirm delete" && headerDel.danger, "header Delete armed")
                        tc.wait(220)
                        tc.check(headerDel.text === "Delete" && !headerDel.danger, "header Delete auto-disarmed")
                        tc.check(view.deletedIds.length === 2, "no delete emitted on header disarm")

                        view.deleteArmMs = 4000
                        tc.mouseClick(headerDel, headerDel.width / 2, headerDel.height / 2)
                        tc.mouseClick(headerDel, headerDel.width / 2, headerDel.height / 2)
                        tc.check(JSON.stringify(view.deletedIds) === '["m-end1","m-end2","m-live"]', "header Confirm delete emits delete")

                        console.info("MEETING_LIST_ACTIONS_PASS " + tc.passed)
                        Qt.exit(0)
                    } catch (e) {
                        console.error("MEETING_LIST_ACTIONS_FAIL " + e.message)
                        Qt.exit(1)
                    }
                }
            }
        }
    }
}
