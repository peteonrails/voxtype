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
    name: "M3Ux"
    when: false
    property bool started: false
    property string failure: ""

    Timer {
      interval: 100
      running: !tc.started
      repeat: true
      onTriggered: {
        if (!panel.opened || panel.keys.length === 0) return
        if (__SCENARIO__ === "firstrun" && (!panel.firstRun || !panel.recommendInfo)) return
        if (__SCENARIO__ !== "firstrun" && !panel.adviseReport) return
        tc.started = true
        try {
          if (__SCENARIO__ === "health") tc.driveHealth()
          else if (__SCENARIO__ === "firstrun") tc.driveFirstRun()
          else if (__SCENARIO__ === "settings") tc.driveSettings()
          else tc.check(false, "unknown scenario " + __SCENARIO__)
        } catch (e) {
          if (tc.failure === "") tc.failure = String(e && e.message ? e.message : e)
        }
        console.log(tc.failure === "" ? "M3_UX_PASS " + __SCENARIO__
                                      : "M3_UX_FAIL " + __SCENARIO__ + ": " + tc.failure)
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
      return item !== null && item.visible && item.width > 0 && item.height > 0
    }

    function click(item, what) {
      check(item !== null && item.enabled, what + " missing or disabled")
      item.clicked()
    }

    function findRow(key) {
      var form = panel.formTest
      if (!form) return null
      var res = null
      ;(function walk(item) {
        if (!item || res) return
        if (item.specKey === key) { res = item; return }
        var kids = item.children || []
        for (var i = 0; i < kids.length; i++) walk(kids[i])
      })(form)
      return res
    }

    function driveHealth() {
      check(panel.sections.indexOf("Health") !== -1, "Health section present: " + JSON.stringify(panel.sections))
      check(panel.ipcTest.section("Health") === "ok", "switch to Health")
      waitFor(function() { return panel.activeSection === "Health" }, "Health section active")
      var summary = find(panel.renderTest, "healthSummaryText")
      waitFor(function() { return summary && summary.visible && summary.text.indexOf("2 configuration suggestions") !== -1 },
              "Health summary shows 2 suggestions: " + (summary ? summary.text : "null"))

      // Preview & Apply first suggestion
      click(find(panel.renderTest, "healthReview:output.kwin-type"), "Preview")
      var prev = find(panel.renderTest, "healthPreview:output.kwin-type")
      waitFor(function() { return prev && prev.visible && prev.text.indexOf("kwin-type") !== -1 },
              "preview text shows kwin-type")

      click(find(panel.renderTest, "healthApply:output.kwin-type"), "Apply")
      waitFor(function() { return find(panel.renderTest, "healthSuggestion:output.kwin-type") === null },
              "applied suggestion removed from pending list")
      waitFor(function() { return shown(find(panel.renderTest, "healthUndo")) }, "Undo button shown")

      // Undo restores it
      click(find(panel.renderTest, "healthUndo"), "Undo")
      waitFor(function() { return find(panel.renderTest, "healthSuggestion:output.kwin-type") !== null },
              "undone suggestion restored")

      // Clean up 1.x binaries on legacy card
      click(find(panel.renderTest, "healthCleanupBinaries:binary.legacy-1x-artifacts"), "Cleanup binaries")
      waitFor(function() { return shown(find(panel.renderTest, "healthBinaryCleanupResult")) },
              "binary cleanup result shown")
      waitFor(function() { return !shown(find(panel.renderTest, "healthCleanupBinaries:binary.legacy-1x-artifacts")) },
              "cleanup binaries button hidden when only root-only artifacts remain")

      // Dismiss remaining suggestion
      click(find(panel.renderTest, "healthDismiss:binary.legacy-1x-artifacts"), "Dismiss")
      waitFor(function() { return find(panel.renderTest, "healthSuggestion:binary.legacy-1x-artifacts") === null },
              "dismissed suggestion removed")

      // Benchmark & Calibrate
      click(find(panel.renderTest, "healthBenchmark"), "Benchmark")
      waitFor(function() { return panel.adviseReport && panel.adviseReport.benchmark !== null },
              "benchmark info loaded")
      click(find(panel.renderTest, "healthCalibrate"), "Calibrate")
      waitFor(function() { return !panel.opened }, "panel closes before terminal calibration")
      wait(300)
    }

    function driveFirstRun() {
      var page = find(panel.renderTest, "firstRunPage")
      waitFor(function() { return shown(page) }, "FirstRunPage shown")
      var langDrop = find(panel.renderTest, "firstRunLanguage")
      check(shown(langDrop), "language dropdown shown")
      check(langDrop.options.length >= 2, "language options populated")
      langDrop.changed("fr")
      waitFor(function() {
        return panel.recommendInfo && panel.recommendInfo.recommendation
          && panel.recommendInfo.recommendation.requested_language === "fr"
      }, "French recommendation fetched")
      click(find(panel.renderTest, "firstRunCalibrate"), "First-run Calibrate")
      waitFor(function() { return !panel.opened }, "panel closes before terminal calibration")
      wait(300)
    }

    function driveSettings() {
      // Check Cohere transcript_mode labels
      panel.ipcTest.section("Local")
      waitFor(function() { return panel.activeSection === "Local" }, "Local section active")
      var tm = findRow("cohere.transcript_mode")
      check(tm !== null, "cohere.transcript_mode row exists")
      check(tm.optionList.length === 2, "2 transcript_mode options")
      check(tm.optionList[0].label === "Verbatim (exact words)", "verbatim label: " + tm.optionList[0].label)
      check(tm.optionList[1].label === "Clean (remove fillers)", "clean label: " + tm.optionList[1].label)

      // Check Output section: output.driver_order (string_list + kwin-type placeholder)
      panel.ipcTest.section("Output")
      waitFor(function() { return panel.activeSection === "Output" }, "Output section active")
      var dorder = findRow("output.driver_order")
      check(dorder !== null, "output.driver_order row exists")
      check(dorder.currentText === "wtype, dotool", "driver_order formatted: " + dorder.currentText)
      check(dorder.helpNote.indexOf("kwin-type") !== -1, "kwin-type in helpNote: " + dorder.helpNote)
      check(dorder.placeholder === "Default (auto)", "driver_order placeholder: " + dorder.placeholder)
      var tf = find(dorder, "settingTextField")
      check(shown(tf), "string_list text field shown")
      tf.text = "kwin-type, dotool"
      tf.editingFinished()
      waitFor(function() {
        var r = findRow("output.driver_order")
        return r && r.spec && r.spec.value && r.spec.value.length > 0 && r.spec.value[0] === "kwin-type"
      }, "output.driver_order saved with kwin-type")

      // Empty string clears output.driver_order via unset (not invalid empty set)
      dorder = findRow("output.driver_order")
      tf = find(dorder, "settingTextField")
      tf.text = ""
      tf.editingFinished()
      waitFor(function() {
        var r = findRow("output.driver_order")
        return r && r.spec && (!r.spec.value || r.spec.value.length === 0)
      }, "output.driver_order unset when cleared")

      // Check Text cleanup section: Unified Vocabulary & Audio Calibration button
      panel.ipcTest.section("Text cleanup")
      waitFor(function() { return panel.activeSection === "Text cleanup" }, "Text cleanup active")
      var vTerms = findRow("vocabulary.terms")
      var vFile = findRow("vocabulary.terms_file")
      check(vTerms !== null && vFile !== null, "vocabulary rows present in Text cleanup")
      check(vTerms.currentText === "Voxtype, Hyprland", "vocabulary.terms formatted: " + vTerms.currentText)

      panel.ipcTest.section("Audio")
      waitFor(function() { return panel.activeSection === "Audio" }, "Audio section active")
      var calCard = find(panel.renderTest, "audioCalibrationCard")
      check(shown(calCard), "audio calibration card shown")
      click(find(calCard, "audioCalibrateButton"), "Audio calibrate")
      waitFor(function() { return !panel.opened }, "panel closes before audio calibration")
      wait(300)
    }
  }

  Component.onCompleted: Qt.callLater(function() {
    panel.open(__SCENARIO__ === "firstrun" ? '{}' : '{"section":"Local"}')
  })
  Timer { interval: 35000; running: true; onTriggered: { console.log("M3_UX_FAIL timeout"); Qt.quit() } }
}
