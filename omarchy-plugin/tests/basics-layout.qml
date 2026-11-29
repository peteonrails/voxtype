import QtQuick
import QtTest
import Quickshell
import "plugin" as Plugin

// Driven by test-basics-layout.py. The panel against the fake dictation CLI
// carrying a real build's schema (pages, basics, labels and groups): the page
// list follows the TUI, Basics shows its six settings by key plus the
// problems, and the other pages hold what they hold on the TUI. Saves one
// screenshot per page visited when __EVIDENCE__ is set.
Item {
  id: host
  Plugin.Panel { id: panel; manifest: ({__sourceDir: __PLUGIN__}) }

  TestCase {
    id: tc
    parent: panel.renderTest
    name: "BasicsLayout"
    when: false
    property bool started: false
    property string failure: ""
    property int engineLoads: 0
    property int modelLoads: 0

    readonly property string scenario: __SCENARIO__
    readonly property string evidence: __EVIDENCE__
    readonly property string theme: __THEME__

    Connections {
      target: panel.cliTest
      function onEnginesLoaded(list) { tc.engineLoads++ }
      function onModelsLoaded(engines) { tc.modelLoads++ }
    }

    Component.onCompleted: panel.open("{}")

    Timer {
      interval: 100
      running: !tc.started
      repeat: true
      onTriggered: {
        if (!panel.opened || panel.keys.length === 0 || tc.engineLoads === 0 || tc.modelLoads === 0) return
        tc.started = true
        try {
          if (tc.scenario === "local") tc.driveLocal()
          else if (tc.scenario === "cloud") tc.driveCloud()
          else tc.check(false, "unknown scenario " + tc.scenario)
        } catch (e) {
          if (tc.failure === "") tc.failure = String(e && e.message ? e.message : e)
        }
        console.log(tc.failure === "" ? "BASICS_LAYOUT_PASS " + tc.scenario
                                      : "BASICS_LAYOUT_FAIL " + tc.scenario + ": " + tc.failure)
        Qt.callLater(Qt.quit)
      }
    }

    function check(ok, message) {
      if (!ok) {
        tc.failure = message
        throw new Error(message)
      }
    }

    function waitFor(predicate, message, timeout) {
      var until = Date.now() + (timeout || 6000)
      while (Date.now() < until) {
        if (predicate()) return
        wait(50)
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

    function shown(item) {
      if (!item) return false
      for (var p = item; p; p = p.parent) if (!p.visible) return false
      return true
    }

    function isShown(name) { return shown(find(panel.renderTest, name)) }

    function shot(label) {
      if (tc.evidence === "") return
      var done = false
      wait(300)
      panel.renderTest.grabToImage(function(result) {
        result.saveToFile(tc.evidence + "/" + label + "-" + tc.theme + ".png")
        done = true
      })
      waitFor(function() { return done }, "grab " + label)
    }

    function go(section) {
      panel.activeSection = section
      var scroller = find(panel.renderTest, "formScroller")
      if (scroller) scroller.contentItem.contentY = 0
      wait(200)
    }

    // The keys of the rows the form is drawing, in order.
    function rowKeys() {
      var out = []
      var keys = panel.formTest.visibleKeys
      for (var i = 0; i < keys.length; i++) out.push(String(keys[i].key))
      return out
    }

    function rowFor(key) {
      var keys = panel.formTest.visibleKeys
      for (var i = 0; i < keys.length; i++)
        if (String(keys[i].key) === key) return panel.formTest.rowItem(panel.formTest.leadingRows + i)
      return null
    }

    function checkPages(expected) {
      check(JSON.stringify(panel.sections) === JSON.stringify(expected),
            "pages " + JSON.stringify(panel.sections))
      check(JSON.stringify(panel.groupStarts) === JSON.stringify(["Engine", "Notifications", "Meeting"]),
            "group starts " + JSON.stringify(panel.groupStarts))
    }

    function driveLocal() {
      checkPages(["Basics", "Engine", "Profiles", "Hotkey", "Audio", "Voice detection", "Output",
                  "Text cleanup", "Notifications", "On-screen display", "Status", "Meeting", "History",
                  "Advanced", "Build"])
      check(panel.activeSection === "Basics", "opens on Basics, not " + panel.activeSection)
      check(JSON.stringify(rowKeys()) === JSON.stringify(["dictation.source", "parakeet.model", "hotkey.key",
                                                           "hotkey.mode", "output.mode", "osd.enabled"]),
            "Basics rows " + JSON.stringify(rowKeys()))
      var engineRow = rowFor("dictation.source")
      check(engineRow && engineRow.control.specLabel === "Engine", "engine row label")
      check(engineRow.control.controlKind === "inline", "Local/Cloud shown inline")
      waitFor(function() { return isShown("problem:download") }, "the model download problem")
      check(panel.formTest.rowCount === 7, "six settings and one problem, got " + panel.formTest.rowCount)
      shot("basics")

      // Inline choices write the config value, not the word on the chip.
      var mode = rowFor("hotkey.mode")
      check(mode.control.controlKind === "inline", "hotkey mode inline")
      mode.control.activate()
      waitFor(function() { var r = rowFor("hotkey.mode"); return r && String(r.control.spec.value) === "toggle" },
              "hotkey.mode toggled")

      go("Engine")
      waitFor(function() { return isShown("dictationSourceCard") }, "flipper on Engine")
      shot("engine-local")
      panel.setupView = "cloud"
      waitFor(function() { return isShown("cloudSetupCard") }, "cloud setup")
      shot("engine-cloud")
      panel.setupView = "local"

      go("Text cleanup")
      check(panel.formTest.showReplacements, "replacements folded into Text cleanup")
      check(panel.sections.indexOf("Replacements") === -1, "no Replacements page")
      shot("text-cleanup")
      var flick = find(panel.renderTest, "formScroller").contentItem
      flick.contentY = Math.max(0, flick.contentHeight - flick.height)
      shot("text-cleanup-replacements")

      go("Meeting")
      var first = panel.formTest.tableHeading(0)
      check(first === "General", "Meeting's first heading: " + first)
      shot("meeting")

      go("Build")
      waitFor(function() { return isShown("buildPage") }, "the Build page")
      shot("build")
    }

    function driveCloud() {
      check(panel.activeSection === "Basics", "opens on Basics")
      check(JSON.stringify(rowKeys()) === JSON.stringify(["dictation.source", "elevenlabs.model", "hotkey.key",
                                                           "hotkey.mode", "output.mode", "osd.enabled"]),
            "Basics rows " + JSON.stringify(rowKeys()))
      waitFor(function() { return isShown("problem:key") }, "the API key problem")
      check(!isShown("problem:download"), "a local problem while Cloud is in use")
      shot("basics-cloud")
      var fix = find(panel.renderTest, "problem:key")
      fix.activate()
      waitFor(function() { return panel.activeSection === panel.engineSection && isShown("cloudSetupCard") },
              "Set up opens the cloud setup")
      shot("engine-cloud-from-basics")
    }
  }
}
