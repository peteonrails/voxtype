// Drives zoom.html through a scenario: tiles light up, people join and
// leave, the view changes. Each step is recorded with the time of the DOM
// change so the test can compare it with the event timestamps.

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

  function renderSpeaker(activeName) {
    const main = el('div', 'speaker-active-container__wrap', {}, [
      el('div', 'speaker-active-container__video-frame', {}, [avatar(activeName)]),
    ]);
    const bar = el('div', 'speaker-bar-container__wrap', {}, people.map(p => {
      const cls = 'speaker-bar-container__video-frame' +
        (p.name === activeName ? ' speaker-bar-container__video-frame--active' : '');
      return el('div', cls, { 'data-fixture-name': p.name }, [avatar(p.name)]);
    }));
    left.replaceChildren(main, bar);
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
    if (view === 'speaker') {
      renderSpeaker(name);
    } else {
      for (const f of left.querySelectorAll('[data-fixture-name]')) {
        f.classList.toggle(C.active, f.dataset.fixtureName === name);
      }
    }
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
  };

  people = [{ name: 'Pete', self: true }, { name: 'Ana' }, { name: 'Ben' }];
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
    }, 500 + timeline.length * STEP_MS + 500);
  }

  // Start once the content script is listening, so no step is missed.
  let started = false;
  const start = () => { if (!started) { started = true; run(); } };
  document.addEventListener('voxtype-ready', start);
  setTimeout(start, 5000);
})();
