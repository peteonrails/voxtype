# Voxtype Meeting Speakers (browser extension)

Voxtype's meeting mode tells voices apart ("Remote 1", "Remote 2") but
cannot know their names. This extension reads who the Zoom web client or
Google Meet shows as speaking and hands that to Voxtype on the same
computer, which names the speakers in the transcript while the meeting
runs.

It works in Chrome, Chromium and Brave, on:

- Zoom in the browser, `https://app.zoom.us` (including the installed Zoom
  web app window)
- Google Meet, `https://meet.google.com`

The Zoom desktop app and Firefox are not supported.

## For users

### Install

1. Install Voxtype 1.4.0 or later.
2. Install the extension, one of:
   - **Chrome Web Store**, once it is listed there (gets updates on its
     own, which matters when Zoom or Meet change their pages): search for
     "Voxtype Meeting Speakers". `voxtype setup browser-extension` prints
     the store link when there is one.
   - **From the voxtype package**: open `chrome://extensions`, turn on
     Developer mode, choose *Load unpacked* and pick
     `/usr/share/voxtype/browser-extension`. Updates arrive with voxtype
     package updates.
3. Run `voxtype setup browser-extension`. It registers Voxtype with the
   browser as the program the extension may talk to.
4. Click the extension's toolbar button. It should say *Voxtype: connected*.

Join a meeting in the browser and start a Voxtype meeting recording as
usual. Names appear as people talk. A name you set by hand always wins.

### What it reads and where it goes

- It runs only on `app.zoom.us` and `meet.google.com`.
- It reads the names on the video tiles and in the participants panel, and
  which tile the meeting page marks as speaking. It does not read chat,
  captions, video or audio, and keeps only the meeting ID or code from
  the address.
- Everything goes to Voxtype on this computer through the browser's
  native messaging, and nowhere else. The extension makes no network
  requests, loads no remote code and has no analytics.
- Voxtype keeps the events in a file only you can read, under
  `$XDG_RUNTIME_DIR`, which is cleared when you log out.

### Troubleshooting

- **Not connected**: run `voxtype setup browser-extension` again, then
  reload the extension. If you installed from the store and from the
  package, the two have different IDs; setup allows both.
- **No names after a few minutes of talking**: names are only given when
  the page and the voices agree for long enough. Open the participants
  panel in Zoom, which gives the clearest signal. If Zoom or Meet changed
  their page, the extension's status page has a button that records the
  page layout to Voxtype's local log; attach it to a bug report after
  checking it, since it can contain participant names.
- **Managed browsers**: a work browser whose policy blocks native
  messaging or unpacked extensions cannot run it.

## For contributors

```
browser-extension/
  extension/              the extension; packages install this directory
    manifest.json         MV3, permissions: nativeMessaging + the two origins
    background.js         forwards events to the native host
    content/selectors.js  every selector, with its layer and source (data only)
    content/detector.js   reads the DOM: speakers, roster, view, self
    content/content.js    observer, debounce, change detection, heartbeat
    options.html/.js      status page (toolbar button)
    icons/                rendered from assets/icon.svg
  scripts/build-zip.sh    the Chrome Web Store upload
  scripts/render-icons.sh
  tests/                  unit, manifest and headless Chromium tests
  LIVE_TEST_PLAN.md       Zoom and Meet checks on real calls
```

### Running the tests

```bash
cd browser-extension
make test            # everything below
make test-unit       # manifest/zip/stub-host checks + detector cases
make test-headless   # the whole chain in headless Chromium
```

`make test-unit` runs `python3 -m unittest` over `tests/test_*.py` and
`tests/run_unit.py`, which loads `tests/unit/detector.html` in headless
Chromium: each case builds a DOM snapshot and checks `detect()` on it.

`tests/run_headless.py` builds a test copy of the extension whose content
script also matches `http://127.0.0.1/*`, serves `tests/fixtures/`, and per
scenario starts `chromium --headless=new` with a fresh profile, the native
host manifest written into that profile only, and a host writing NDJSON
under `--work` (default `~/.cache/voxtype-140/speaker-extension/headless`).
The host is `tests/stub_host.py`; `--host "voxtype meeting speaker-host"`
tests the real one. Nothing touches your browser profile, and the browser
is muted and never shows a window.

| Scenario | What it proves |
|----------|----------------|
| gallery, iframe | Zoom gallery tiles; the `#webclient` iframe shell; join/leave; a blip of a class sends nothing |
| speaker | speaker view and back to gallery |
| roster | participants pane icons; several speakers; self from "(me)" |
| renamed | every Zoom class scrambled, the green border still works |
| pinned, share | a pinned tile or a screen share holds the big frame; only the lit strip tile counts, with lower confidence |
| share-strip | a share whose thumbnails sit in a strip the class layer does not know: Zoom's `--active` modifier names the speaker, with `follows` |
| share-green | the same strip lit only by a green border: the speaker is named, without `follows` |
| paging | Zoom emptying the page for a moment sends no empty event |
| self | the user's name holds after the participants pane closes |
| broken | every tile lit at once names nobody |
| meet-classes | Meet's speaking classes |
| meet-activity | speaking classes rotated away: the meter's mutation rate decides; handovers go through silence, never both |
| meet-broken | a class or meter firing on every tile names nobody |
| meet-spotlight | a large tile is never taken for the speaker |
| meet-presenting | a presentation tile is a screen, not a person |
| meet-panel | the participants panel adds people and "(You)" marks the user |

### Event format

This is the contract with the daemon (`voxtype meeting speaker-host`
appends each event to `$XDG_RUNTIME_DIR/voxtype/meeting-speakers.ndjson`,
or `[meeting] speaker_events_path` / `VOXTYPE_MEETING_SPEAKER_EVENTS`,
with `rt`, its receive time). Add fields only; never rename or remove one.
The daemon treats each event as the state until the next one, so a flag
must appear on every event, heartbeats included, for as long as it holds.

```json
{"kind":"speaker","source":"zoom-web","t":1795120448713,
 "active":["Ben"],"roster":["Ana","Ben","Pete"],"view":"gallery",
 "confidence":0.85,"layer":"class","agree":true,"self":"Pete",
 "layers":{"class":["Ben"],"visual":["Ben"]},
 "meeting":"85173157171","platform":"zoom","tab":12,"frame":3,"rt":1795120448775}
```

- `source` is `zoom-web` or `google-meet`; `platform` is `zoom` or `meet`.
- `meeting` is Zoom's numeric meeting ID or Meet's code (`abc-defg-hij`),
  or null.
- `t` is `performance.timeOrigin + performance.now()` (epoch ms) at the
  first DOM change of the batch the event describes.
- `layer` decided `active`; `agree` says whether another present layer saw
  the same set; `confidence` is the layer's base value, +0.1 or -0.2 for
  agreement, -0.15 in a sticky layout.
- `self` is the user's own name once the page has shown it.
- Optional, present only when true: `pinned` (a tile is pinned or
  spotlit), `share` (a screen share or presentation is on screen),
  `suspect` (a layer lit most of the room, so `active` was emptied),
  `follows` (with `pinned` or `share`, and someone in `active`: the layer
  that decided still tracks the voice in that layout, see Detection).
  The daemon names single lines from a pinned or shared stretch only when
  `follows` is set; without it such events count only towards naming a
  whole diarized voice, at their lower confidence.
- Optional diagnostic `matched`: the selectors behind the deciding layer's
  answer, as `layer:selector` (for example
  `["class:.gallery-video-container__video-frame--active"]`, or
  `["activity:meter-rate"]`). Present when someone is active, or on a
  `suspect` event to name the selector that misfired. It never changes
  what is sent, so a new value does not cause an event.
- `tab` and `frame` are added by the service worker.

Other kinds: `heartbeat` every 30 s in a meeting (`active`, `view`,
`layer`, `confidence`, the `pinned`/`share`/`follows`/`suspect` flags that still hold,
and `stats`,
including `stats.selectors`, a count of scans in which each selector
matched), `bye`, `probe` (a DOM survey for re-tuning selectors), `mode`,
`hello`. A probe carries `tileStyles`: the computed border, outline and
shadow of a lit tile next to an unlit one, their parents and empty overlay
children, for checking the green-border layer against what the client
really draws. During a share or pin it also lists the strip's thumbnails
(`strip` when the detector lights one, `strip-unlit` otherwise, each with
its classes) and the big frame (`main`). A probe is sent on its own, at
most every ten minutes, when a share or pin has gone a minute without a
layer that follows the voice.

### Detection

Every layer is evaluated; the first one *present* on the page decides, the
others move the confidence. A layer that lights three or more people and
more than half the room is treated as a broken selector and reports
nobody. The daemon only names a voice after sustained agreement, so the
rule throughout is that an unsure detector reports nobody: a missing event
costs a name, a wrong one could name the wrong person.

**Zoom** (in order): `roster` (participants pane speaking icon, 0.85),
`aria` and `data` (semantic hooks Zoom does not have yet, 0.9), `class`
(Zoom's active-frame classes, 0.75), `strip` (under a pin or share only,
0.7), `structure` (one tile 2.5 times larger than the rest, 0.6), `visual`
(a green border, whatever the classes, 0.5). When a pin, spotlight or
screen share marker is visible in the video area, the big speaker-view
frame and the structure layer are ignored: only frames with an explicit
`--active` modifier count, and the class layer is present only while the
gallery or the speaker bar is on screen.

The `strip` layer covers share layouts the class layer does not know.
Every Zoom frame named `<container>__video-frame` outside the shared
screen and the big frame is a thumbnail; it needs at least two. A
thumbnail is lit by a speaking modifier (`*video-frame--active` on any
container, or a probe such as `is-speaking`) on itself, its own wrapper or
an empty overlay inside it, and then the event `follows`. A thumbnail lit
only by its green border is still named, at 0.5, but without `follows`,
because a border colour has not been seen to track the voice in a share.

Before this layer, a share on the 2026-11-21 call named nobody: a single
big frame made the class layer present, and its empty answer decided for
the whole share, while the green-border layer kept seeing someone.

The live call (2026-11-20, two hours) decided on the `class` layer in 376
of 391 events, on the top-level page (not the `#webclient` iframe), with
scans averaging about 4 ms. The `structure` and `visual` layers matched
only a handful of times, so they are unproven on Zoom's real page: the
green-border check did not recognise Zoom's actual highlight. A probe now
records the lit tile's styles to fix that. Each event's `matched` field
and `stats.selectors` in the heartbeats say which class decided.

**Meet** (in order): `roster`, `aria`, `data`, `class` (Meet's obfuscated
speaking classes, present only while one exists on a tile, 0.75),
`activity` (the tile's audio meter changing classes in at least 5 of the
last fifteen 100 ms slots, and within the last 400 ms, 0.55). Both are
per tile, so a presentation or pin does not stop them following the
voice, and their events carry `follows` then. Geometry
picks the view but never a speaker, because every two-person Meet call
shows the other person large. A presentation tile is never a speaker.
The Meet detector has not been tried on a real call yet; see
`LIVE_TEST_PLAN.md`.

Selectors and their sources are in `extension/content/selectors.js`.
They come from the DOM facts recorded by Vexa (Apache-2.0), Amazon
Transcribe LMA (MIT-0), scribe (MIT), vibeconf-app (MIT) and, for facts
only, Attendee (Elastic License 2.0). No code was copied from any of them.

### IDs, the key and the store

- The manifest's `key` is a public key that gives the unpacked extension
  the ID `objooogogofibigdcmeonejabaiahmoo`, wherever it is loaded from.
  Its private half was never kept; it is only needed to sign a CRX.
- The Chrome Web Store refuses a manifest with a key and assigns its own
  ID. `scripts/build-zip.sh` (`make zip`) writes the upload,
  `dist/voxtype-meeting-speakers-<version>.zip`, with the key removed.
- The native host manifest that `voxtype setup browser-extension` writes
  must list both IDs in `allowed_origins`. The store ID is known only after
  the first upload; it then has to be added to voxtype.
- Version: the voxtype release it ships with (`1.4.0`), plus a fourth
  number for store-only fixes between releases (`1.4.0.1`). The store needs
  every upload to have a higher version.
- Store listing and privacy policy drafts are kept outside the repo until
  they are approved.

### Firefox

Not supported. It would take:

- `browser_specific_settings.gecko.id` in the manifest (for example
  `meeting-speakers@voxtype.io`), and `background.scripts` next to
  `background.service_worker`, since Firefox runs MV3 backgrounds as event
  pages.
- A second host manifest format: Firefox reads
  `~/.mozilla/native-messaging-hosts/io.voxtype.meeting_speaker.json` with
  `allowed_extensions: ["meeting-speakers@voxtype.io"]` instead of
  `allowed_origins`, and passes the host different arguments. `voxtype
  setup browser-extension` would need a `--browser firefox`.
- Signing and listing on addons.mozilla.org.
- Firefox has no Document Picture-in-Picture, so that path goes unused.
- The `chrome.*` calls the extension makes all exist in Firefox, so the
  content scripts would not change.
