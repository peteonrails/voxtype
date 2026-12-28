// Drives meet.html through a scenario. Talking is simulated the way Meet
// shows it: the audio meter inside the speaker's tile changes its classes
// several times a second (and, in the `classes` scenario, carries one of
// the speaking classes the extension knows).

(() => {
  const params = new URLSearchParams(location.search);
  const scenario = params.get('scenario') || 'activity';
  const grid = document.getElementById('grid');
  const panel = document.getElementById('panel');
  const now = () => performance.timeOrigin + performance.now();
  const steps = [];
  const SPEAKING = 'Oaajhc';
  const people = [
    { name: 'Pete', id: 'spaces/fx/devices/1', self: true },
    { name: 'Ana', id: 'spaces/fx/devices/2' },
    { name: 'Ben', id: 'spaces/fx/devices/3' },
  ];
  const talking = new Map();

  function el(tag, cls, attrs = {}, kids = []) {
    const e = document.createElement(tag);
    if (cls) e.className = cls;
    for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
    for (const k of kids) e.append(typeof k === 'string' ? document.createTextNode(k) : k);
    return e;
  }

  function tile(p, { label, big } = {}) {
    const name = el('span', 'notranslate', {}, [label || (p.self ? 'You' : p.name)]);
    const labelBox = el('div', 'fx-label zWGUib', {}, [name]);
    const inner = el('div', 'fx-inner koV58', { 'data-participant-id': p.id }, [
      el('img', 'fx-avatar', { alt: '' }),
      labelBox,
      el('div', 'fx-meter IisKdb', { 'data-fixture-meter': p.name }, [el('div', 'fx-bar')]),
    ]);
    if (p.self) inner.append(el('div', 'fx-self', { 'data-self-name': p.name }));
    return el('div', 'fx-tile oZRSLe' + (big ? ' fx-big' : ''), {
      'data-participant-id': p.id, 'data-requested-participant-id': p.id, 'data-fixture-name': p.name,
    }, [inner]);
  }

  function render(extra = []) {
    grid.replaceChildren(...extra, ...people.map(p => tile(p)));
  }

  function meter(name) {
    return grid.querySelector(`[data-fixture-meter="${name}"]`);
  }

  // Meet's meter changes classes about 7 times a second while someone talks.
  function talk(names) {
    for (const [n, timer] of talking) {
      if (!names.includes(n)) { clearInterval(timer); talking.delete(n); }
    }
    for (const n of names) {
      if (talking.has(n)) continue;
      let up = false;
      talking.set(n, setInterval(() => {
        const m = meter(n);
        if (!m) return;
        up = !up;
        m.classList.toggle('fxA', up);
        m.classList.toggle('fxB', !up);
      }, 120));
    }
  }

  function speakingClass(names) {
    for (const p of people) meter(p.name)?.classList.toggle(SPEAKING, names.includes(p.name));
  }

  function spotlight(bigName) {
    grid.classList.add('spotlight');
    grid.replaceChildren(...people.map(p => tile(p, { big: p.name === bigName })));
  }

  function openPanel() {
    const rows = people.map(p => el('div', 'fx-row', {
      role: 'listitem', 'aria-label': p.self ? `${p.name} (You)` : p.name,
    }, [el('span', 'zWfAib', {}, [p.self ? `${p.name} (You)` : p.name])]));
    rows.push(el('div', 'fx-row', { role: 'listitem', 'aria-label': 'Cleo' }, [el('span', '', {}, ['Cleo'])]));
    panel.replaceChildren(el('div', '', { role: 'list', 'aria-label': 'Participants' }, rows));
  }

  const SCENARIOS = {
    classes: [
      () => speakingClass(['Ana']),
      () => speakingClass(['Ben']),
      () => speakingClass([]),
    ],
    activity: [
      () => talk(['Ana']),
      () => talk(['Ben']),
      () => talk([]),
    ],
    // Selectors or meters that suddenly fire on every tile name nobody.
    broken: [
      () => speakingClass(['Pete', 'Ana', 'Ben']),
      () => { speakingClass([]); talk(['Ana']); },
      () => talk(['Pete', 'Ana', 'Ben']),
      () => talk([]),
    ],
    // Ana's tile is large the whole time; size alone must never name her.
    spotlight: [
      () => spotlight('Ana'),
      () => talk(['Ben']),
      () => talk([]),
    ],
    presenting: [
      () => render([tile({ name: 'Ana', id: 'spaces/fx/devices/2/presentation' }, { label: 'Ana (Presentation)' })]),
      () => talk(['Ben']),
      () => talk([]),
    ],
    panel: [
      () => openPanel(),
      () => talk(['Ana']),
      () => talk([]),
    ],
  };

  render();

  const STEP_MS = Number(params.get('step') || 2500);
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
      talk([]);
      if (params.get('probe')) document.dispatchEvent(new CustomEvent('voxtype-probe'));
      document.dispatchEvent(new CustomEvent('voxtype-fixture', {
        detail: JSON.stringify({ done: true, scenario, steps }),
      }));
    }, 500 + timeline.length * STEP_MS + 2500);
  }

  let started = false;
  const start = () => { if (!started) { started = true; run(); } };
  document.addEventListener('voxtype-ready', start);
  setTimeout(start, 5000);
})();
