import QtQuick
import QtTest
import Quickshell

Item {
  id: host

  EnginePicker {
    id: picker
    voxtypeBinary: __BIN__
    configPath: __CONFIG__
    runtimeDir: __RUNTIME__
  }

  TestCase {
    id: tc
    name: "QuickshellEnginePicker"
    when: false
    property bool started: false
    property string failure: ""

    Timer {
      interval: 100
      running: !tc.started
      repeat: true
      onTriggered: {
        tc.started = true
        try {
          tc.drive()
        } catch (e) {
          if (tc.failure === "") tc.failure = String(e && e.message ? e.message : e)
        }
        console.log(tc.failure === "" ? "QS_PICKER_PASS " + __SCENARIO__
                                      : "QS_PICKER_FAIL " + __SCENARIO__ + ": " + tc.failure)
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
      var until = Date.now() + (timeout || 5000)
      while (Date.now() < until) {
        if (predicate()) return
        wait(50)
      }
      check(false, "timed out: " + message)
    }

    function names() {
      var out = []
      for (var i = 0; i < picker.engines.length; i++) out.push(picker.engines[i].name)
      return out
    }

    function findRow(name) {
      for (var i = 0; i < picker.engines.length; i++) {
        if (picker.engines[i].name === name) return picker.engines[i]
      }
      return null
    }

    function drive() {
      picker.open = true
      if (__SCENARIO__ === "v2-catalog") {
        waitFor(function() {
          var row = tc.findRow("parakeet")
          return picker.activeEngine === "parakeet" && row && row.blurb.indexOf("1/2 installed") !== -1
        }, "engines and models loaded for v2-catalog")
        var list = names()
        check(list.indexOf("whisper") !== -1, "whisper listed")
        check(list.indexOf("parakeet") !== -1, "parakeet listed")
        check(list.indexOf("cohere") !== -1, "cohere listed")
        check(list.indexOf("gguf") !== -1, "gguf listed")
        check(list.indexOf("omnilingual") === -1, "retired inactive omnilingual hidden: " + JSON.stringify(list))
        check(list.indexOf("openvino") === -1, "openvino hidden: " + JSON.stringify(list))
        check(picker.backendSummary.indexOf("VoxASR") !== -1,
              "VoxASR backend summary shown: " + picker.backendSummary)
        for (var i = 0; i < picker.engines.length; i++) {
          check(picker.engines[i].blurb.indexOf("not compiled") === -1
                && picker.engines[i].blurb.indexOf("not in this build") === -1,
                "no not-compiled confusion in blurb: " + picker.engines[i].blurb)
        }
        check(picker.compiledFeatures.indexOf("cohere") !== -1, "cohere marked compiled")
        check(picker.compiledFeatures.indexOf("gguf") !== -1, "gguf marked compiled")
      } else if (__SCENARIO__ === "retired-active") {
        waitFor(function() { return picker.activeEngine === "omnilingual" }, "active retired engine detected")
        var rList = names()
        check(rList.indexOf("omnilingual") !== -1, "active retired engine stays visible for migration awareness")
        check(tc.findRow("omnilingual").blurb.indexOf("retired in 2.0") !== -1,
              "retired blurb shown: " + tc.findRow("omnilingual").blurb)
        check(tc.findRow("omnilingual").blurb.indexOf("not compiled") === -1
              && tc.findRow("omnilingual").blurb.indexOf("not in this build") === -1,
              "retired row must not add not-compiled noise: " + tc.findRow("omnilingual").blurb)
        check(rList.indexOf("dolphin") === -1, "inactive retired dolphin stays hidden")
      } else {
        check(false, "unknown scenario " + __SCENARIO__)
      }
    }
  }

  Timer { interval: 15000; running: true; onTriggered: { console.log("QS_PICKER_FAIL timeout"); Qt.quit() } }
}
