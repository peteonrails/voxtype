// Watches the meeting page and reports speaker changes to the background
// worker. Event-driven: a MutationObserver wakes a short debounced scan; a
// scan sends an event only when the lit speakers, the roster, the view or
// the user's own name changed.

(() => {
  if (globalThis.__voxtypeSpeakerLoaded) return;
  globalThis.__voxtypeSpeakerLoaded = true;

  const TEST = !!globalThis.VOXTYPE_TEST;
  const { detect, probe } = globalThis.VoxtypeSpeakerDetect;

  function platformOf() {
    const host = location.hostname;
    if (host === 'app.zoom.us') return 'zoom';
    if (host === 'meet.google.com') return 'meet';
    if (TEST) return document.documentElement.dataset.voxtypeFixture || null;
    return null;
  }
  const platform = platformOf();
  if (!platform) return;
  const source = platform === 'meet' ? 'meet-web' : 'zoom-web';

  const now = () => performance.timeOrigin + performance.now();
  const meeting = (/\/wc\/(?:join\/)?(\d{9,11})/.exec(location.pathname) || [])[1] || null;

  const DEBOUNCE_MS = 60;     // let a React commit finish before reading
  const MAX_WAIT_MS = 200;    // but never sit on a change longer than this
  const HEARTBEAT_MS = 30_000;
  const AUTO_PROBE_AFTER_MS = 60_000;

  let docs = [document];
  let lastKey = null;
  let lastState = null;
  let pendingSince = null;
  let timer = null;
  let alive = true;
  let probedAt = 0;
  let tilesSince = null;
  let verbose = false;
  const stats = { mutations: 0, scans: 0, scanMs: 0, scanMsMax: 0, events: 0 };

  function send(ev) {
    if (!alive) return;
    const full = { source, meeting, platform, ...ev };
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

  function scan() {
    timer = null;
    const t = pendingSince;
    pendingSince = null;
    const t0 = performance.now();
    let state;
    try {
      state = detect(docs, platform);
    } catch (e) {
      return;
    }
    const ms = performance.now() - t0;
    stats.scans++;
    stats.scanMs += ms;
    stats.scanMsMax = Math.max(stats.scanMsMax, ms);

    // Verbose (a live-test aid) also reports changes in the layers that
    // did not decide, so each layer's own timing can be measured.
    const key = JSON.stringify([state.active, state.roster, state.view, state.self,
      verbose ? state.layers : null]);
    const empty = !state.active.length && !state.roster.length && state.view === 'unknown';
    if (key !== lastKey && !(lastKey === null && empty)) {
      stats.events++;
      send({
        kind: 'speaker', t: Math.round(t ?? now()),
        active: state.active, roster: state.roster, view: state.view,
        confidence: state.confidence, layer: state.layer, agree: state.agree, self: state.self,
        layers: state.layers,
      });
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

  const observer = new MutationObserver((records) => {
    stats.mutations += records.length;
    schedule();
  });
  function observe(doc) {
    // No 'style' in the filter: Zoom animates audio meters through inline
    // style, which would wake the scan many times a second.
    observer.observe(doc.documentElement || doc, {
      subtree: true, childList: true, characterData: true, attributes: true,
      attributeFilter: ['class', 'aria-label', 'role', 'alt', 'hidden', 'data-participant-id',
        'data-self-name', 'data-speaking', 'data-active-speaker', 'data-is-speaking'],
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
    send({ kind: 'probe', t: Math.round(now()), reason, probe: probe(docs, platform) });
  }

  // When the page shows tiles but no layer has ever found an active speaker
  // for a minute, Zoom has probably changed its DOM: record what it looks
  // like now, at most once every ten minutes.
  function maybeAutoProbe(state) {
    const tiles = state.roster.length >= 2;
    if (!tiles) { tilesSince = null; return; }
    if (tilesSince === null) tilesSince = Date.now();
    const noLayer = state.layer === null || state.layer === 'visual';
    if (noLayer && Date.now() - tilesSince > AUTO_PROBE_AFTER_MS && Date.now() - probedAt > 600_000) {
      sendProbe('no active-speaker layer matched for a minute');
    }
  }

  const heartbeat = setInterval(() => {
    if (!lastState || (!lastState.active.length && !lastState.roster.length)) return;
    send({
      kind: 'heartbeat', t: Math.round(now()), active: lastState.active, view: lastState.view,
      layer: lastState.layer, stats: { ...stats, scanMs: Math.round(stats.scanMs) },
    });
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
      send({ kind: 'fixture', t: Math.round(now()), note: String(e.detail) });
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
