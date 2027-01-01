import QtQuick
import Quickshell.Io
import "MeetingText.js" as MT


// The meeting view's subprocesses: `voxtype meeting …` and the one config read
// it needs. Kept apart from VoxtypeCli so the Settings panel's process plumbing
// is untouched, but built the same way: every call is a CliProcess, so a
// binary that cannot start is reported instead of silently doing nothing.
//
// Actions run one at a time, in order. A rename of a merged speaker chip is
// one `meeting label` per speaker key, and a pause queued behind a label must
// still happen.
Item {
  id: root

  // The binary to run: VoxtypeCli.bin, so dev.json applies here too.
  property string bin: "voxtype"

  // The action running now ("pause", "label", …), or "".
  readonly property string busy: actionProc.running || actionProc.startPending ? actionProc.action : ""
  property var queue: []

  signal actionFinished(string action, bool ok, string message)
  signal showOnStartRead(bool show)

  function enqueue(action, args, extra) {
    var next = root.queue.slice()
    next.push({ action: action, args: [root.bin].concat(args), extra: extra || null })
    root.queue = next
    root.pump()
  }

  function pump() {
    if (actionProc.running || actionProc.startPending || root.queue.length === 0) return
    var op = root.queue[0]
    root.queue = root.queue.slice(1)
    actionProc.action = op.action
    actionProc.extra = op.extra
    actionProc.err = ""
    actionProc.out = ""
    actionProc.launch(op.args)
  }

  function pause() { root.enqueue("pause", ["meeting", "pause"]) }
  // Record that the recording-consent notice was read.
  function ackNotice() { root.enqueue("notice", ["meeting", "notice", "--ack"]) }
  function resume() { root.enqueue("resume", ["meeting", "resume"]) }
  function stop() { root.enqueue("stop", ["meeting", "stop"]) }

  function start(title) {
    var args = ["meeting", "start"]
    var t = String(title || "").trim()
    if (t !== "") args.push("--title", t)
    root.enqueue("start", args)
  }

  // One label per key, each reported on its own.
  function label(meeting, keys, name) {
    for (var i = 0; i < keys.length; i++)
      root.enqueue("label", ["meeting", "label", meeting || "latest", String(keys[i]), String(name)],
                   { key: String(keys[i]), name: String(name) })
  }

  // Move one line to another speaker: an existing ID or display name, or a new
  // name. `extra` comes back with reassignFinished, so the caller can roll its
  // optimistic change back.
  function reassign(meeting, segId, speaker, extra) {
    root.enqueue("reassign", ["meeting", "reassign", meeting || "latest", String(segId), String(speaker), "--json"], extra)
  }

  function restoreSpeaker(meeting, segId, extra) {
    root.enqueue("reassign", ["meeting", "reassign", meeting || "latest", String(segId), "--reset", "--json"], extra)
  }

  // `segment` is the updated segment from --json, or null if it printed none.
  signal reassignFinished(var extra, bool ok, string message, var segment)

  // A note and/or highlight on one line; neither removes the annotation.
  // Annotating replaces what was there, so both are always sent.
  function annotate(meeting, segId, text, highlight, extra) {
    var t = String(text || "").trim()
    var args = ["meeting", "annotate", meeting || "latest", String(segId)]
    if (t === "" && !highlight) args.push("--remove")
    else {
      if (t !== "") args.push(t)
      if (highlight) args.push("--highlight")
    }
    args.push("--json")
    root.enqueue("annotate", args, extra)
  }

  signal annotateFinished(var extra, bool ok, string message, var segment)

  // A line's text, after the call.
  function editText(meeting, segId, text, extra) {
    root.enqueue("edit", ["meeting", "edit", meeting || "latest", String(segId), String(text), "--json"], extra)
  }

  // A meeting's title (`meeting title <id> "<title>" --json`). `result` is
  // its answer, {meeting_id, title (as stored), previous_title, live,
  // labelled (speakers a finished meeting's title named)}, or null.
  function retitle(meeting, title, extra) {
    root.enqueue("title", ["meeting", "title", meeting || "latest", String(title), "--json"], extra)
  }
  signal retitleFinished(var extra, bool ok, string message, var result)

  // Back to the transcribed text.
  function resetText(meeting, segId, extra) {
    root.enqueue("edit", ["meeting", "edit", meeting || "latest", String(segId), "--reset", "--json"], extra)
  }

  // A meeting removed for good (`meeting delete <id> --force`).
  function deleteMeeting(meeting, extra) {
    root.enqueue("delete", ["meeting", "delete", String(meeting), "--force"], extra)
  }
  signal deleteMeetingFinished(var extra, bool ok, string message)

  // Trim an ended meeting from its start and/or end (`meeting trim`).
  // `opts`: { startLine?, endLine?, start?, end?, regenerateSummary? }.
  function trimMeeting(meeting, opts, extra) {
    var o = opts || ({})
    var args = ["meeting", "trim", meeting || "latest"]
    if (o.startLine !== undefined && o.startLine !== null) args.push("--start-line", String(o.startLine))
    else if (o.start !== undefined && o.start !== null && String(o.start) !== "") args.push("--start", String(o.start))
    if (o.endLine !== undefined && o.endLine !== null) args.push("--end-line", String(o.endLine))
    else if (o.end !== undefined && o.end !== null && String(o.end) !== "") args.push("--end", String(o.end))
    if (o.regenerateSummary) args.push("--regenerate-summary")
    args.push("--json")
    root.enqueue("trim", args, extra)
  }
  signal trimMeetingFinished(var extra, bool ok, string message, var result)

  // Duplicate an ended meeting into a fresh copy (`meeting duplicate`).
  function duplicateMeeting(meeting, title, extra) {
    var args = ["meeting", "duplicate", String(meeting)]
    var t = String(title || "").trim()
    if (t !== "") args.push("--title", t)
    args.push("--json")
    root.enqueue("duplicate", args, extra)
  }
  signal duplicateMeetingFinished(var extra, bool ok, string message, var result)

  // Split an ended meeting into two separate meetings (`meeting split`).
  // `opts`: { atLine?, at?, titlePart2?, regenerateSummary? }.
  function splitMeeting(meeting, opts, extra) {
    var o = opts || ({})
    var args = ["meeting", "split", meeting || "latest"]
    if (o.atLine !== undefined && o.atLine !== null) args.push("--at-line", String(o.atLine))
    else if (o.at !== undefined && o.at !== null && String(o.at) !== "") args.push("--at", String(o.at))
    var t2 = String(o.titlePart2 || "").trim()
    if (t2 !== "") args.push("--title-part2", t2)
    if (o.regenerateSummary) args.push("--regenerate-summary")
    args.push("--json")
    root.enqueue("split", args, extra)
  }
  signal splitMeetingFinished(var extra, bool ok, string message, var result)

  // A line removed for good (after the view's undo window).
  function deleteLine(meeting, segId, extra) {
    root.enqueue("delete-line", ["meeting", "delete-line", meeting || "latest", String(segId), "--json"], extra)
  }

  signal segmentActionFinished(string action, var extra, bool ok, string message, var segment)

  // `[meeting] show_view_on_start`, then `[meeting] view`. A CLI that
  // predates either key exits non-zero on it; that reads as the default,
  // which is on, in this view.
  function readShowOnStart() {
    if (configProc.running) return
    configProc.out = ""
    configProc.launch([root.bin, "config", "get", "meeting.show_view_on_start"])
  }

  signal labelApplied(string key, string name)

  MeetingProcess {
    id: actionProc
    property string action: ""
    property var extra: null
    property string err: ""
    property string out: ""

    stdout: StdioCollector {
      waitForEnd: true
      onStreamFinished: actionProc.out = String(text || "").trim()
    }
    stderr: StdioCollector {
      waitForEnd: true
      onStreamFinished: actionProc.err = String(text || "").trim()
    }
    onExited: function(exitCode) {
      var action = actionProc.action
      var extra = actionProc.extra
      var ok = exitCode === 0
      var what = action === "annotate" ? "notes on lines" : action === "reassign" ? "moving lines"
        : action === "edit" ? "editing lines" : action === "delete-line" ? "deleting lines"
        : action === "title" ? "renaming meetings" : action === "delete" ? "deleting meetings"
        : action === "trim" ? "trimming meetings" : action === "duplicate" ? "duplicating meetings"
        : action === "split" ? "splitting meetings"
        : "voxtype meeting " + action
      var message = ok ? "" : (MT.cliProblem(actionProc.err, what) || ("voxtype meeting " + action + " exited " + exitCode))
      actionProc.action = ""
      if (ok && action === "label" && extra) root.labelApplied(extra.key, extra.name)
      if (action === "delete") root.deleteMeetingFinished(extra, ok, message)
      if (action === "title" || action === "trim" || action === "duplicate" || action === "split") {
        var result = null
        if (ok) {
          try { result = JSON.parse(actionProc.out) } catch (e) { result = null }
          if (!result || typeof result !== "object") result = null
        }
        if (action === "title") root.retitleFinished(extra, ok, message, result)
        else if (action === "trim") root.trimMeetingFinished(extra, ok, message, result)
        else if (action === "duplicate") root.duplicateMeetingFinished(extra, ok, message, result)
        else root.splitMeetingFinished(extra, ok, message, result)
      }
      if (action === "reassign" || action === "annotate" || action === "edit" || action === "delete-line") {
        var segment = null
        if (ok) {
          try { segment = JSON.parse(actionProc.out) } catch (e) { segment = null }
          if (segment && segment.segment && segment.id === undefined) segment = segment.segment
          if (!segment || typeof segment !== "object" || segment.id === undefined) segment = null
        }
        if (action === "reassign") root.reassignFinished(extra, ok, message, segment)
        else if (action === "annotate") root.annotateFinished(extra, ok, message, segment)
        else root.segmentActionFinished(action, extra, ok, message, segment)
      }
      root.actionFinished(action, ok, message)
      Qt.callLater(root.pump)
    }
    onFailedToStart: {
      var action = actionProc.action
      var extra = actionProc.extra
      var message = MT.missingCli(root.bin)
      actionProc.action = ""
      if (action === "reassign") root.reassignFinished(extra, false, message, null)
      if (action === "annotate") root.annotateFinished(extra, false, message, null)
      if (action === "edit" || action === "delete-line") root.segmentActionFinished(action, extra, false, message, null)
      if (action === "title") root.retitleFinished(extra, false, message, null)
      if (action === "trim") root.trimMeetingFinished(extra, false, message, null)
      if (action === "duplicate") root.duplicateMeetingFinished(extra, false, message, null)
      if (action === "split") root.splitMeetingFinished(extra, false, message, null)
      if (action === "delete") root.deleteMeetingFinished(extra, false, message)
      root.actionFinished(action, false, message)
      Qt.callLater(root.pump)
    }
  }

  MeetingProcess {
    id: configProc
    property string out: ""

    stdout: StdioCollector {
      waitForEnd: true
      onStreamFinished: configProc.out = String(text || "").trim()
    }
    onExited: function(exitCode) {
      if (exitCode === 0 && configProc.out === "false") {
        root.showOnStartRead(false)
        return
      }
      // On: unless `[meeting] view` sends meetings to another view (the
      // GTK4 window, a terminal, or none), which the daemon opens instead.
      viewProc.out = ""
      viewProc.launch([root.bin, "config", "get", "meeting.view"])
    }
    onFailedToStart: root.showOnStartRead(true)
  }

  MeetingProcess {
    id: viewProc
    property string out: ""

    stdout: StdioCollector {
      waitForEnd: true
      onStreamFinished: viewProc.out = String(text || "").trim().toLowerCase()
    }
    // A CLI without the key exits non-zero: that is the Quickshell view.
    onExited: function(exitCode) {
      var other = ["gtk4", "gtk", "terminal", "tui", "none", "off", "disabled"]
      root.showOnStartRead(exitCode !== 0 || other.indexOf(viewProc.out) === -1)
    }
    onFailedToStart: root.showOnStartRead(true)
  }
}
