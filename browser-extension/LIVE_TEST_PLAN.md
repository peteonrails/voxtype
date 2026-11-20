# Live test plan: Zoom web client speaker events

Run this in a **test Zoom meeting that you host, with only your own devices
in it**. Never in a real meeting: the extension reads every participant's
name, and the probes record the page structure with names in it.

Time needed: about 45 minutes.

## What you need

- This machine, with Zoom opened as the Omarchy web app (the window class
  is `chrome-app.zoom.us__wc_join_...`).
- A second device with Zoom (a phone is fine), signed in or joining as a
  guest named, say, "Test Phone". A third device ("Test Laptop") makes the
  mapping test much more useful; without one, steps 7 and 8 test only one
  remote voice.
- Headphones on this machine, so the remote voices are not picked up by the
  mic and the mic is not played back to the phone.
- The branch `spike/meeting-speaker-extension`, worktree
  `~/Work/voxtype/.worktrees/spike-speaker-extension`.

Shorthand used below:

```bash
X=~/Work/voxtype/.worktrees/spike-speaker-extension/experiments/meeting-speaker/extension
LOG=$XDG_RUNTIME_DIR/voxtype/meeting-speakers.ndjson
mkdir -p ~/zoom-speaker-test
```

## 1. Before the call (10 minutes)

1. Run the offline tests, so a failure later is about Zoom and not the
   build:
   ```bash
   cd $X && python3 -m pytest mapping tests/test_host.py
   python3 tests/run_headless.py --work ~/zoom-speaker-test/headless
   ```
   Expect every scenario `"ok": true`.
2. Find the browser the web app runs in: `xdg-settings get default-web-browser`
   (`google-chrome.desktop` or `chromium.desktop`).
3. Install the host manifest, one command, for that browser:
   ```bash
   $X/host/install-host.sh --browser chrome      # or: --browser chromium
   ```
   It prints the file it wrote, under `~/.config/google-chrome/NativeMessagingHosts/`
   (or `~/.config/chromium/...`).
4. Load the extension: open `chrome://extensions` in that browser, turn on
   Developer mode, Load unpacked, pick `$X/webext`. Check the ID is
   `objooogogofibigdcmeonejabaiahmoo`. If it differs, the host manifest will
   refuse it: tell the spike author.
5. Open the extension's Details, then Extension options. "Native host"
   should say "connected" within a second. `cat $LOG` should show a
   `host-start` line.
6. In `chrome://extensions/shortcuts` check that Ctrl+Shift+Y (probe) and
   Ctrl+Shift+U (verbose) are bound. If another extension took them, pick
   free keys there.
7. Start a watcher in a terminal you can see during the call:
   ```bash
   tail -n0 -F $LOG | jq -c 'select(.kind=="speaker" or .kind=="mode")
     | {t: (.t/1000|floor|strflocaltime("%H:%M:%S")), active, view, layer, confidence, roster: (.roster|length)}'
   ```

## 2. Start the call (5 minutes)

1. On this machine, start a new Zoom meeting from the web app. Note the time.
2. Join from the phone ("Test Phone") and, if you have it, the laptop
   ("Test Laptop"). Keep the phone and laptop in different rooms or muted
   when not speaking, so only one remote voice is live at a time.
3. Start the Voxtype meeting recording the way you usually do, and note
   the time. Do not pause it during the test: pauses are not anchored on
   the spike's clock.
4. Watch the terminal. When the meeting page appears you should see a first
   event with a roster of 2 or 3 and a view.
   - Nothing at all: press Ctrl+Shift+Y (or "Write a DOM probe" on the
     options page) and go to step 6 for the probe. Write down "no events".

## 3. Gallery view (8 minutes)

Switch Zoom to Gallery view.

1. Turns, each about 10 seconds, with 3 seconds of silence in between:
   phone, laptop, you, phone, laptop, you, phone, laptop. Read a paragraph
   of anything; counting is fine.
2. Watch `active` follow each turn. Note for each turn whether it switched,
   roughly how late, and the `layer`.
3. Note what happens in the 3-second silences: does `active` go to `[]`
   or stay on the last speaker?
4. Note whether your own turns light your own name, and whether `self`
   appears in any event (`jq -c 'select(.self)' $LOG`).
5. Press Ctrl+Shift+Y once while someone is speaking (a probe).

## 4. Speaker view (8 minutes)

Switch Zoom to Speaker view and repeat the eight turns.

1. Note the `layer` (expect `structure` or `class`) and whether `active`
   holds during silences (expect it to stick).
2. Interruption: have the laptop say one short word ("yes") in the middle
   of a phone turn. Note whether the indicator flips to the laptop and
   back, and how fast.
3. Press Ctrl+Shift+Y once (a probe in speaker view).

## 5. Participants pane and per-layer timing (6 minutes)

1. Open the participants pane. `layer` should become `roster`, and `self`
   should be your name.
2. Turn on verbose (Ctrl+Shift+U, or the options page button). A `mode`
   event says `verbose: true`. Events now also come when any layer
   changes, and every event carries `layers` with each layer's own answer.
3. Do six more alternating turns between phone and laptop.
4. Afterwards this shows, per event, what each layer said:
   ```bash
   jq -c 'select(.kind=="speaker") | {t, layers}' $LOG | tail -40
   ```
   The roster icon and the tile border should switch at different times:
   that difference is the per-layer lag.
5. Turn verbose off again (same key).

## 6. Edge cases (8 minutes)

Do each, and note what `active`, `view` and `layer` do:

1. **Screen share** from the phone for 30 seconds while the laptop talks.
2. **Pin** the phone's video on this machine, then have the laptop talk.
   Unpin.
3. **Focus away**: click another window for 30 seconds while the phone
   talks. Does Zoom open a small picture-in-picture window? Do events keep
   coming?
4. **Rename** the phone participant (Zoom: Participants, More, Rename) to
   "Test Phone 2". The roster should change.
5. **Leave and rejoin** from the laptop. The roster should drop and regain
   it.
6. Press Ctrl+Shift+Y once more.

## 7. Mapping (5 minutes, after the call)

1. End the Zoom call for everyone. Stop the Voxtype recording.
2. Export it and run the mapping:
   ```bash
   voxtype meeting export latest --format json > ~/zoom-speaker-test/meeting.json
   cp $LOG ~/zoom-speaker-test/events.ndjson
   cd $X/mapping
   python3 map_meeting.py --meeting ~/zoom-speaker-test/meeting.json \
       --events ~/zoom-speaker-test/events.ndjson --exclude "<your Zoom display name>"
   ```
3. Note for each diarized key the name it proposes, or the reason it
   proposes none, and the measured lag ("lag N ms ... unclamped M ms"). If
   the unclamped lag is far outside 0 to 1500 ms, the clocks are offset:
   rerun with `--offset-ms` set to minus that value and note it.
4. Compare with who really spoke. Wrong names are the result that matters
   most: write each one down with the key and the reason line.

## 8. What to record

Fill in and keep with the meeting notes:

| Item | Value |
|------|-------|
| Browser and version (`chrome://version`) | |
| Meeting top-level or in `#webclient` iframe (frame number in events: 0 means top) | |
| First event arrived (yes / no) | |
| Gallery: layer, switch lag felt, silence behaviour (clears / sticks) | |
| Speaker: layer, switch lag felt, interruption behaviour | |
| Own tile lit when you speak (yes / no); `self` reported (yes / no) | |
| Roster layer: speaking icon lag versus tile border (from verbose) | |
| Screen share / pin / focus-away (PiP) behaviour | |
| Heartbeat stats: `jq -c 'select(.kind=="heartbeat") | .stats' $LOG | tail -1` | |
| Host latency: `jq 'select(.kind=="speaker") | .rt - .t' $LOG | sort -n | tail -1` (ms, max) | |
| `map_meeting.py` output, pasted | |
| Wrong names (key, name, reason) | |
| Names that look odd (pronouns, emoji, "(Guest)") | |

The probes are in the log: `jq -c 'select(.kind=="probe") | .probe.documents[0].classes[:40]' $LOG`.
They show the class names Zoom uses today, which is what the selector table
needs. They also contain your test participants' names, so look them over
before sharing.

## 9. Clean up

Do this before your next real Zoom meeting: the extension runs on every
app.zoom.us page.

```bash
$X/host/install-host.sh --browser chrome --uninstall   # or chromium
rm -f $LOG
```

Then remove the extension in `chrome://extensions` (or switch it off there
if you want to keep it loaded for another round). Keep
`~/zoom-speaker-test/` only as long as you need the results; it holds the
test participants' names and the recording export.
