// Watches the meeting page and reports speaker changes to the background
// worker. Event-driven: a MutationObserver wakes a short debounced scan; a
// scan sends an event only when the lit speakers, the roster, the view or
// the user's own name changed.

(() => {
  if (globalThis.__voxtypeSpeakerLoaded) return;
  globalThis.__voxtypeSpeakerLoaded = true;

  const TEST = !!globalThis.VOXTYPE_TEST;
  const { detect, probe } = globalThis.VoxtypeSpeakerDetect;
  const { MEET } = globalThis.VoxtypeSelectors;

  function platformOf() {
    const host = location.hostname;
    if (host === 'app.zoom.us') return 'zoom';
    if (host === 'meet.google.com') return 'meet';
    if (TEST) return document.documentElement.dataset.voxtypeFixture || null;
    return null;
  }
  const platform = platformOf();
  if (!platform) return;
  const source = platform === 'meet' ? 'google-meet' : 'zoom-web';

  const now = () => performance.timeOrigin + performance.now();

  // Zoom: the numeric meeting ID from /wc/<id>/... or /wc/join/<id>.
  // Meet: the meeting code, /abc-defg-hij. Nothing else from the URL (a
  // Zoom link's pwd= stays put).
  function meetingId() {
    const p = location.pathname;
    if (platform === 'meet') return (/^\/([a-z]{3,4}-[a-z]{4}-[a-z]{3,4})(?:$|[/?])/.exec(p) || [])[1] || null;
    return (/\/wc\/(?:join\/)?(\d{9,11})/.exec(p) || [])[1] || null;
  }

  const DEBOUNCE_MS = 60;     // let a React commit finish before reading
  const MAX_WAIT_MS = 200;    // but never sit on a change longer than this
  // Tests shorten it so a fixture run sees heartbeats at all.
  const HEARTBEAT_MS = TEST ? 2_000 : 30_000;
  const AUTO_PROBE_AFTER_MS = 60_000;
  // Zoom empties the video area for a moment when it pages through the
  // gallery or switches view. An empty page has to stay empty this long
  // before it is reported, so those moments don't clear the speaker.
  const EMPTY_HOLD_MS = 1500;
  // Meet's audio meters: mutations per tile over this window, in 100 ms slots.
  const ACTIVITY_WINDOW_MS = 1500;
  const ACTIVITY_RECENT_MS = 400;
  const ACTIVITY_RESCAN_MS = 250;

  let docs = [document];
  let lastKey = null;
  let lastState = null;
  let knownSelf = null;
  let emptySince = null;
  let pendingSince = null;
  let timer = null;
  let activityTimer = null;
  let alive = true;
  let probedAt = 0;
  let tilesSince = null;
  let verbose = false;
  const stats = { mutations: 0, scans: 0, scanMs: 0, scanMsMax: 0, events: 0, suspect: 0, selectors: {} };
  // Meet: participant id -> Set of busy 100 ms slot numbers.
  const activity = new Map();

  function send(ev) {
    if (!alive) return;
    const full = { source, meeting: meetingId(), platform, ...ev };
    if (TEST) {
      console.info('VOXTYPE_EVENT ' + JSON.stringify(full));
      document.dispatchEvent(new CustomEvent('voxtype-speaker-event', { detail: JSON.stringify(full) }));
    }
    try {
      chrome.runtime.sendMessage(full).catch(() => {});
    } catch (_) {
      // The extension was reloaded or removed: this script is orphaned.
      stop();
    }
  }

  function activityRates() {
    if (platform !== 'meet') return null;
    const t = now();
    const oldest = Math.floor((t - ACTIVITY_WINDOW_MS) / 100);
    const recent = Math.floor((t - ACTIVITY_RECENT_MS) / 100);
    const rates = new Map();
    for (const [id, slots] of activity) {
      let latest = -1;
      for (const s of slots) {
        if (s < oldest) slots.delete(s);
        else latest = Math.max(latest, s);
      }
      if (!slots.size) { activity.delete(id); continue; }
      // A meter that stopped moving has stopped talking, even while its
      // busy slots are still inside the window.
      rates.set(id, latest >= recent ? slots.size : 0);
    }
    return rates;
  }

  function isEmpty(state) {
    return !state.active.length && !state.roster.length && state.view === 'unknown';
  }

  function scan() {
    timer = null;
    const t = pendingSince;
    pendingSince = null;
    const t0 = performance.now();
    const rates = activityRates();
    let state;
    try {
      state = detect(docs, platform, { activity: rates });
    } catch (e) {
      return;
    }
    const ms = performance.now() - t0;
    stats.scans++;
    stats.scanMs += ms;
    stats.scanMsMax = Math.max(stats.scanMsMax, ms);
    if (state.suspect) stats.suspect++;
    for (const k of Object.keys(state.hits)) stats.selectors[k] = (stats.selectors[k] || 0) + 1;

    // Meet's meters fall silent when the talking stops; nothing in the DOM
    // says so, so look again until every meter has gone quiet.
    if (rates && rates.size && !activityTimer) {
      activityTimer = setTimeout(() => { activityTimer = null; schedule(); }, ACTIVITY_RESCAN_MS);
    }

    // The client shows "(me)" only while the participants pane is open;
    // once seen, the user's name holds for the rest of the page.
    if (state.self) knownSelf = state.self;

    const empty = isEmpty(state);
    let at = t ?? now();
    if (empty && lastKey !== null && !isEmpty(lastState)) {
      if (emptySince === null) {
        emptySince = at;
        setTimeout(schedule, EMPTY_HOLD_MS);
      }
      if (now() - emptySince < EMPTY_HOLD_MS) return;
      at = emptySince;
    }
    if (!empty) emptySince = null;

    // Verbose (a live-test aid) also reports changes in the layers that
    // did not decide, so each layer's own timing can be measured.
    const key = JSON.stringify([state.active, state.roster, state.view, knownSelf,
      state.pinned, state.share, state.follows, state.suspect, verbose ? state.layers : null]);
    if (key !== lastKey && !(lastKey === null && empty)) {
      stats.events++;
      const ev = {
        kind: 'speaker', t: Math.round(at),
        active: state.active, roster: state.roster, view: state.view,
        confidence: state.confidence, layer: state.layer, agree: state.agree, self: knownSelf,
        layers: state.layers,
      };
      if (state.pinned) ev.pinned = true;
      if (state.share) ev.share = true;
      if (state.follows) ev.follows = true;
      if (state.suspect) ev.suspect = true;
      if (state.matched.length) ev.matched = state.matched;
      send(ev);
    }
    lastKey = key;
    lastState = state;
    maybeAutoProbe(state);
  }

  function schedule() {
    const t = now();
    if (pendingSince === null) pendingSince = t;
    if (timer) clearTimeout(timer);
    timer = setTimeout(scan, t - pendingSince >= MAX_WAIT_MS ? 0 : DEBOUNCE_MS);
  }

  function noteActivity(records) {
    const slot = Math.floor(now() / 100);
    for (const r of records) {
      if (r.type === 'characterData') continue;  // a name being typed, not a meter
      if (r.type === 'attributes' && r.attributeName !== 'class') continue;
      const el = r.target.nodeType === 1 ? r.target : r.target.parentElement;
      const tile = el && el.closest(MEET.tiles);
      if (!tile) continue;
      const id = tile.getAttribute('data-participant-id') || tile.getAttribute('data-requested-participant-id');
      if (!id) continue;
      let slots = activity.get(id);
      if (!slots) activity.set(id, slots = new Set());
      slots.add(slot);
    }
  }

  const observer = new MutationObserver((records) => {
    stats.mutations += records.length;
    if (platform === 'meet') noteActivity(records);
    schedule();
  });
  function observe(doc) {
    // No 'style' in the filter: Zoom animates audio meters through inline
    // style, which would wake the scan many times a second.
    observer.observe(doc.documentElement || doc, {
      subtree: true, childList: true, characterData: true, attributes: true,
      attributeFilter: ['class', 'aria-label', 'role', 'alt', 'hidden', 'data-participant-id',
        'data-requested-participant-id', 'data-self-name', 'data-speaking', 'data-active-speaker',
        'data-is-speaking'],
    });
  }
  observe(document);

  // Zoom and Meet can move the call into a Document Picture-in-Picture
  // window when the page loses focus. Content scripts don't run there, so
  // watch its document from here.
  if (globalThis.documentPictureInPicture) {
    documentPictureInPicture.addEventListener('enter', (e) => {
      const pip = e.window.document;
      docs = [document, pip];
      observe(pip);
      e.window.addEventListener('pagehide', () => { docs = [document]; schedule(); });
      schedule();
    });
  }

  function sendProbe(reason) {
    probedAt = Date.now();
    send({ kind: 'probe', t: Math.round(now()), reason, probe: probe(docs, platform, { activity: activityRates() }) });
  }

  // When the page shows tiles but no layer has found an active speaker for
  // a minute, the client has probably changed its DOM: record what it looks
  // like now, at most once every ten minutes. A share or pin that no
  // voice-following layer covers counts too, so the probe records how the
  // client marks the speaker in that layout.
  function maybeAutoProbe(state) {
    const tiles = state.roster.length >= 2;
    if (!tiles) { tilesSince = null; return; }
    if (tilesSince === null) tilesSince = Date.now();
    const noLayer = state.layer === null || state.layer === 'visual' || state.suspect
      || ((state.pinned || state.share) && !state.follows);
    if (noLayer && Date.now() - tilesSince > AUTO_PROBE_AFTER_MS && Date.now() - probedAt > 600_000) {
      sendProbe('no active-speaker layer matched for a minute');
    }
  }

  const heartbeat = setInterval(() => {
    if (!lastState || (!lastState.active.length && !lastState.roster.length)) return;
    // The daemon treats each event as the state until the next one, so a
    // heartbeat repeats the flags that still hold.
    const ev = {
      kind: 'heartbeat', t: Math.round(now()), active: lastState.active, view: lastState.view,
      layer: lastState.layer, confidence: lastState.confidence,
      stats: { ...stats, scanMs: Math.round(stats.scanMs) },
    };
    if (lastState.pinned) ev.pinned = true;
    if (lastState.share) ev.share = true;
    if (lastState.follows) ev.follows = true;
    if (lastState.suspect) ev.suspect = true;
    send(ev);
  }, HEARTBEAT_MS);

  addEventListener('pagehide', () => {
    if (lastState && (lastState.active.length || lastState.roster.length)) {
      send({ kind: 'bye', t: Math.round(now()), active: [], roster: [] });
    }
  });

  chrome.runtime.onMessage.addListener((msg) => {
    if (msg && msg.cmd === 'probe') sendProbe('requested');
    if (msg && msg.cmd === 'verbose') {
      verbose = !verbose;
      send({ kind: 'mode', t: Math.round(now()), verbose });
      schedule();
    }
  });

  if (TEST) {
    // The fixture says when its scenario is over, so the test knows when
    // every event it should expect has been sent.
    document.addEventListener('voxtype-fixture', (e) => {
      send({ kind: 'fixture', t: Math.round(now()), note: String(e.detail), stats });
    });
    document.addEventListener('voxtype-probe', () => sendProbe('fixture'));
    document.dispatchEvent(new CustomEvent('voxtype-ready'));
  }

  function stop() {
    alive = false;
    observer.disconnect();
    clearInterval(heartbeat);
  }

  schedule();
})();
