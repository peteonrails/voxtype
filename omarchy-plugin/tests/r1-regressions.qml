import QtQuick
import QtTest
import Quickshell
import "plugin" as Plugin

Item {
  id: host
  Plugin.Panel { id: panel; manifest: ({__sourceDir: __PLUGIN__}) }

  TestCase {
    id: tc
    parent: panel.renderTest
    name: "R1Regressions"
    when: false
    property bool started: false
    property string failure: ""

    Timer {
      interval: 100
      running: !tc.started
      repeat: true
      onTriggered: {
        if (!panel.opened || panel.keys.length === 0) return
        if (!panel.adviseReport) return
        tc.started = true
        try {
          if (__SCENARIO__ === "omarchy-no-openvino") tc.driveNoOpenvino()
          else if (__SCENARIO__ === "open-health-async") tc.driveOpenHealthAsync()
          else tc.check(false, "unknown scenario " + __SCENARIO__)
        } catch (e) {
          if (tc.failure === "") tc.failure = String(e && e.message ? e.message : e)
        }
        console.log(tc.failure === "" ? "R1_REG_PASS " + __SCENARIO__
                                      : "R1_REG_FAIL " + __SCENARIO__ + ": " + tc.failure)
        Qt.callLater(Qt.quit)
      }
    }

    function check(ok, message) {
      if (!ok) {
        tc.failure = message
        throw new Error(message)
      }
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

    function findByType(item, prefix) {
      if (!item) return null
      if (String(item).indexOf(prefix) === 0) return item
      var kids = item.children || []
      for (var i = 0; i < kids.length; i++) {
        var hit = findByType(kids[i], prefix)
        if (hit) return hit
      }
      return null
    }

    function driveNoOpenvino() {
      var picker = findByType(panel.renderTest, "EnginePicker")
      check(picker !== null, "EnginePicker present")
      var backend = find(picker, "localBackendInfo")
      check(backend !== null && String(backend.text).indexOf("VoxASR") !== -1,
            "passive VoxASR backend displayed: " + (backend ? backend.text : "null"))
      var values = picker.familyOptions.map(function(o) { return o.value })
      check(values.indexOf("openvino") === -1,
            "OpenVINO must not be advertised in Model family filter: " + JSON.stringify(values))
      check(values.indexOf("all") !== -1 && values.indexOf("parakeet") !== -1,
            "All families and Parakeet present: " + JSON.stringify(values))
    }

    function driveOpenHealthAsync() {
      check(panel.sections.indexOf("Health") !== -1,
            "Health section present: " + JSON.stringify(panel.sections))
      check(panel.activeSection === "Health",
            "expected activeSection 'Health' after delayed advise load, got '" + panel.activeSection + "'")
      var summary = find(panel.renderTest, "healthSummaryText")
      check(summary !== null && summary.text.indexOf("All good") !== -1,
            "empty advise report renders healthy summary: " + (summary ? summary.text : "null"))
    }
  }

  Component.onCompleted: Qt.callLater(function() {
    panel.open(__SCENARIO__ === "open-health-async" ? '{"section":"Health"}' : '{"section":"Local"}')
  })
  Timer { interval: 15000; running: true; onTriggered: { console.log("R1_REG_FAIL timeout"); Qt.quit() } }
}
