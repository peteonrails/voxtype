// Run through tests/quickshell-meeting-trim-split.sh: offscreen, no
// compositor or daemon. Verifies per-line Trim / Split menu with explicit
// confirmation, Duplicate in list context menu and header More menu,
// actionNotice open button, and SummaryPane stale summary banner.
import QtQuick
import QtTest
import Quickshell
import "voxtype-meetings" as M

ShellRoot {
    id: root

    FloatingWindow {
        id: win
        implicitWidth: 460
        implicitHeight: 760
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
                { id: "m-end1", title: "Design review", started_at: "2026-11-10T15:00:00Z", duration_secs: 2700, status: "completed", has_summary: true, speaker_count: 2 }
            ]

            property var duplicatedIds: []
            property var trimEvents: []
            property var splitEvents: []
            property var openedIds: []
            property int noticeDismissedCount: 0

            onDuplicateMeetingRequested: function(id) { duplicatedIds = duplicatedIds.concat([id]) }
            onTrimMeetingRequested: function(id, opts) { trimEvents = trimEvents.concat([{ id: id, opts: opts }]) }
            onSplitMeetingRequested: function(id, opts) { splitEvents = splitEvents.concat([{ id: id, opts: opts }]) }
            onOpenMeetingRequested: function(id) { openedIds = openedIds.concat([id]) }
            onActionNoticeDismissed: noticeDismissedCount++
        }

        TestCase {
            id: tc
            parent: view
            name: "MeetingTrimSplitActions"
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
                        // 1. Right-click context menu on ended list row has Duplicate.
                        const lv = tc.find(view, "meetingList")
                        lv.forceLayout()
                        tc.wait(50)
                        const row0 = lv.itemAtIndex(0)
                        tc.mouseClick(row0, row0.width / 3, row0.height / 2, Qt.RightButton)
                        tc.wait(40)
                        const menu = tc.find(view, "meetingRowMenu")
                        const dupBtn = tc.find(menu, "rowMenuDuplicate")
                        tc.check(tc.shown(menu) && tc.shown(dupBtn), "row context menu shows Duplicate")
                        tc.mouseClick(dupBtn, dupBtn.width / 2, dupBtn.height / 2)
                        tc.wait(40)
                        tc.check(!tc.shown(menu) && JSON.stringify(view.duplicatedIds) === '["m-end1"]',
                            "row menu Duplicate emits duplicateMeetingRequested: " + JSON.stringify(view.duplicatedIds))

                        // 2. Load a stored ended meeting with 3 lines and a stale summary.
                        const ok = fakeFeed.loadStored({
                            metadata: {
                                id: "m-end1",
                                title: "Design review",
                                started_at: "2026-11-10T15:00:00Z",
                                ended_at: "2026-11-10T15:10:00Z",
                                duration_secs: 600,
                                status: "completed",
                                chunk_count: 2,
                                audio_retained: true,
                                summary: {
                                    summary: "Overview text.",
                                    key_points: [],
                                    action_items: [],
                                    decisions: [],
                                    chapters: [],
                                    generated_at: "2026-11-10T15:11:00Z",
                                    stale: true
                                }
                            },
                            transcript: {
                                segments: [
                                    { id: 0, start_ms: 0, end_ms: 3000, text: "Opening line.", source: "microphone", speaker_id: "You", chunk_id: 0 },
                                    { id: 1, start_ms: 5000, end_ms: 9000, text: "Middle topic.", source: "loopback", speaker_id: "Remote", chunk_id: 0 },
                                    { id: 2, start_ms: 15000, end_ms: 19000, text: "Tail chatter.", source: "microphone", speaker_id: "You", chunk_id: 1 }
                                ],
                                total_chunks: 2
                            }
                        })
                        tc.check(ok, "stored meeting loaded")
                        fakeAssistant.setStoredSummary("m-end1", {
                            summary: "Overview text.",
                            key_points: [],
                            action_items: [],
                            decisions: [],
                            chapters: [],
                            generated_at: "2026-11-10T15:11:00Z",
                            stale: true
                        })
                        tc.wait(60)

                        // 3. Header More menu has Duplicate meeting on ended meeting.
                        const moreBtn = tc.find(view, "moreButton")
                        tc.mouseClick(moreBtn, moreBtn.width / 2, moreBtn.height / 2)
                        tc.wait(40)
                        const moreDup = tc.find(view, "duplicateMeetingOption")
                        tc.check(tc.shown(moreDup), "More menu shows Duplicate meeting")
                        tc.mouseClick(moreDup, moreDup.width / 2, moreDup.height / 2)
                        tc.wait(40)
                        tc.check(JSON.stringify(view.duplicatedIds) === '["m-end1","m-end1"]',
                            "More menu Duplicate emits duplicateMeetingRequested")

                        // 4. Transcript line 0 (index 0, startMs 0): Start and Split disabled, End enabled.
                        const tList = tc.find(view, "transcriptList")
                        tList.forceLayout()
                        tc.wait(50)
                        const line0 = tList.itemAtIndex(0)
                        const line1 = tList.itemAtIndex(1)
                        const cutMenu = tc.find(view, "lineCutMenu")
                        const btnStart = tc.find(cutMenu, "lineCutStart")
                        const btnEnd = tc.find(cutMenu, "lineCutEnd")
                        const btnSplit = tc.find(cutMenu, "lineCutSplit")
                        const btnConfirm = tc.find(cutMenu, "lineCutConfirm")
                        const btnCancel = tc.find(cutMenu, "lineCutCancel")

                        cutMenu.openAt(line0, line0, 0)
                        tc.wait(40)
                        tc.check(tc.shown(cutMenu), "cut menu opens on line 0")
                        tc.check(!btnStart.enabled && !btnSplit.enabled && btnEnd.enabled,
                            "line 0 at 00:00 disables Start and Split, enables End")
                        cutMenu.close()

                        // 5. Line 1: all three enabled; Cancel aborts without emitting; Confirm emits.
                        cutMenu.openAt(line1, line1, 1)
                        tc.wait(40)
                        tc.check(btnStart.enabled && btnEnd.enabled && btnSplit.enabled,
                            "line 1 enables Start, End, Split")

                        // End meeting here -> Cancel -> no trim emitted.
                        tc.mouseClick(btnEnd, btnEnd.width / 2, btnEnd.height / 2)
                        tc.wait(30)
                        tc.check(tc.shown(btnConfirm) && btnConfirm.text === "Confirm trim" && btnConfirm.danger,
                            "End meeting here requires explicit confirmation")
                        tc.check(view.trimEvents.length === 0, "no trim before confirm")
                        tc.mouseClick(btnCancel, btnCancel.width / 2, btnCancel.height / 2)
                        tc.wait(30)
                        tc.check(tc.shown(btnEnd) && view.trimEvents.length === 0, "Cancel returns to choices without trimming")

                        // End meeting here -> Confirm trim -> emits trimMeetingRequested(endLine: 1).
                        tc.mouseClick(btnEnd, btnEnd.width / 2, btnEnd.height / 2)
                        tc.wait(30)
                        tc.mouseClick(btnConfirm, btnConfirm.width / 2, btnConfirm.height / 2)
                        tc.wait(30)
                        tc.check(!tc.shown(cutMenu) && view.trimEvents.length === 1 && view.trimEvents[0].opts.endLine === 1,
                            "Confirm trim emits endLine=1: " + JSON.stringify(view.trimEvents))

                        // Start meeting here -> Confirm trim -> emits trimMeetingRequested(startLine: 1).
                        cutMenu.openAt(line1, line1, 1)
                        tc.wait(30)
                        tc.mouseClick(btnStart, btnStart.width / 2, btnStart.height / 2)
                        tc.wait(30)
                        tc.mouseClick(btnConfirm, btnConfirm.width / 2, btnConfirm.height / 2)
                        tc.wait(30)
                        tc.check(view.trimEvents.length === 2 && view.trimEvents[1].opts.startLine === 1,
                            "Confirm trim emits startLine=1: " + JSON.stringify(view.trimEvents))

                        // Split meeting here -> Confirm split -> emits splitMeetingRequested(atLine: 1).
                        cutMenu.openAt(line1, line1, 1)
                        tc.wait(30)
                        tc.mouseClick(btnSplit, btnSplit.width / 2, btnSplit.height / 2)
                        tc.wait(30)
                        tc.check(btnConfirm.text === "Confirm split", "Split confirmation button says Confirm split")
                        tc.mouseClick(btnConfirm, btnConfirm.width / 2, btnConfirm.height / 2)
                        tc.wait(30)
                        tc.check(view.splitEvents.length === 1 && view.splitEvents[0].opts.atLine === 1,
                            "Confirm split emits atLine=1: " + JSON.stringify(view.splitEvents))

                        // 6. Summary tab shows stale summary notice when summary.stale is true.
                        view.selectTab("summary")
                        tc.wait(40)
                        const staleNotice = tc.find(view, "summaryStaleNotice")
                        tc.check(tc.shown(staleNotice), "SummaryPane shows stale summary notice")
                        fakeAssistant.summaryStale = false
                        tc.wait(30)
                        tc.check(!tc.shown(staleNotice), "stale summary notice hides once fresh")

                        // 7. Action notice banner opens newly created Part 2 / duplicate.
                        view.actionNotice = { text: "Split into two meetings.", openId: "m-part2", openLabel: "Open Part 2" }
                        tc.wait(30)
                        const openBtn = tc.find(view, "actionNoticeOpen")
                        tc.check(tc.shown(openBtn) && openBtn.text === "Open Part 2", "actionNotice Open Part 2 shown")
                        tc.mouseClick(openBtn, openBtn.width / 2, openBtn.height / 2)
                        tc.wait(30)
                        tc.check(JSON.stringify(view.openedIds) === '["m-part2"]' && view.noticeDismissedCount === 1,
                            "Open Part 2 opens new meeting and dismisses notice")

                        // 8. Live recording hides Duplicate & Trim / Split.
                        fakeFeed.status = "recording"
                        fakeFeed.ended = false
                        tc.wait(30)
                        const tPane = tc.find(view, "transcriptPane")
                        tc.check(!tPane.canTrimSplit, "Trim / Split disabled while live recording")

                        console.info("MEETING_TRIM_SPLIT_PASS " + tc.passed)
                        Qt.exit(0)
                    } catch (e) {
                        console.error("MEETING_TRIM_SPLIT_FAIL " + e.message)
                        Qt.exit(1)
                    }
                }
            }
        }
    }
}
