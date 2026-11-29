import QtQuick
import QtTest
import Quickshell
import qs.Commons as ShellTheme
import "plugin" as Plugin

// Driven by test-local-cloud.py. The flipper, the setup tiles and the
// first-run page get real pointer clicks; rows that may sit below the fold of
// a scroller are pressed through their own clicked() or changed(), the path
// their mouse handlers take. The Python side checks every command the fake
// CLI saw and the config state it was left in.
Item {
  id: host
  Plugin.Panel { id: panel; manifest: ({__sourceDir: __PLUGIN__}) }

  TestCase {
    id: tc
    parent: panel.renderTest
    name: "LocalCloud"
    when: false
    property bool started: false
    property string failure: ""
    property int shots: 0
    property int firstRunLoads: 0
    property int engineLoads: 0
    property int bindingLoads: 0

    readonly property string scenario: __SCENARIO__
    readonly property string evidence: __EVIDENCE__

    Connections {
      target: panel.cliTest
      function onFirstRunLoaded(status) { tc.firstRunLoads++ }
      function onEnginesLoaded(list) { tc.engineLoads++ }
      function onBindingsLoaded(lines) { tc.bindingLoads++ }
    }

    Component.onCompleted: {
      panel.cliTest.copyCommand = __COPY__
      panel.open(JSON.stringify(__PAYLOAD__))
    }

    Timer {
      interval: 100
      running: !tc.started
      repeat: true
      onTriggered: {
        if (!panel.opened || panel.keys.length === 0) return
        // A CLI without setup-first-run is never asked.
        var firstRunRead = panel.cliTest.has("setup-first-run") ? tc.firstRunLoads > 0 : panel.keys.length > 0
        if (!firstRunRead || tc.engineLoads === 0 || tc.bindingLoads === 0) return
        tc.started = true
        try {
          var s = tc.scenario
          if (s === "flipper") tc.driveFlipper()
          else if (s === "localcard") tc.driveLocalCard()
          else if (s === "cloudcard") tc.driveCloudCard()
          else if (s === "oldconfig") tc.driveOldConfig()
          else if (s === "oldcli") tc.driveOldCli()
          else if (s === "profiles") tc.driveProfiles()
          else if (s === "profileslua") tc.driveProfilesLua()
          else if (s === "firstrun") tc.driveFirstRun()
          else if (s === "firstruncloud") tc.driveFirstRunCloud()
          else if (s === "firstrunfail") tc.driveFirstRunFail()
          else if (s === "firstrunlater") tc.driveFirstRunLater()
          else if (s === "setupcloud") tc.driveSetupCloud()
          else if (s === "setuplocal") tc.driveSetupLocal()
          else if (s === "profilewarning") tc.driveProfileWarning()
          else if (s === "nofeatures") tc.driveNoFeatures()
          else if (s === "daemonstopped") tc.driveDaemonStopped()
          else if (s === "cloudfallback") tc.driveCloudFallback()
          else if (s === "dictatingremote") tc.driveDictatingRemote()
          else if (s === "livefellback") tc.driveLiveFellBack()
          else if (s === "notlive") tc.driveNotLive()
          else if (s === "providers") tc.driveProviders()
          else if (s === "providerswitch") tc.driveProviderSwitch()
          else if (s === "addkey") tc.driveAddKey()
          else if (s === "notready") tc.driveNotReady("Not ready (ElevenLabs Cloud: no API key)")
          else if (s === "notreadylocal") tc.driveNotReady("Not ready (model not downloaded)")
          else if (s === "presetsjson") tc.drivePresetsJson()
          else tc.check(false, "unknown scenario " + s)
        } catch (e) {
          if (tc.failure === "") tc.failure = String(e && e.message ? e.message : e)
        }
        console.log(tc.failure === "" ? "LOCAL_CLOUD_PASS " + tc.scenario
                                      : "LOCAL_CLOUD_FAIL " + tc.scenario + ": " + tc.failure)
        Qt.callLater(Qt.quit)
      }
    }

    // ------------------------------------------------------------ helpers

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

    function byName(name) { return find(panel.renderTest, name) }
    function isShown(name) { return shown(byName(name)) }

    function text(name) {
      var t = byName(name)
      return t && shown(t) ? String(t.text) : ""
    }

    // A real pointer click, for controls that are always on screen.
    function click(name) {
      var item = byName(name)
      check(item !== null, name + " missing")
      check(shown(item), name + " not visible")
      check(item.enabled, name + " disabled")
      wait(120)
      mouseClick(item, item.width / 2, item.height / 2)
    }

    // The button's own clicked(), for one that may be scrolled out of view.
    function press(name) {
      var item = byName(name)
      check(item !== null, name + " missing")
      check(shown(item), name + " not visible")
      check(item.enabled, name + " disabled")
      item.clicked()
    }

    function shot(label) {
      if (tc.evidence === "") return
      tc.shots++
      var done = false
      wait(250)
      panel.renderTest.grabToImage(function(result) {
        result.saveToFile(tc.evidence + "/" + tc.shots + "-" + label + ".png")
        done = true
      })
      waitFor(function() { return done }, "grab " + label)
    }

    function goEngine() {
      panel.activeSection = panel.engineSection
      waitFor(function() { return isShown("dictationSourceCard") }, "the flipper on the Engine section")
    }

    // Waits for the queue to drain and the schema to settle.
    function settle() {
      waitFor(function() { return !panel.cliTest.writing && panel.cliTest.writeQueue.length === 0 }, "writes done")
      wait(500)
    }

    function sectionList() { return panel.sections.join(",") }

    // A provider row's own switch, the path its click and Enter take.
    function choose(id) {
      var row = byName("provider:" + id)
      check(row !== null && shown(row), "provider row " + id)
      row.choose()
    }

    // The keys a provider's inline settings show.
    function settingKeys(id) {
      var box = byName("providerSettingsRows:" + id)
      var out = []
      function walk(item) {
        if (!item) return
        if (item.specKey !== undefined && item.spec !== undefined && shown(item)) out.push(String(item.specKey))
        var kids = item.children || []
        for (var i = 0; i < kids.length; i++) walk(kids[i])
      }
      if (box && shown(box)) walk(box)
      return out
    }

    function setting(key) {
      var hit = null
      function walk(item) {
        if (hit || !item) return
        if (item.specKey !== undefined && String(item.specKey) === key && shown(item)) { hit = item; return }
        var kids = item.children || []
        for (var i = 0; i < kids.length; i++) walk(kids[i])
      }
      walk(byName("cloudSetupCard"))
      check(hit !== null, "setting " + key)
      return hit
    }

    function formKeys() { return panel.formTest.visibleKeys.map(function(s) { return String(s.key) }) }

    function factsLine() {
      var f = byName("runtimeFacts")
      return f && shown(f) ? String(f.line) : ""
    }

    // ------------------------------------------------------------ scenarios

    // Both setups configured, Local in use: the flipper writes only
    // dictation.source, both ways, and never asks for a restart.
    function driveFlipper() {
      goEngine()
      check(panel.dictationSource === "local", "starts local")
      check(byName("source:local").selected && !byName("source:cloud").selected, "Local chip selected")
      check(text("setupTitle:local") === "Parakeet", "local tile: " + text("setupTitle:local"))
      check(text("setupTitle:cloud") === "ElevenLabs", "cloud tile: " + text("setupTitle:cloud"))
      check(isShown("inUse:local") && !isShown("inUse:cloud"), "IN USE on local")
      waitFor(function() { return text("dictatingNow") === "Dictating: Local (Parakeet parakeet-tdt-0.6b-v3-Q8_0.gguf)" },
              "live line: " + text("dictatingNow"))
      check(factsLine().indexOf("Dictating: Local (Parakeet") !== -1, "facts line: " + factsLine())
      check(text("sourceStatus") === "A profile can use the other setup from its own shortcut.", "status: " + text("sourceStatus"))
      check(sectionList().indexOf("Engine,Profiles") !== -1, "Profiles after Engine: " + sectionList())
      shot("flipper-local")

      click("source:cloud")
      waitFor(function() { return panel.dictationSource === "cloud" }, "source cloud after the write")
      settle()
      check(byName("source:cloud").selected, "Cloud chip selected")
      check(isShown("inUse:cloud") && !isShown("inUse:local"), "IN USE moved to cloud")
      check(panel.setupView === "cloud", "editing the cloud setup")
      check(!panel.restartNeeded, "a flip needs no restart")
      waitFor(function() { return text("dictatingNow") === "Dictating: Cloud (ElevenLabs)" }, "live line: " + text("dictatingNow"))
      check(factsLine().indexOf("Dictating: Cloud (ElevenLabs)") !== -1, "facts line: " + factsLine())
      check(!isShown("restartBanner") || !byName("restartBanner").active, "no restart banner")
      shot("flipper-cloud")

      click("source:local")
      waitFor(function() { return panel.dictationSource === "local" }, "source local again")
      settle()
      check(!panel.restartNeeded, "flipping back needs no restart")
    }

    // The local card is the existing engine and model controls, retitled.
    // With Cloud in use, picking a model on another local engine puts the
    // source back on Cloud.
    function driveLocalCard() {
      goEngine()
      check(panel.dictationSource === "cloud", "starts on cloud")
      check(panel.setupView === "cloud" && isShown("cloudSetupCard"), "opens on the setup in use")
      click("setupTile:local")
      waitFor(function() { return panel.setupView === "local" }, "local view")
      check(text("setupTitle:local") === "Parakeet", "local tile: " + text("setupTitle:local"))
      check(!isShown("cloudSetupCard"), "no cloud card in the local view")
      var use = byName("useModel:parakeet-ultra-Q8_0.gguf")
      check(use !== null && shown(use), "Use on the installed parakeet model")
      shot("local-card")

      use.clicked()
      waitFor(function() { return panel.modelValue === "parakeet-ultra-Q8_0.gguf" }, "parakeet model changed")
      settle()
      check(panel.dictationSource === "cloud", "a model change on the same engine leaves Cloud in use")

      panel.formTest.engineChangeRequested("whisper")
      waitFor(function() { return byName("useModel:small.en") !== null && shown(byName("useModel:small.en")) },
              "browsing whisper")
      byName("useModel:small.en").clicked()
      waitFor(function() { return panel.localSetupEngine === "whisper" }, "local engine whisper")
      settle()
      check(panel.dictationSource === "cloud", "Cloud still in use: " + panel.dictationSource)
      check(panel.cloudEngine === "elevenlabs", "cloud setup kept: " + panel.cloudEngine)
      check(text("setupTitle:local") === "Whisper", "local tile follows: " + text("setupTitle:local"))
    }

    // The cloud card lists the cloud engines and the remote presets, each
    // with its key status; a click on a row writes the cloud setup only.
    function driveCloudCard() {
      goEngine()
      click("setupTile:cloud")
      waitFor(function() { return isShown("cloudSetupCard") }, "cloud card")
      check(!isShown("upgradeOfferBanner"), "no catalog banner")
      check(isShown("provider:soniox") && isShown("provider:elevenlabs"), "cloud engines listed")
      check(isShown("provider:remote:groq") && isShown("provider:remote:openai") && isShown("provider:remote"),
            "presets and custom listed")
      check(text("providerKey:elevenlabs").indexOf("key from") === 0, "elevenlabs key: " + text("providerKey:elevenlabs"))
      check(text("providerKey:soniox").indexOf("no usable API key") === 0, "soniox key: " + text("providerKey:soniox"))
      check(isShown("providerCurrent:elevenlabs"), "elevenlabs marked current")
      // A usable key needs no Add key; a missing one offers it.
      check(!isShown("addKey:elevenlabs") && isShown("addKey:soniox"), "Add key only where the key is missing")
      check(byName("addKey:soniox").text === "Add key", "Add key label")
      press("addKey:soniox")
      waitFor(function() { return isShown("keyHelp:soniox") }, "soniox key help")
      check(!isShown("keyCommand:soniox"), "Soniox takes its key from its settings, not a key file")
      // The current provider's settings are under its row, not in the form.
      check(isShown("providerSettingsRows:elevenlabs") && settingKeys("elevenlabs").indexOf("elevenlabs.model") !== -1,
            "elevenlabs settings inline: " + settingKeys("elevenlabs"))
      check(formKeys().indexOf("elevenlabs.model") === -1, "not repeated in the form: " + formKeys())
      shot("cloud-card")

      choose("remote:groq")
      waitFor(function() { return panel.cloudEngine === "remote" && panel.valueOf("whisper.remote_provider") === "groq" },
              "groq preset in use")
      settle()
      check(panel.dictationSource === "local", "a pick does not flip: " + panel.dictationSource)
      // whisper.remote_provider is not a live key.
      check(panel.restartNeeded, "the preset asks for a restart")
      check(isShown("addKey:remote:groq") && byName("addKey:remote:groq").text === "Key", "unknown key status: Key")
      press("addKey:remote:groq")
      waitFor(function() { return text("keyCommand:remote:groq").indexOf("keys/groq") !== -1 }, "groq key command")
      press("copyKeyCommand:remote:groq")
      waitFor(function() { return panel.copyNotice === "Copied to the clipboard." }, "copied: " + panel.copyNotice)
      // Whisper's remote rows belong to the preset, inline; the local Whisper
      // model is not among them.
      var remote = settingKeys("remote:groq")
      check(remote.indexOf("whisper.remote_endpoint") !== -1 && remote.indexOf("whisper.model") === -1,
            "remote settings inline: " + remote)
      check(formKeys().indexOf("whisper.remote_endpoint") === -1 && formKeys().indexOf("dictation.source") === -1,
            "no remote or flipper rows in the form: " + formKeys())
      shot("cloud-card-groq")

      choose("remote")
      waitFor(function() { return panel.cloudEngine === "remote" && panel.valueOf("whisper.remote_provider") === "" },
              "custom remote")
      settle()
      choose("soniox")
      waitFor(function() { return panel.cloudEngine === "soniox" }, "soniox in use")
      settle()
      check(panel.dictationSource === "local", "still local")
      panel.setupView = "local"
      wait(200)
      check(formKeys().indexOf("soniox.model") === -1, "cloud rows not in the local view: " + formKeys())
    }

    // Every cloud engine `info engines` reports is a row, in its order; one
    // this build lacks is not. Model and streaming come from `info engines`
    // where it reports them, else the engine's own keys.
    function driveProviders() {
      goEngine()
      click("setupTile:cloud")
      waitFor(function() { return isShown("cloudSetupCard") }, "cloud card")
      var ids = panel.cloudProviders.map(function(p) { return p.id })
      check(JSON.stringify(ids) === JSON.stringify(["soniox", "deepgram", "assemblyai", "elevenlabs", "newcloud",
                                                    "remote:groq", "remote:openai", "remote:together", "remote:mistral", "remote"]),
            "rows: " + JSON.stringify(ids))
      for (var i = 0; i < ids.length; i++) check(isShown("provider:" + ids[i]), "row shown: " + ids[i])
      check(byName("provider:xai") === null, "an engine this build lacks has no row")
      check(text("providerFacts:deepgram") === "nova-3  ·  streaming: text appears while you speak",
            "deepgram facts: " + text("providerFacts:deepgram"))
      check(text("providerFacts:elevenlabs") === "scribe_v2  ·  batch: text arrives when you stop",
            "elevenlabs facts: " + text("providerFacts:elevenlabs"))
      check(text("providerFacts:assemblyai") === "universal-2  ·  batch: text arrives when you stop",
            "assemblyai facts from info engines: " + text("providerFacts:assemblyai"))
      check(text("providerFacts:newcloud") === "nc-1", "no guessed streaming: " + text("providerFacts:newcloud"))
      check(text("setupTitle:cloud") === "Deepgram", "deepgram configured: " + text("setupTitle:cloud"))
      shot("providers")
    }

    function driveNotReady(want) {
      goEngine()
      waitFor(function() { return text("dictatingNow") === want }, "not-ready line: " + text("dictatingNow"))
      check(panel.dictatingProblem, "marked a problem")
      check(byName("dictatingNow").color === ShellTheme.Color.urgent, "in the urgent color")
      check(factsLine().indexOf(want) !== -1, "facts line: " + factsLine())
      check(factsLine().indexOf("Dictating:") === -1, "no Dictating claim: " + factsLine())
      shot("not-ready")
    }

    function drivePresetsJson() {
      goEngine()
      click("setupTile:cloud")
      waitFor(function() { return isShown("cloudSetupCard") }, "cloud card")
      var groq = null, mistral = null
      for (var i = 0; i < panel.cloudProviders.length; i++) {
        if (panel.cloudProviders[i].id === "remote:groq") groq = panel.cloudProviders[i]
        if (panel.cloudProviders[i].id === "remote:mistral") mistral = panel.cloudProviders[i]
      }
      check(groq && groq.label === "Groq" && mistral && mistral.label === "Mistral (Voxtral)", "names from the CLI")
      check(text("providerFacts:remote:mistral") === "voxtral-mini-latest", "preset model: " + text("providerFacts:remote:mistral"))
      check(text("providerKey:remote:groq") === "key from environment variable GROQ_API_KEY", "groq key: " + text("providerKey:remote:groq"))
      check(!isShown("addKey:remote:groq"), "a ready preset needs no Add key")
      check(isShown("addKey:remote:mistral") && byName("addKey:remote:mistral").text === "Add key", "mistral: Add key")
      press("addKey:remote:mistral")
      waitFor(function() { return text("keyCommand:remote:mistral") !== "" }, "mistral key command")
      check(text("keyCommand:remote:mistral") === "mkdir -p /home/u/.config/voxtype/keys && (umask 077; cat > /home/u/.config/voxtype/keys/mistral)",
            "uses the preset's key_file: " + text("keyCommand:remote:mistral"))
      shot("presets-json")
    }

    function driveAddKey() {
      goEngine()
      click("setupTile:cloud")
      waitFor(function() { return isShown("cloudSetupCard") }, "cloud card")
      waitFor(function() { return panel.keyTargets.deepgram !== undefined }, "keys status read")
      // Soniox is current with no key: its help is open, without a field.
      check(isShown("keyHelp:soniox") && !isShown("keyField:soniox"), "Soniox: help, no field")
      press("addKey:deepgram")
      waitFor(function() { return isShown("keyField:deepgram") }, "deepgram paste field")
      check(!byName("keySave:deepgram").enabled, "Save waits for a key")
      check(!isShown("keyCommand:deepgram"), "no terminal command when the panel can save it")
      byName("keyField:deepgram").text = "dg-test-key-123"
      check(byName("keyField:deepgram").echoMode !== TextInput.Normal, "the key is masked")
      shot("add-key")
      press("keySave:deepgram")
      check(byName("keyField:deepgram").text === "", "the field lets go of the key at once")
      waitFor(function() { return text("keyNotice:deepgram").indexOf("Saved the Deepgram key") === 0 }, "saved: " + text("keyNotice:deepgram"))
      waitFor(function() { return text("providerKey:deepgram").indexOf("key from default key file") === 0 }, "row ready: " + text("providerKey:deepgram"))
      check(!isShown("addKey:deepgram"), "Add key gone once a key is found")
      check(panel.cloudEngine === "soniox", "saving a key does not switch")
      shot("key-saved")

      // An environment variable still wins: the CLI warns, the row stays red.
      press("addKey:elevenlabs")
      waitFor(function() { return isShown("keyField:elevenlabs") }, "elevenlabs field")
      byName("keyField:elevenlabs").text = "el-test-key-456"
      press("keySave:elevenlabs")
      waitFor(function() { return text("keyNotice:elevenlabs").indexOf("wins over this file") !== -1 }, "warning: " + text("keyNotice:elevenlabs"))
    }

    // One click, Enter, or the switcher beside the flipper switches the
    // provider; each keeps its own settings.
    function driveProviderSwitch() {
      goEngine()
      click("setupTile:cloud")
      waitFor(function() { return isShown("cloudSetupCard") }, "cloud card")
      // A provider's settings open without switching to it.
      press("providerSettings:deepgram")
      waitFor(function() { return isShown("providerSettingsRows:deepgram") }, "deepgram settings opened")
      check(panel.cloudEngine === "soniox", "opening settings writes nothing")
      setting("deepgram.model").apply("nova-2")
      waitFor(function() { return panel.valueOf("deepgram.model") === "nova-2" }, "deepgram model set")
      settle()
      check(panel.cloudEngine === "soniox", "a setting is not a switch")

      // One real click on the row.
      panel.formTest.reveal(byName("provider:deepgram"))
      click("provider:deepgram")
      waitFor(function() { return panel.cloudEngine === "deepgram" }, "deepgram by click")
      settle()
      check(isShown("providerCurrent:deepgram") && !isShown("providerCurrent:soniox"), "current moved")
      check(text("providerFacts:deepgram").indexOf("nova-2") === 0, "its setting kept: " + text("providerFacts:deepgram"))
      shot("provider-switched")

      // Enter on a focused row.
      // Offscreen, the window has to be made active for focus to land.
      panel.renderTest.Window.window.requestActivate()
      waitFor(function() { return panel.renderTest.Window.active }, "window active")
      byName("provider:elevenlabs").forceActiveFocus()
      waitFor(function() { return byName("provider:elevenlabs").activeFocus }, "row focused")
      keyClick(Qt.Key_Return)
      waitFor(function() { return panel.cloudEngine === "elevenlabs" }, "elevenlabs by Enter")
      settle()

      // The switcher beside the flipper, without opening the setup.
      panel.setupView = "local"
      wait(200)
      check(!isShown("cloudSetupCard"), "setup closed")
      var switcher = byName("providerSwitcher")
      check(shown(switcher) && switcher.value === "elevenlabs", "switcher shows the current provider: " + switcher.value)
      switcher.changed("deepgram")
      waitFor(function() { return panel.cloudEngine === "deepgram" }, "deepgram by the switcher")
      settle()
      check(panel.valueOf("deepgram.model") === "nova-2", "deepgram's setting survived the round trip")
      check(panel.dictationSource === "local", "switching providers never flips the source")
    }

    // A config from before 1.4.0 (no [dictation]): Local in use, Cloud not set
    // up. Cloud opens the providers without writing; the pick then sets the
    // cloud engine and flips.
    function driveOldConfig() {
      goEngine()
      check(panel.dictationSource === "local", "old config resolves local")
      check(!panel.dictationTableWritten, "no table yet")
      check(text("setupTitle:local") === "Parakeet", "local tile: " + text("setupTitle:local"))
      check(text("setupTitle:cloud") === "Not set up", "cloud tile: " + text("setupTitle:cloud"))
      shot("old-config")

      click("source:cloud")
      waitFor(function() { return isShown("cloudSetupCard") }, "providers shown")
      check(panel.pendingCloudFlip && isShown("cloudPendingFlip"), "pick-a-provider prompt")
      check(panel.dictationSource === "local", "nothing written yet")
      shot("old-config-cloud-prompt")

      choose("elevenlabs")
      waitFor(function() { return panel.dictationSource === "cloud" && panel.cloudEngine === "elevenlabs" },
              "elevenlabs set up and in use")
      settle()
      check(panel.localEngine === "parakeet", "local setup kept: " + panel.localEngine)
      check(!panel.pendingCloudFlip, "prompt gone")
      // The write that creates [dictation] also rewrites `engine`; the
      // daemon reads both live.
      check(!panel.restartNeeded, "creating [dictation] needs no restart")
    }

    // A voxtype before [dictation]: the Engine section is what it was.
    function driveOldCli() {
      panel.activeSection = panel.engineSection
      wait(400)
      check(!panel.setupMode, "no setup mode")
      check(!isShown("dictationSourceCard"), "no flipper")
      check(sectionList().indexOf("Profiles") === -1, "no Profiles section: " + sectionList())
      check(!panel.showFirstRun, "no first-run page")
      check(panel.localSetupEngine === panel.engine, "catalog follows the engine")
      wait(300)
      check(panel.dictatingText === "" && factsLine().indexOf("Dictating") === -1, "no live line without dictation in status")
      shot("old-cli")
    }

    function driveProfiles() {
      panel.activeSection = "Profiles"
      waitFor(function() { return isShown("profilesView") }, "profiles view")
      waitFor(function() { return text("profileBinding:code").indexOf("SUPER CTRL + V") !== -1 },
              "binding found: " + text("profileBinding:code"))
      check(text("profileBinding:code").indexOf("bindings.conf:3") !== -1, "where: " + text("profileBinding:code"))
      check(text("profileBinding:meeting") === "", "no meeting profile yet")
      check(byName("profileEngine:code").value === "local", "code engine local")
      check(byName("profileLanguage:code").text === "en", "code language en")
      check(!panel.cliTest.hyprUsesLua, "a hyprland.conf setup")
      check(byName("profileExample:code").text.indexOf("bind = SUPER CTRL, V, exec, voxtype record start --profile code\nbindr = ") === 0,
            "conf example: " + byName("profileExample:code").text)
      shot("profiles")

      // Create, with the other setup preselected (Local in use -> Cloud).
      check(byName("profileNewEngine").value === "cloud", "new profile defaults to cloud: " + byName("profileNewEngine").value)
      byName("profileNewName").text = "bad name"
      press("profileAdd")
      check(text("profileCreateProblem").indexOf("letters, digits") !== -1, "name validated")
      byName("profileNewName").text = "meeting"
      press("profileAdd")
      waitFor(function() { return byName("profile:meeting") !== null }, "meeting created")
      settle()
      check(byName("profileEngine:meeting").value === "cloud", "meeting on cloud")
      check(text("profileBinding:meeting").indexOf("No Hyprland binding") === 0, "unbound: " + text("profileBinding:meeting"))

      // Edit: engine, model, language, streaming.
      byName("profileEngine:meeting").changed("parakeet")
      waitFor(function() { return byName("profileEngine:meeting").value === "parakeet" }, "meeting on parakeet")
      settle()
      waitFor(function() { return shown(byName("profileModel:meeting")) }, "model picker for parakeet")
      byName("profileModel:meeting").changed("parakeet-tdt-0.6b-v3-Q8_0.gguf")
      waitFor(function() { return panel.profiles.meeting && panel.profiles.meeting.model === "parakeet-tdt-0.6b-v3-Q8_0.gguf" },
              "model set")
      settle()
      var lang = byName("profileLanguage:meeting")
      lang.text = "cs"
      lang.editingFinished()
      waitFor(function() { return panel.profiles.meeting.language === "cs" }, "language set")
      settle()
      press("profileStreaming:meeting:on")
      waitFor(function() { return panel.profiles.meeting.streaming === true }, "streaming on")
      settle()
      press("profileStreaming:meeting:default")
      waitFor(function() { return panel.profiles.meeting.streaming === undefined }, "streaming default")
      settle()
      lang = byName("profileLanguage:meeting")
      lang.text = ""
      lang.editingFinished()
      waitFor(function() { return panel.profiles.meeting.language === undefined }, "language cleared")
      settle()
      shot("profiles-edited")

      press("profileCopy:meeting")
      waitFor(function() { return panel.copyNotice === "Copied to the clipboard." }, "copied")
      // profile_keys says the daemon reads these fields per recording.
      check(!panel.restartNeeded, "creating and editing a profile needs no restart")

      // Rename, then delete the other one.
      press("profileRename:meeting")
      byName("profileRenameField:meeting").text = "calls"
      press("profileRenameSave:meeting")
      waitFor(function() { return panel.profiles.calls !== undefined && panel.profiles.meeting === undefined }, "renamed")
      settle()
      check(!panel.restartNeeded, "renaming a profile of live fields needs no restart")
      press("profileDelete:code")
      press("profileDeleteConfirm:code")
      waitFor(function() { return panel.profiles.code === undefined }, "code deleted")
      settle()
      // code had a vocabulary, which the daemon reads at startup.
      waitFor(function() { return panel.restartNeeded }, "deleting a profile with a vocabulary asks for a restart")
      check(byName("profile:calls") !== null && byName("profile:code") === null, "cards follow")
    }

    // Omarchy's Lua config: bindings found in bindings.lua, the example is
    // the o.bind pair.
    function driveProfilesLua() {
      panel.activeSection = "Profiles"
      waitFor(function() { return isShown("profilesView") }, "profiles view")
      waitFor(function() { return panel.cliTest.hyprUsesLua }, "bindings.lua seen")
      waitFor(function() { return text("profileBinding:code").indexOf("SUPER + CTRL + C") !== -1 },
              "lua binding found: " + text("profileBinding:code"))
      check(text("profileBinding:code").indexOf("bindings.lua:4") !== -1, "where: " + text("profileBinding:code"))
      // Commented out, and only in a backup copy: not a binding.
      check(text("profileBinding:meeting").indexOf("No Hyprland binding") === 0
            && text("profileBinding:meeting").indexOf("bindings.lua") !== -1,
            "meeting unbound: " + text("profileBinding:meeting"))
      var example = byName("profileExample:meeting").text
      check(example.indexOf('o.bind("SUPER + CTRL + V", "Voxtype meeting (start)", "voxtype record start --profile meeting")') === 0,
            "lua example: " + example)
      check(example.indexOf('"voxtype record stop", { release = true })') !== -1, "release line: " + example)
      shot("profiles-lua")
      press("profileCopy:meeting")
      waitFor(function() { return panel.copyNotice === "Copied to the clipboard." }, "copied")
    }

    function firstRunShown() { return isShown("firstRunPage") }

    function driveFirstRun() {
      waitFor(firstRunShown, "first-run page on open")
      check(text("firstRunLeadingSlot") === "" && !isShown("firstRunLeadingSlot"), "the slot is empty")
      shot("first-run")
      click("firstRunDownload")
      waitFor(function() { return isShown("firstRunProgress") && panel.cliTest.downloadPct === 37 }, "progress shown")
      check(!byName("firstRunCloud").enabled && !byName("firstRunLater").enabled, "the other ways out wait for it")
      shot("first-run-downloading")
      waitFor(function() { return !firstRunShown() }, "page gone after the download", 10000)
      check(panel.activeSection === panel.engineSection && panel.setupView === "local", "lands on the local setup")
      settle()
      check(panel.localSetupEngine === "parakeet" && panel.modelValue === "parakeet-tdt-0.6b-v3-Q8_0.gguf",
            "recommended model in use: " + panel.localSetupEngine + " " + panel.modelValue)
      shot("first-run-done")
    }

    function driveFirstRunCloud() {
      waitFor(firstRunShown, "first-run page on open")
      click("firstRunCloud")
      waitFor(function() { return !firstRunShown() && isShown("cloudSetupCard") }, "cloud card")
      check(panel.pendingCloudFlip, "provider pick will flip")
      shot("first-run-cloud")
      choose("elevenlabs")
      waitFor(function() { return panel.dictationSource === "cloud" && panel.cloudEngine === "elevenlabs" }, "cloud in use")
      settle()
    }

    function driveFirstRunFail() {
      waitFor(firstRunShown, "first-run page on open")
      click("firstRunDownload")
      waitFor(function() { return text("firstRunError").indexOf("sha256 mismatch") !== -1 }, "error shown: " + text("firstRunError"))
      check(firstRunShown(), "still on the page")
      check(byName("firstRunDownload").visible, "Download offered again")
      shot("first-run-failed")
    }

    // {"setup":"cloud"}, the daemon notice's "Use the cloud", while first
    // run would otherwise ask; then the IPC verb on the open panel.
    function driveSetupCloud() {
      waitFor(function() { return isShown("cloudSetupCard") }, "cloud setup on open")
      check(!firstRunShown(), "not the first-run page")
      check(panel.activeSection === panel.engineSection && panel.setupView === "cloud", "engine section, cloud")
      check(panel.pendingCloudFlip && isShown("cloudPendingFlip"), "the pick will flip, nothing set up yet")
      shot("setup-cloud")

      check(panel.ipcTest.setup("local") === "ok", "setup local verb")
      waitFor(function() { return panel.setupView === "local" && isShown("dictationSourceCard") }, "local setup")
      check(!panel.pendingCloudFlip && !firstRunShown(), "local: no prompt, no first-run page")

      panel.activeSection = "Audio"
      wait(200)
      check(panel.ipcTest.setup("cloud") === "ok", "setup cloud verb")
      waitFor(function() { return panel.activeSection === panel.engineSection && isShown("cloudSetupCard") },
              "back on the cloud setup from Audio")
      check(panel.opened, "the verb never closes the panel")
    }

    // {"setup":"local"} wins over opening on the setup in use.
    function driveSetupLocal() {
      waitFor(function() { return isShown("dictationSourceCard") }, "engine section on open")
      wait(300)
      check(panel.dictationSource === "cloud", "Cloud is in use")
      check(panel.setupView === "local" && !isShown("cloudSetupCard"), "local setup despite Cloud in use")
      check(panel.ipcTest.setup("sideways") === "usage: setup local|cloud", "bad name refused")
      check(panel.setupView === "local", "unchanged after a bad name")
    }

    function driveProfileWarning() {
      panel.activeSection = "Profiles"
      waitFor(function() { return isShown("profilesView") }, "profiles view")
      check(byName("profileNewEngine").value === "cloud", "new profile on cloud: " + byName("profileNewEngine").value)
      byName("profileNewName").text = "meeting"
      press("profileAdd")
      waitFor(function() { return byName("profile:meeting") !== null }, "meeting created")
      waitFor(function() { return text("profileWarning:meeting").indexOf("No cloud engine is configured") !== -1 },
              "warning shown: " + text("profileWarning:meeting"))
      check(text("profileError:meeting") === "", "a warning, not an error")
      shot("profile-warning")
    }

    // [dictation] but no cli_features: the parts that need newer CLI options
    // stay out of the way.
    function driveNoFeatures() {
      goEngine()
      check(panel.setupMode && !panel.profilesSupported, "setup mode without profiles")
      check(sectionList().indexOf("Profiles") === -1, "no Profiles section: " + sectionList())
      check(!panel.showFirstRun && panel.firstRun === null, "no first-run page")
      click("source:local")
      waitFor(function() { return panel.dictationSource === "local" }, "local")
      settle()
      panel.formTest.engineChangeRequested("whisper")
      waitFor(function() { return byName("useModel:small.en") !== null && shown(byName("useModel:small.en")) }, "browsing whisper")
      byName("useModel:small.en").clicked()
      waitFor(function() { return panel.localSetupEngine === "whisper" }, "local engine whisper")
      settle()
    }

    function driveDaemonStopped() {
      goEngine()
      waitFor(function() { return panel.statusKnown && !panel.daemonRunning }, "daemon stopped")
      wait(300)
      check(!isShown("dictatingNow") && panel.dictatingText === "", "no live line: " + text("dictatingNow"))
      check(factsLine().indexOf("Dictating") === -1, "facts line: " + factsLine())
      check(text("sourceStatus").indexOf("Dictation uses Local (Parakeet)") === 0, "config sentence: " + text("sourceStatus"))
      shot("daemon-stopped")
    }

    function driveCloudFallback() {
      goEngine()
      waitFor(function() { return text("dictatingNow") === "Dictating: Local (Parakeet parakeet-tdt-0.6b-v3-Q8_0.gguf)" },
              "falls back to local: " + text("dictatingNow"))
      check(text("sourceStatus").indexOf("no cloud provider is set up") !== -1, "warning: " + text("sourceStatus"))
      shot("cloud-fallback")
    }

    function driveDictatingRemote() {
      goEngine()
      waitFor(function() { return text("dictatingNow") === "Dictating: Cloud (Groq)" }, "remote preset: " + text("dictatingNow"))
      var plain = factsLine().replace(/<[^>]*>/g, "")
      check(plain.indexOf("Dictating: Cloud (Groq)") === 0, "leads the facts line: " + plain)
      // Remote's model is remote_model, not the local Whisper model.
      check(plain.indexOf("base.en") === -1, "no local model for remote: " + plain)
      shot("dictating-remote")
    }

    // The daemon's report wins over what the file implies.
    function driveLiveFellBack() {
      goEngine()
      waitFor(function() { return text("dictatingNow") === "Dictating: Local (Parakeet parakeet-tdt-0.6b-v3)" },
              "follows fell_back: " + text("dictatingNow"))
      check(panel.dictationSource === "cloud" && panel.cloudEngine === "elevenlabs", "the file says Cloud")
    }

    function driveNotLive() {
      goEngine()
      waitFor(function() { return panel.liveDictation !== null && panel.daemonRunning }, "status read")
      wait(300)
      check(!isShown("dictatingNow") && panel.dictatingText === "", "no line for live: false: " + text("dictatingNow"))
      check(factsLine().indexOf("Dictating") === -1, "facts line: " + factsLine())
    }

    function driveFirstRunLater() {
      waitFor(firstRunShown, "first-run page on open")
      click("firstRunLater")
      waitFor(function() { return !firstRunShown() && isShown("dictationSourceCard") || panel.activeSection !== panel.engineSection },
              "settings shown")
      check(!firstRunShown(), "page hidden")
      panel.close()
      panel.open("{}")
      waitFor(firstRunShown, "back on the next summon")
    }
  }
}
