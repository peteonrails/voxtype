import QtQuick
import QtTest
import Quickshell
import "plugin" as Plugin

// Driven by test-voxasr-local-ux.py. Verifies Voxtype 2.0's unified VoxASR
// Local Models UX: passive VoxASR backend display (no local engine dropdown),
// Model Family filtering across families (Moonshine, Paraformer, Whisper,
// Cohere, Parakeet, All families), one-click Use routing across underlying
// engines, Download with download_arg, family-specific settings following the
// active model's engine, and retired 1.x ONNX migration awareness.
Item {
  id: host
  Plugin.Panel { id: panel; manifest: ({__sourceDir: __PLUGIN__}) }

  TestCase {
    id: tc
    parent: panel.renderTest
    name: "VoxasrLocalUx"
    when: false
    property bool started: false
    property string failure: ""

    Timer {
      interval: 100
      running: !tc.started
      repeat: true
      onTriggered: {
        if (!panel.opened || panel.keys.length === 0 || panel.activeSection !== "Local") return
        if (panel.allLocalModels.length === 0) return
        tc.started = true
        try {
          if (__SCENARIO__ === "families-and-use") tc.driveFamiliesAndUse()
          else if (__SCENARIO__ === "retired-onnx") tc.driveRetiredOnnx()
          else tc.check(false, "unknown scenario " + __SCENARIO__)
        } catch (e) {
          if (tc.failure === "") tc.failure = String(e && e.message ? e.message : e)
        }
        console.log(tc.failure === "" ? "VOXASR_UX_PASS " + __SCENARIO__
                                      : "VOXASR_UX_FAIL " + __SCENARIO__ + ": " + tc.failure)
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

    function countByType(item, prefix) {
      if (!item) return 0
      var n = String(item).indexOf(prefix) === 0 ? 1 : 0
      var kids = item.children || []
      for (var i = 0; i < kids.length; i++) n += countByType(kids[i], prefix)
      return n
    }

    function shown(item) {
      if (!item) return false
      for (var p = item; p; p = p.parent) if (!p.visible) return false
      return true
    }

    function visibleSettingKeys() {
      var list = panel.formTest.visibleKeys
      var out = []
      for (var i = 0; i < list.length; i++) out.push(String(list[i].key))
      return out
    }

    function driveFamiliesAndUse() {
      var picker = findByType(panel.renderTest, "EnginePicker")
      check(picker !== null && shown(picker), "Local models header present")

      // 1. Passive VoxASR backend info, NO user-chosen local engine dropdown.
      var backend = find(picker, "localBackendInfo")
      check(backend !== null && shown(backend), "localBackendInfo visible")
      check(String(backend.text).indexOf("VoxASR") !== -1
            && String(backend.text).toLowerCase().indexOf("gguf") !== -1,
            "passive VoxASR backend text: " + backend.text)
      check(countByType(picker, "Dropdown") === 1,
            "header must have exactly 1 dropdown (Model family filter), got " + countByType(picker, "Dropdown"))
      var filterDrop = find(picker, "modelFamilyFilter")
      check(filterDrop !== null && shown(filterDrop), "modelFamilyFilter dropdown visible")

      // 2. Default family filter matches the currently configured model's family (parakeet).
      check(panel.effectiveFamily === "parakeet",
            "default family must match active parakeet model, got " + panel.effectiveFamily)
      var optIds = picker.familyOptions.map(function(o) { return o.value })
      check(optIds[0] === "all", "first filter option must be All families: " + JSON.stringify(optIds))
      check(optIds.indexOf("whisper") !== -1 && optIds.indexOf("moonshine") !== -1
            && optIds.indexOf("paraformer") !== -1 && optIds.indexOf("cohere") !== -1,
            "families populated from info models: " + JSON.stringify(optIds))
      check(visibleSettingKeys().indexOf("parakeet.streaming") !== -1,
            "parakeet settings shown below model list: " + JSON.stringify(visibleSettingKeys()))

      // 3. Filter to Moonshine (backed by gguf) -> one-click Use routes to select-model gguf.
      filterDrop.changed("moonshine")
      waitFor(function() { return panel.effectiveFamily === "moonshine" }, "filtered to moonshine")
      waitFor(function() { return shown(find(panel.renderTest, "useModel:moonshine-tiny-en.gguf")) },
              "Moonshine GGUF model visible with Use")
      check(!shown(find(panel.renderTest, "useModel:small.en")), "Whisper model hidden under Moonshine filter")
      find(panel.renderTest, "useModel:moonshine-tiny-en.gguf").clicked()
      waitFor(function() { return panel.localSetupEngine === "gguf" && panel.modelValue === "moonshine-tiny-en.gguf" },
              "Moonshine GGUF activated transparently (engine=" + panel.localSetupEngine + ", model=" + panel.modelValue + ")")

      // 4. Filter to Paraformer (not downloaded) -> Download uses download_arg cleanly.
      filterDrop.changed("paraformer")
      waitFor(function() { return panel.effectiveFamily === "paraformer" }, "filtered to paraformer")
      var dlBtn = null
      waitFor(function() {
        dlBtn = find(panel.renderTest, "downloadModel:paraformer-zh.gguf")
        return shown(dlBtn)
      }, "Paraformer Download button visible")
      dlBtn.clicked()
      waitFor(function() { return shown(find(panel.renderTest, "useModel:paraformer-zh.gguf")) },
              "Paraformer marked installed after download")

      // 5. Filter to Whisper -> one-click Use routes to select-model whisper, settings update below.
      filterDrop.changed("whisper")
      waitFor(function() { return panel.effectiveFamily === "whisper" }, "filtered to whisper")
      waitFor(function() { return shown(find(panel.renderTest, "useModel:small.en")) }, "Whisper small.en visible")
      find(panel.renderTest, "useModel:small.en").clicked()
      waitFor(function() { return panel.localSetupEngine === "whisper" && panel.modelValue === "small.en" },
              "Whisper activated transparently (engine=" + panel.localSetupEngine + ", model=" + panel.modelValue + ")")
      waitFor(function() { return visibleSettingKeys().indexOf("whisper.translate") !== -1 },
              "Whisper family-specific settings appear below model list: " + JSON.stringify(visibleSettingKeys()))

      // 6. All families shows models across families tagged with family labels and hides unconfigured legacy ONNX.
      filterDrop.changed("all")
      waitFor(function() { return panel.effectiveFamily === "all" }, "filtered to All families")
      waitFor(function() {
        var tagW = find(panel.renderTest, "modelFamilyTag:small.en")
        var tagM = find(panel.renderTest, "modelFamilyTag:moonshine-tiny-en.gguf")
        return shown(tagW) && tagW.text === "Whisper" && shown(tagM) && tagM.text === "Moonshine"
      }, "family tags visible under All families")
      check(find(panel.renderTest, "useModel:parakeet-tdt-0.6b-v3") === null,
            "unconfigured legacy ONNX entry hidden")
    }

    function driveRetiredOnnx() {
      var picker = findByType(panel.renderTest, "EnginePicker")
      check(picker !== null && shown(picker), "Local models header present on retired engine")
      check(panel.localEngineRetired === true, "retired 1.x ONNX engine detected")
      check(panel.effectiveFamily === "all",
            "retired 1.x engine defaults filter to All families, got " + panel.effectiveFamily)
      var notice = find(picker, "retiredEngineNotice")
      check(notice !== null && shown(notice) && String(notice.text).indexOf("retired in 2.0") !== -1,
            "retired migration notice shown: " + (notice ? notice.text : "null"))
      var banner = find(panel.renderTest, "upgradeOfferBanner")
      waitFor(function() { return banner !== null && shown(banner) }, "UpgradeOfferBanner visible for retired 1.x engine")

      // One-click Use on a VoxASR GGUF model migrates cleanly off the retired engine.
      waitFor(function() { return shown(find(panel.renderTest, "useModel:moonshine-tiny-en.gguf")) },
              "VoxASR Moonshine GGUF Use button visible")
      find(panel.renderTest, "useModel:moonshine-tiny-en.gguf").clicked()
      waitFor(function() {
        return panel.localSetupEngine === "gguf" && panel.modelValue === "moonshine-tiny-en.gguf"
          && panel.localEngineRetired === false
      }, "migrated cleanly to VoxASR Moonshine GGUF")
    }
  }

  Component.onCompleted: Qt.callLater(function() { panel.open('{"section":"Local"}') })
  Timer { interval: 30000; running: true; onTriggered: { console.log("VOXASR_UX_FAIL timeout"); Qt.quit() } }
}
