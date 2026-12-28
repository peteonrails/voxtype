import QtQuick
import QtTest
import Quickshell
import "components"

// Driven by test-history-error-clear.py. The real HistoryWindow and
// HistoryPanel against a scripted client: the first requests fail the way a
// voxtype without `history` fails, later ones answer. The red error line must
// go once the CLI answers, and on the next open.
Item {
  id: host

  QtObject {
    id: client
    // Whether the "binary" knows `history` yet.
    property bool healthy: false
    // A copy that fails even with a healthy CLI.
    property bool copyFails: false
    property var commands: []
    signal historyReply(string token, bool ok, var value, string message)

    function historyRequest(token, args) {
      var list = client.commands.slice()
      list.push(args.join(" "))
      client.commands = list
      var broken = "error: unrecognized subcommand 'history'"
      var state = { enabled: true, paused: false, retention_days: 30 }
      Qt.callLater(function() {
        if (!client.healthy) {
          client.historyReply(token, false, null, broken)
          return
        }
        if (args[0] === "list") {
          client.historyReply(token, true, { enabled: true, paused: false, retention_days: 30, entries: [] }, "")
          return
        }
        if (args[0] === "copy" && client.copyFails) {
          client.historyReply(token, false, { error: "Copy did not complete: no wl-copy" }, "")
          return
        }
        client.historyReply(token, true, state, "")
      })
    }
  }

  HistoryWindow {
    id: win
    client: client
    visible: false
  }

  TestCase {
    id: tc
    name: "HistoryErrorClear"
    when: true
    property string failure: ""

    function check(ok, message) {
      if (!ok) {
        tc.failure = message
        throw new Error(message)
      }
    }

    function waitFor(predicate, message) {
      var until = Date.now() + 4000
      while (Date.now() < until) {
        if (predicate()) return
        wait(25)
      }
      check(false, "timed out: " + message)
    }

    function find(item, name) {
      if (!item) return null
      if (item.objectName === name) return item
      var kids = item.children || []
      for (var i = 0; i < kids.length; i++) {
        var hit = find(kids[i], name)
        if (hit) return hit
      }
      return null
    }

    function panel() {
      var p = win.contentItem.children[0]
      check(p && p.applyState !== undefined, "the HistoryPanel")
      return p
    }
    function line() { return find(panel(), "historyErrorLine") }
    function red() { return line().visible ? String(line().text) : "" }
    function settle() { waitFor(function() { return panel().pending === "" && panel().listPending === "" }, "requests done") }

    function test_errors_clear() {
      try {
        var p = panel()
        p.live = false
        // A broken binary: the open's list read and an Enable both fail.
        win.refresh()
        settle()
        check(red().indexOf("unrecognized subcommand 'history'") !== -1, "list error shown: " + red())
        p.changeState("enable")
        settle()
        check(p.stateText === "History state unavailable", "state unavailable: " + p.stateText)
        check(red().indexOf("unrecognized subcommand 'history'") !== -1, "state error shown: " + red())

        // The binary is fixed; the next read (here the 2 s poll's) answers.
        client.healthy = true
        p.refresh()
        settle()
        check(p.stateText === "History on", "state read back: " + p.stateText)
        check(p.errorText === "" && p.listErrorText === "", "errors cleared: " + p.errorText + " | " + p.listErrorText)
        check(!line().visible, "red line gone: " + red())

        // An action's own error is not wiped by a background read.
        client.copyFails = true
        p.requestAction("copy", ["copy", "20261129-000000-abcdef"])
        settle()
        check(red().indexOf("Copy did not complete") === 0, "copy error shown: " + red())
        p.refresh()
        settle()
        check(red().indexOf("Copy did not complete") === 0, "copy error kept by a poll: " + red())

        // A fresh open starts clean.
        win.refresh()
        settle()
        check(!line().visible && p.errorText === "", "cleared on reopen: " + red())

        // A broken binary at the next open shows its error again.
        client.healthy = false
        win.refresh()
        settle()
        check(red().indexOf("unrecognized subcommand 'history'") !== -1, "error on a broken reopen: " + red())
      } catch (e) {
        if (tc.failure === "") tc.failure = String(e && e.message ? e.message : e)
      }
      console.log(tc.failure === "" ? "HISTORY_ERROR_CLEAR_PASS" : "HISTORY_ERROR_CLEAR_FAIL: " + tc.failure)
      Qt.callLater(Qt.quit)
    }
  }
}
