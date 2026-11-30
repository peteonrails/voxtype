import QtQuick
import Quickshell
import "./plugin" as Vox

// Offscreen Option B panel test driver + screenshot capture.
Scope {
  id: driver

  readonly property string scenario: String(Quickshell.env("OPTION_B_SCENARIO") || "basics")
  readonly property string shotPath: String(Quickshell.env("OPTION_B_SHOT") || "")

  Vox.Panel {
    id: panel
    manifest: ({__sourceDir: __PLUGIN__})
  }

  function findByName(rootItem, name) {
    if (!rootItem) return null
    if (String(rootItem.objectName || "") === name) return rootItem
    var kids = rootItem.children || []
    for (var i = 0; i < kids.length; i++) {
      var found = findByName(kids[i], name)
      if (found) return found
    }
    return null
  }

  function finish(ok, msg) {
    console.log((ok ? "OPTION_B_PASS " : "OPTION_B_FAIL ") + driver.scenario + (msg ? (": " + msg) : ""))
    if (driver.shotPath !== "" && ok && panel.renderTest) {
      panel.renderTest.grabToImage(function(res) {
        res.saveToFile(driver.shotPath)
        Qt.exit(0)
      })
    } else {
      Qt.exit(ok ? 0 : 1)
    }
  }

  Timer {
    interval: 150
    running: true
    repeat: false
    onTriggered: {
      if (driver.scenario === "engine_alias") {
        panel.open(JSON.stringify({ section: "Engine" }))
      } else if (driver.scenario === "cloud_page") {
        panel.open(JSON.stringify({ section: "Cloud" }))
      } else if (driver.scenario === "local_page") {
        panel.open(JSON.stringify({ section: "Local" }))
      } else {
        panel.open("{}")
      }
      verifyTimer.start()
    }
  }

  Timer {
    id: verifyTimer
    interval: 900
    running: false
    repeat: false
    onTriggered: {
      if (driver.scenario === "basics") {
        var sw = driver.findByName(panel.renderTest, "dictationSwitch")
        if (!sw || !sw.visible) return driver.finish(false, "dictationSwitch not visible on Basics")
        if (panel.sections.indexOf("Basics") === -1 || panel.sections.indexOf("Local") === -1 || panel.sections.indexOf("Cloud") === -1)
          return driver.finish(false, "missing Basics/Local/Cloud sections: " + JSON.stringify(panel.sections))
        var restartBtn = driver.findByName(panel.renderTest, "headerRestartToApply")
        if (restartBtn && restartBtn.visible)
          return driver.finish(false, "Restart to apply must be hidden when no restart is needed")
        var cloudBtn = driver.findByName(panel.renderTest, "dictationSwitchCloud")
        if (!cloudBtn) return driver.finish(false, "dictationSwitchCloud missing")
        cloudBtn.clicked()
        settleTimer.start()
        return
      }
      if (driver.scenario === "engine_alias") {
        if (panel.activeSection !== "Local")
          return driver.finish(false, "Engine alias resolved to " + panel.activeSection + " instead of Local")
        return driver.finish(true, "Engine alias opened Local")
      }
      if (driver.scenario === "cloud_page") {
        var pl = driver.findByName(panel.renderTest, "providerList")
        if (!pl || !pl.visible) return driver.finish(false, "providerList not visible on Cloud page")
        var dictBtn = driver.findByName(panel.renderTest, "dictateWithCloudButton")
        if (!dictBtn || !dictBtn.visible) return driver.finish(false, "dictateWithCloudButton missing")
        return driver.finish(true, "Cloud page loaded with ProviderList and Dictate with Cloud")
      }
      if (driver.scenario === "local_page") {
        var ls = driver.findByName(panel.renderTest, "localPageStatus")
        if (!ls || !ls.visible) return driver.finish(false, "localPageStatus not visible when Cloud is active")
        var dlBtn = driver.findByName(panel.renderTest, "dictateWithLocalButton")
        if (!dlBtn || !dlBtn.visible) return driver.finish(false, "dictateWithLocalButton missing")
        return driver.finish(true, "Local page loaded with Dictate with Local")
      }
      if (driver.scenario === "firstrun_cloud") {
        var fr = driver.findByName(panel.renderTest, "firstRunPage")
        if (!fr || !fr.visible) return driver.finish(false, "firstRunPage not visible")
        return driver.finish(true, "FirstRunPage loaded")
      }
      if (driver.scenario === "daemon_stopped") {
        var startBtn = driver.findByName(panel.renderTest, "headerStartVoxtype")
        if (!startBtn || !startBtn.visible) return driver.finish(false, "Start voxtype button not visible when daemon stopped")
        return driver.finish(true, "Start voxtype visible when stopped")
      }
      driver.finish(true, "ok")
    }
  }

  Timer {
    id: settleTimer
    interval: 450
    running: false
    repeat: false
    onTriggered: {
      if (panel.dictationSource !== "cloud")
        return driver.finish(false, "dictationSource stayed " + panel.dictationSource)
      driver.finish(true, "Basics switch flipped dictation.source to cloud")
    }
  }
}
