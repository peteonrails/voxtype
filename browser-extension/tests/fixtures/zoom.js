// Drives zoom.html through a scenario: tiles light up, people join and
// leave, the view changes, a tile is pinned, a screen is shared. Each step
// is recorded with the time of the DOM change so the test can compare it
// with the event timestamps.

(() => {
  const params = new URLSearchParams(location.search);
  const scenario = params.get('scenario') || 'gallery';
  const renamed = scenario === 'renamed';
  const C = renamed
    ? { wrap: 'x7gw', frame: 'x7gf', active: 'x7ga', avatar: 'x7av', footer: 'x7ft' }
    : {
        wrap: 'gallery-video-container__wrap',
        frame: 'gallery-video-container__video-frame',
        active: 'gallery-video-container__video-frame--active',
        avatar: 'video-avatar__avatar',
        footer: 'video-avatar__avatar-footer',
      };
  const left = document.getElementById('wc-container-left');
  const right = document.getElementById('wc-container-right');
  const now = () => performance.timeOrigin + performance.now();
  const steps = [];
  let people = [];
  let view = 'gallery';
  // Speaker view: who has the big frame (pinned, spotlit) and what else
  // fills the main area.
  let main = null;
  let marker = null;

  function el(tag, cls, attrs = {}, kids = []) {
    const e = document.createElement(tag);
    if (cls) e.className = cls;
    for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
    for (const k of kids) e.append(k);
    return e;
  }

  function avatar(name) {
    const span = el('span', '', renamed ? {} : { role: 'none' });
    span.textContent = name;
    const kids = [el('canvas', '', { width: 160, height: 90 })];
    if (!renamed) kids.push(el('img', 'video-avatar__avatar-img', { alt: name }));
    kids.push(el('div', C.footer, {}, [span]));
    return el('div', C.avatar, {}, kids);
  }

  function galleryFrame(name) {
    return el('div', C.frame, { 'data-fixture-name': name }, [avatar(name)]);
  }

  function renderGallery() {
    left.replaceChildren(el('div', C.wrap, {}, people.map(p => galleryFrame(p.name))));
  }

  // The big frame shows `main` when something holds it (a pin, spotlight
  // or share), else whoever talks; the strip marks whoever talks.
  function renderSpeaker(activeName) {
    const kids = [];
    if (marker === 'share') {
      kids.push(el('div', 'sharee-container', { id: 'sharee-container' }, [
        el('canvas', 'sharee-container__canvas', { width: 640, height: 360 }),
      ]));
    }
    const big = main || activeName;
    const frame = el('div', 'speaker-active-container__video-frame', {}, big ? [avatar(big)] : []);
    if (marker === 'pin') frame.append(el('div', 'video-avatar__pinned-icon', {}, [el('svg', '')]));
    kids.push(el('div', 'speaker-active-container__wrap', {}, [frame]));
    kids.push(el('div', 'speaker-bar-container__wrap', {}, people.map(p => {
      const cls = 'speaker-bar-container__video-frame' +
        (p.name === activeName ? ' speaker-bar-container__video-frame--active' : '');
      return el('div', cls, { 'data-fixture-name': p.name }, [avatar(p.name)]);
    })));
    left.replaceChildren(...kids);
  }

  // A share whose thumbnails sit in a strip the class layer does not know,
  // beside a small frame that keeps showing one person. `lit` says how the
  // strip marks the speaker: Zoom's BEM modifier ('modifier', drawn green
  // as well) or a green border under an unknown class ('green').
  function renderShareStrip(activeName, lit) {
    const frame = 'share-strip-container__video-frame';
    const on = lit === 'modifier' ? 'share-strip-container__video-frame--active' : 'x9q-on';
    left.replaceChildren(
      el('div', 'sharee-container', { id: 'sharee-container' }, [
        el('canvas', 'sharee-container__canvas', { width: 640, height: 360 }),
      ]),
      el('div', 'single-main-container__video-frame', {}, [avatar(main)]),
      el('div', 'share-strip-container__wrap', {}, people.map(p =>
        el('div', frame + (p.name === activeName ? ` ${on}` : ''), { 'data-fixture-name': p.name }, [avatar(p.name)]))),
    );
  }

  function renderRoster() {
    const rows = people.map((p, i) => {
      const label = `${p.name}${p.self ? ' (Host, me)' : ''},computer audio unmuted,video off`;
      const name = el('span', 'participants-item__display-name');
      name.textContent = p.name;
      return el('li', 'participants-li', { role: 'listitem', 'aria-label': label, id: `participants-list-${i}`, 'data-fixture-name': p.name }, [
        el('div', 'participants-item__item-layout', {}, [
          el('span', 'participants-item__name-section', {}, [name]),
          el('span', 'participants-item__mic', {}, [el('svg', 'mic-icon')]),
        ]),
      ]);
    });
    right.replaceChildren(el('div', 'participants-section-container', {}, [
      el('ul', '', { id: 'participants-ul', role: 'list', 'aria-label': 'Participants list' }, rows),
    ]));
  }

  function setActive(name) {
    if (view === 'share-modifier' || view === 'share-green') {
      renderShareStrip(name, view === 'share-modifier' ? 'modifier' : 'green');
    } else if (view === 'speaker') {
      renderSpeaker(name);
    } else {
      for (const f of left.querySelectorAll('[data-fixture-name]')) {
        f.classList.toggle(C.active, f.dataset.fixtureName === name);
      }
    }
  }

  function setAllActive() {
    for (const f of left.querySelectorAll('[data-fixture-name]')) f.classList.add(C.active);
  }

  function setSpeaking(names) {
    for (const row of right.querySelectorAll('[data-fixture-name]')) {
      const slot = row.querySelector('.participants-item__mic');
      const speaking = names.includes(row.dataset.fixtureName);
      slot.replaceChildren(speaking ? el('span', 'participants-icon__voip-speaking-icon') : el('svg', 'mic-icon'));
    }
  }

  function join(name) {
    people.push({ name });
    if (view === 'gallery') left.querySelector('.' + C.wrap).append(galleryFrame(name));
    if (right.firstChild) renderRoster();
  }

  function leave(name) {
    people = people.filter(p => p.name !== name);
    left.querySelector(`[data-fixture-name="${name}"]`)?.remove();
    if (right.firstChild) renderRoster();
  }

  // A class removed and put back within one task: no event may come of it.
  function blip(name) {
    const f = left.querySelector(`[data-fixture-name="${name}"]`);
    f.classList.remove(C.active);
    void f.offsetWidth;
    f.classList.add(C.active);
  }

  // Zoom empties the video area for a moment when paging the gallery.
  function page(lit) {
    left.replaceChildren();
    setTimeout(() => { renderGallery(); setActive(lit); }, 300);
  }

  const SCENARIOS = {
    gallery: [
      () => setActive('Ana'),
      () => setActive('Ben'),
      () => blip('Ben'),
      () => join('Cleo'),
      () => setActive('Cleo'),
      () => leave('Ben'),
      () => setActive('Ana'),
      () => setActive(null),
    ],
    speaker: [
      () => { view = 'speaker'; renderSpeaker('Ana'); },
      () => setActive('Ben'),
      () => setActive('Ana'),
      () => { view = 'gallery'; renderGallery(); setActive('Ana'); },
      () => setActive('Ben'),
    ],
    roster: [
      () => { renderRoster(); },
      () => setSpeaking(['Ana']),
      () => setSpeaking(['Ana', 'Ben']),
      () => setSpeaking(['Ben']),
      () => setSpeaking([]),
    ],
    renamed: [
      () => setActive('Ana'),
      () => setActive('Ben'),
      () => setActive(null),
    ],
    // Ana is pinned: the big frame stays hers while Ben talks.
    pinned: [
      () => { view = 'speaker'; main = 'Ana'; marker = 'pin'; renderSpeaker('Ana'); },
      () => setActive('Ben'),
      () => setActive('Ana'),
      () => setActive('Ben'),
    ],
    // Cleo shares her screen; the big frame keeps showing Ana.
    share: [
      () => { view = 'speaker'; main = 'Ana'; marker = 'share'; renderSpeaker('Ana'); },
      () => setActive('Ben'),
      () => setActive('Ana'),
    ],
    // Cleo shares; the thumbnails follow the voice through Zoom's modifier
    // while the small main frame stays on Ana.
    'share-strip': [
      () => { view = 'share-modifier'; main = 'Ana'; setActive('Ana'); },
      () => setActive('Ben'),
      () => setActive('Ana'),
      () => setActive(null),
    ],
    // The same with a speaking class this detector does not know: only the
  // green border it draws lights a tile.
    'share-green': [
      () => { view = 'share-green'; main = 'Ana'; setActive('Ana'); },
      () => setActive('Ben'),
      () => setActive(null),
    ],
    paging: [
      () => setActive('Ana'),
      () => page('Ana'),
      () => setActive('Ben'),
      () => page('Ben'),
      () => setActive(null),
    ],
    // The pane shows "(me)" once and is closed; the name holds.
    self: [
      () => renderRoster(),
      () => right.replaceChildren(),
      () => setActive('Ana'),
      () => setActive('Ben'),
    ],
    // A selector that suddenly matches every tile must name nobody.
    broken: [
      () => setAllActive(),
      () => setActive('Ana'),
    ],
  };

  people = [{ name: 'Pete', self: true }, { name: 'Ana' }, { name: 'Ben' }];
  if (scenario.startsWith('share')) people.push({ name: 'Cleo' });
  renderGallery();

  const STEP_MS = Number(params.get('step') || 1000);
  function run() {
    const timeline = SCENARIOS[scenario];
    timeline.forEach((fn, i) => {
      setTimeout(() => {
        const t = now();
        fn();
        steps.push({ i, t: Math.round(t) });
      }, 500 + i * STEP_MS);
    });
    setTimeout(() => {
      if (params.get('probe')) document.dispatchEvent(new CustomEvent('voxtype-probe'));
      document.dispatchEvent(new CustomEvent('voxtype-fixture', {
        detail: JSON.stringify({ done: true, scenario, steps }),
      }));
    }, 500 + timeline.length * STEP_MS + 2000);
  }

  // Start once the content script is listening, so no step is missed.
  let started = false;
  const start = () => { if (!started) { started = true; run(); } };
  document.addEventListener('voxtype-ready', start);
  setTimeout(start, 5000);
})();
