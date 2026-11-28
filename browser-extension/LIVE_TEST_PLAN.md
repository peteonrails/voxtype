# Live test plan: meeting speaker extension

Two parts: a short Zoom check of what changed since the 2026-11-20 call
(pins, screen share, gallery paging, the user's own name), and a first
Google Meet call. Run both in **test meetings you host, with only your own
devices in them**: the extension reads every participant's name, and the
probes record the page structure with names in it.

Time needed: about 25 minutes for Zoom, 35 for Meet.

## 0. Setup (10 minutes, once)

You need this machine, a phone and, ideally, a second laptop. With only a
phone, every check still works but the Meet mapping step sees one remote
voice. Wear headphones on this machine so remote voices don't reach its
microphone.

```bash
X=~/Work/voxtype/.worktrees/speaker-names-extension/browser-extension
LOG=$XDG_RUNTIME_DIR/voxtype/meeting-speakers.ndjson
mkdir -p ~/speaker-test
```

1. Run the offline tests, so a failure later is about the meeting page and
   not the build:
   ```bash
   cd $X && make test
   ```
   Expect `26 passed, 0 failed` and `16/16 scenarios passed`.
2. The native host. Once the daemon branch is installed, run
   `voxtype setup browser-extension` for the browser you use. Until then
   the spike's host manifest already in `~/.config/chromium` works as is:
   the extension keeps the same ID and host name.
3. In `chrome://extensions`, remove the spike's copy if it is loaded, then
   Developer mode, *Load unpacked*, pick `$X/extension`. Check the ID is
   `objooogogofibigdcmeonejabaiahmoo`.
4. Click the extension's toolbar button: *Voxtype: connected*. `tail -1 $LOG`
   shows a `host-start` line.
5. In `chrome://extensions/shortcuts` check Ctrl+Shift+Y (probe) and
   Ctrl+Shift+U (verbose) are bound.
6. Start a watcher you can see during the calls:
   ```bash
   tail -n0 -F $LOG | jq -c 'select(.kind=="speaker" or .kind=="mode")
     | {t: (.t/1000|floor|strflocaltime("%H:%M:%S")), src: .source, active, view, layer,
        confidence, self, pinned, share, suspect, roster: (.roster|length)}'
   ```

## Part 1: Zoom, what changed (25 minutes)

Start a Zoom meeting from the web app, join from the phone ("Test Phone")
and the laptop ("Test Laptop"), and start the Voxtype meeting recording.

1. **Gallery paging.** With three participants Zoom shows one page; if you
   can, add the laptop's second browser tab as a fourth participant and
   shrink the window until Zoom pages the gallery. Page back and forth
   while the phone talks. Expect no event with `view: "unknown"` and an
   empty roster (the 1.5 s hold); the old build sent one on every page.
2. **Self.** Open the participants pane once (`self` becomes your name),
   close it, and talk. Every later event should still carry `self`.
3. **Pin.** Speaker view, pin the phone's video, then have the laptop talk.
   Expect `pinned: true`, confidence lower than before (0.6 or so), and
   `active` following the laptop through the lit thumbnail, or `[]` if
   Zoom shows no lit thumbnail while pinned. It must never stay on the
   phone while the laptop talks. Unpin. Repeat with *Spotlight*.
4. **Screen share.** Share the phone's screen for 60 seconds while the
   laptop and the desktop take turns. Expect `share: true` on every event
   and `active` following whoever talks. Note the `layer`: `class` or
   `strip` with `follows: true` means the thumbnails' own speaking class
   was found; `strip` without `follows` (`matched: ["strip:green-edge"]`)
   means only the green border was. Press Ctrl+Shift+Y while the laptop
   talks, then:
   ```bash
   jq -c 'select(.kind=="probe") | .probe.tileStyles[] | {state, cls: .tile.cls}' $LOG | tail -8
   ```
   The `strip` entry's `cls` shows the class Zoom puts on the speaking
   thumbnail. If `active` stayed empty, the `strip-unlit` entries show
   what the thumbnails look like instead: send those lines.
5. **Selectors.** After the call:
   ```bash
   jq -c 'select(.kind=="heartbeat") | .stats.selectors' $LOG | tail -1
   ```
   This lists which selector matched during the call. Write down every
   `class:`, `pin:` and `share:` key. A `pin:` or `share:` key while
   nothing was pinned or shared means a marker fires falsely: note which.
6. Press Ctrl+Shift+Y during the pin and during the share, so the probes
   show what Zoom draws for them.
7. **Gallery probe for the green border.** In gallery view, while the
   phone talks and its tile is lit, press Ctrl+Shift+Y. Then:
   ```bash
   jq -c 'select(.kind=="probe") | .probe.tileStyles' $LOG | tail -1
   ```
   The `lit` entry shows how Zoom draws the speaking highlight (border,
   outline, box-shadow, or a pseudo-element on the tile or an overlay
   child). The last call showed the extension's green-border check doesn't
   recognise it; this is what fixes it.
8. **Which class decided.** `jq -r 'select(.kind=="speaker") | .matched[]?' $LOG | sort | uniq -c`

## Part 2: Google Meet (35 minutes)

Meet's detector was built from other projects' notes and fixture pages, not
a real call. This part decides whether it ships enabled.

### Start the call

1. On this machine, open `https://meet.google.com`, start a new meeting
   (signed in to your Google account). Note the meeting code.
2. Join from the phone (Meet app or browser, as "Test Phone") and the
   laptop's browser ("Test Laptop"). The laptop must **not** run the
   extension, so its events don't mix in.
3. Start the Voxtype meeting recording.
4. The watcher should show `src: "google-meet"` events with a roster of
   2 or 3 within a few seconds. If nothing comes, press Ctrl+Shift+Y and
   skip to step 6 of *Edge cases* for the probe.

### Turns (10 minutes)

Layout *Auto*, then *Tiled*.

1. In each layout, turns of about 10 seconds with 3 seconds of silence:
   phone, laptop, you, phone, laptop, you.
2. For each turn note whether `active` switched, roughly how late, and the
   `layer`. Expect `class` if Meet still uses the speaking classes the
   extension knows, otherwise `activity`. Expect `active` to go back to
   `[]` within about half a second of a speaker stopping.
3. Your own turns should light your name. `self` should be your name from
   the start (Meet marks your tile), and your tile should not appear as
   "You" in the roster.
4. **Wrong names are the result that matters.** If `active` ever names
   someone who is not talking, stop and press Ctrl+Shift+Y right away, then
   write down the time.

### Per-layer timing (5 minutes)

1. Turn on verbose (Ctrl+Shift+U).
2. Six alternating turns between phone and laptop.
3. `jq -c 'select(.kind=="speaker" and .source=="google-meet") | {t, layers}' $LOG | tail -40`
   shows what each layer said. Note whether `class` and `activity` agree.
4. Verbose off.

### Edge cases (10 minutes)

1. **Spotlight / sidebar layout**, nobody talking for 10 seconds: `active`
   must stay `[]` even though one tile is large.
2. **Pin** the phone; the laptop talks. `active` must follow the laptop.
3. **Present** a tab from the laptop for 30 seconds while the phone talks.
   Expect `share: true`, and the presentation tile never in `roster` or
   `active`.
4. **Participants panel** open while the phone talks: the roster may grow
   (people off screen), `self` stays yours.
5. **Mute** the phone and have it make noise: `active` should not name it
   (a muted meter does not move).
6. Press Ctrl+Shift+Y once more.

### Mapping (5 minutes, after the call)

1. End the call for everyone and stop the Voxtype recording.
2. Look at the transcript (`voxtype meeting show latest` or the meeting
   view). Note which remote speakers got names and whether any name is on
   the wrong person. With the daemon branch installed this is the live
   naming; without it, keep `$LOG` and the export for the daemon agent:
   ```bash
   voxtype meeting export latest --format json > ~/speaker-test/meet.json
   cp $LOG ~/speaker-test/meet-events.ndjson
   ```

## What to record

| Item | Zoom | Meet |
|------|------|------|
| Browser and version (`chrome://version`) | | |
| Events arrived (yes / no) | | |
| Deciding layer(s) | | |
| Switch lag felt | | |
| Silence: clears or sticks | | |
| `self` reported, and held after the pane closed (Zoom) | | |
| Pin: `pinned` flag, `active` behaviour | | |
| Share or present: `share` flag, `active` behaviour | | |
| Spotlight with nobody talking: stays `[]` (Meet) | | |
| `stats.selectors` from the last heartbeat | | |
| Any `suspect: true` events, and when | | |
| Wrong names (time, who was named, who talked) | | |
| Names in the transcript, right / wrong / none | | |
| Heartbeat scan time: `.stats.scanMs / .stats.scans`, `.stats.scanMsMax` | | |

The probes: `jq -c 'select(.kind=="probe") | .probe.documents[0].classes[:40]' $LOG`.
For Meet also `.probe.documents[0].data[:20]` (the data attributes) and
`.leaves` (where the names sit). They show today's class names, which is
what `extension/content/selectors.js` needs, and they contain your test
participants' names, so look them over before sharing.

## Clean up

The extension runs on every Zoom web and Meet page. Before your next real
meeting either keep it (it is the shipping build) or switch it off in
`chrome://extensions`. Remove `~/speaker-test/` when you no longer need the
results; it holds the test participants' names and the recording export.
