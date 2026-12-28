// Detector unit cases. Each builds a DOM snapshot and checks detect().
(() => {
  const { detect, cleanName, hasGreen, splitRowLabel, ACTIVITY_SLOTS } = globalThis.VoxtypeSpeakerDetect;
  const stage = document.getElementById('stage');
  const results = [];

  function eq(a, b) {
    return JSON.stringify(a) === JSON.stringify(b);
  }

  function check(name, fn) {
    const problems = [];
    const expect = (what, got, want) => { if (!eq(got, want)) problems.push(`${what}: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`); };
    try {
      fn(expect);
    } catch (e) {
      problems.push(`threw: ${e && e.stack || e}`);
    }
    stage.replaceChildren();
    results.push({ name, ok: !problems.length, problems });
  }

  // ------------------------------------------------------------ Zoom DOM

  const zAvatar = (name, footer = name) => `<div class="video-avatar__avatar"><canvas></canvas>
    <img class="video-avatar__avatar-img" alt="${name}">
    <div class="video-avatar__avatar-footer"><span role="none">${footer}</span></div></div>`;
  const zGallery = (people, lit = [], extraClass = '') => `<div id="wc-container-left"><div class="gallery-video-container__wrap">${
    people.map(p => `<div class="tile gallery-video-container__video-frame${lit.includes(p) ? ' gallery-video-container__video-frame--active' : ''} ${extraClass}">${zAvatar(p)}</div>`).join('')
  }</div></div>`;
  const zSpeaker = (main, people, lit, marker = '') => `<div id="wc-container-left">${marker}
    <div class="speaker-active-container__wrap"><div class="tile big speaker-active-container__video-frame">${zAvatar(main)}</div></div>
    <div class="speaker-bar-container__wrap">${people.map(p => `<div class="tile small speaker-bar-container__video-frame${p === lit ? ' speaker-bar-container__video-frame--active' : ''}">${zAvatar(p)}</div>`).join('')}</div></div>`;
  const zRoster = (rows) => `<div id="wc-container-right"><ul id="participants-ul" role="list" aria-label="Participants list">${
    rows.map(([label, speaking]) => `<li class="participants-li" role="listitem" aria-label="${label},computer audio unmuted,video off">
      <span class="participants-item__display-name">${label.replace(/ \(.*\)$/, '')}</span>${speaking ? '<span class="participants-icon__voip-speaking-icon"></span>' : '<svg></svg>'}</li>`).join('')
  }</ul></div>`;

  check('zoom gallery: the lit tile', (expect) => {
    stage.innerHTML = zGallery(['Pete', 'Ana', 'Ben'], ['Ana']);
    const r = detect([document], 'zoom');
    expect('active', r.active, ['Ana']);
    expect('layer', r.layer, 'class');
    expect('view', r.view, 'gallery');
    expect('roster', r.roster, ['Ana', 'Ben', 'Pete']);
    expect('flags', [r.pinned, r.share, r.suspect], [false, false, false]);
    expect('hit recorded', !!r.hits['class:.gallery-video-container__video-frame--active'], true);
    expect('matched', r.matched, ['class:.gallery-video-container__video-frame--active']);
  });

  check('zoom gallery: nobody lit keeps the class layer deciding', (expect) => {
    stage.innerHTML = zGallery(['Pete', 'Ana', 'Ben'], []);
    const r = detect([document], 'zoom');
    expect('active', r.active, []);
    expect('layer', r.layer, 'class');
    expect('matched', r.matched, []);
  });

  check('zoom gallery: every tile lit is a broken selector, not a conversation', (expect) => {
    stage.innerHTML = zGallery(['Pete', 'Ana', 'Ben'], ['Pete', 'Ana', 'Ben']);
    const r = detect([document], 'zoom');
    expect('active', r.active, []);
    expect('suspect', r.suspect, true);
    expect('confidence', r.confidence, 0);
    expect('matched names the misfiring selector', r.matched, ['class:.gallery-video-container__video-frame--active']);
  });

  check('zoom gallery: two of five lit is allowed (crosstalk)', (expect) => {
    stage.innerHTML = zGallery(['Pete', 'Ana', 'Ben', 'Cleo', 'Dev'], ['Ana', 'Ben']);
    const r = detect([document], 'zoom');
    expect('active', r.active, ['Ana', 'Ben']);
    expect('suspect', r.suspect, false);
  });

  check('zoom speaker view: the big frame names the speaker', (expect) => {
    stage.innerHTML = zSpeaker('Ana', ['Pete', 'Ana', 'Ben'], 'Ana');
    const r = detect([document], 'zoom');
    expect('active', r.active, ['Ana']);
    expect('view', r.view, 'speaker');
    expect('layer', r.layer, 'class');
    expect('structure agrees', r.layers.structure, ['Ana']);
  });

  check('zoom pinned: the pinned big frame is ignored, the lit strip tile counts', (expect) => {
    stage.innerHTML = zSpeaker('Ana', ['Pete', 'Ana', 'Ben'], 'Ben', '<div class="video-avatar__pinned-icon"></div>');
    const r = detect([document], 'zoom');
    expect('active', r.active, ['Ben']);
    expect('pinned', r.pinned, true);
    expect('matched', r.matched, ['class:.speaker-bar-container__video-frame--active']);
    expect('no structure layer', r.layers.structure, undefined);
    expect('confidence lowered', r.confidence < 0.75, true);
  });

  check('zoom share: the main frame is ignored while a screen is shared', (expect) => {
    stage.innerHTML = zSpeaker('Ana', ['Pete', 'Ana', 'Ben'], 'Ben',
      '<div id="sharee-container" class="sharee-container" style="width:640px;height:360px"><canvas></canvas></div>');
    const r = detect([document], 'zoom');
    expect('active', r.active, ['Ben']);
    expect('share', r.share, true);
  });

  check('zoom share with the speaker bar: the lit bar tile follows the voice', (expect) => {
    stage.innerHTML = zSpeaker('Ana', ['Pete', 'Ana', 'Ben'], 'Ben',
      '<div id="sharee-container" class="sharee-container" style="width:640px;height:360px"><canvas></canvas></div>');
    const r = detect([document], 'zoom');
    expect('layer', r.layer, 'class');
    expect('strip agrees', r.layers.strip, ['Ben']);
    expect('follows', r.follows, true);
  });

  check('zoom pinned: follows only from a voice-following layer', (expect) => {
    stage.innerHTML = zSpeaker('Ana', ['Pete', 'Ana', 'Ben'], 'Ben', '<div class="video-avatar__pinned-icon"></div>');
    expect('pinned follows', detect([document], 'zoom').follows, true);
    stage.innerHTML = zGallery(['Pete', 'Ana', 'Ben'], ['Ana']);
    expect('no pin, no follows', detect([document], 'zoom').follows, false);
  });

  // A share layout whose thumbnails sit in a container the class layer does
  // not know, next to a single big frame. Before the strip layer, the big
  // frame made the class layer present and empty, so nobody was named for
  // the whole share (the 2026-11-21 call).
  const zShareStrip = (people, lit, { green = [], main = 'Ana', cls = 'share-strip-container__video-frame', mark = `${cls}--active` } = {}) =>
    `<div id="wc-container-left">
      <div id="sharee-container" class="sharee-container" style="width:640px;height:360px"><canvas></canvas></div>
      ${main ? `<div class="single-main-container__video-frame tile">${zAvatar(main)}</div>` : ''}
      <div class="share-strip-container__wrap">${people.map(p => `<div class="tile small ${cls}${lit.includes(p) ? ` ${mark}` : ''}${green.includes(p) ? ' green' : ''}">${zAvatar(p)}</div>`).join('')}</div></div>`;

  check('zoom share strip: an explicit speaking modifier names the speaker', (expect) => {
    stage.innerHTML = zShareStrip(['Pete', 'Ana', 'Ben', 'Cleo'], ['Ben']);
    const r = detect([document], 'zoom');
    expect('share', r.share, true);
    expect('no class layer', r.layers.class, undefined);
    expect('layer', r.layer, 'strip');
    expect('active', r.active, ['Ben']);
    expect('follows', r.follows, true);
    expect('matched', r.matched, ['strip:[class*="video-frame--active"]']);
    expect('confidence: strip, less the disagreeing border and the share', r.confidence, 0.35);
    expect('roster has the strip', r.roster, ['Ana', 'Ben', 'Cleo', 'Pete']);
  });

  check('zoom share strip: the big frame is never a strip tile', (expect) => {
    stage.innerHTML = zShareStrip(['Pete', 'Ana', 'Ben'], ['Pete'], { main: 'Ana' })
      .replace('single-main-container__video-frame tile', 'single-main-container__video-frame tile share-strip-container__video-frame--active green');
    const r = detect([document], 'zoom');
    expect('active', r.active, ['Pete']);
  });

  check('zoom share strip: nobody lit names nobody', (expect) => {
    stage.innerHTML = zShareStrip(['Pete', 'Ana', 'Ben'], []);
    const r = detect([document], 'zoom');
    expect('layer', r.layer, 'strip');
    expect('active', r.active, []);
    expect('matched', r.matched, []);
  });

  check('zoom share strip: a green border alone names, but does not follow', (expect) => {
    stage.innerHTML = zShareStrip(['Pete', 'Ana', 'Ben'], [], { green: ['Ana'], cls: 'x9strip__video-frame' });
    const r = detect([document], 'zoom');
    expect('layer', r.layer, 'strip');
    expect('active', r.active, ['Ana']);
    expect('follows', r.follows, false);
    expect('matched', r.matched, ['strip:green-edge']);
    expect('confidence', r.confidence, 0.45);
  });

  check('zoom share strip: the modifier on an empty overlay counts', (expect) => {
    stage.innerHTML = zShareStrip(['Pete', 'Ana', 'Ben'], [], { cls: 'x9strip__video-frame' })
      .replace(/(<div class="tile small x9strip__video-frame">)(<div class="video-avatar__avatar"><canvas><\/canvas>\s*<img class="video-avatar__avatar-img" alt="Ben">)/,
        '$1<div class="x9strip__overlay is-speaking"></div>$2');
    const r = detect([document], 'zoom');
    expect('active', r.active, ['Ben']);
    expect('follows', r.follows, true);
  });

  check('zoom share strip: every thumbnail lit is a broken selector', (expect) => {
    stage.innerHTML = zShareStrip(['Pete', 'Ana', 'Ben'], ['Pete', 'Ana', 'Ben']);
    const r = detect([document], 'zoom');
    expect('active', r.active, []);
    expect('suspect', r.suspect, true);
    expect('follows', r.follows, false);
  });

  check('zoom share strip: one thumbnail is not a strip', (expect) => {
    stage.innerHTML = zShareStrip(['Ben'], ['Ben']);
    const r = detect([document], 'zoom');
    expect('no strip layer', r.layers.strip, undefined);
    expect('active', r.active, []);
  });

  check('zoom: no strip layer without a share or pin', (expect) => {
    stage.innerHTML = zShareStrip(['Pete', 'Ana', 'Ben'], ['Ana']).replace(/<div id="sharee-container"[^]*?<\/div>/, '');
    const r = detect([document], 'zoom');
    expect('share', r.share, false);
    expect('no strip layer', r.layers.strip, undefined);
  });

  check('meet: presenting keeps a speaking class following the voice', (expect) => {
    stage.innerHTML = `<div class="tile big" data-participant-id="spaces/x/devices/9"><span class="notranslate">Ana (Presentation)</span></div>`
      + ['Pete', 'Ana', 'Ben'].map((n, i) => `<div class="tile small" data-participant-id="spaces/x/devices/${i + 1}"><img alt=""><span class="notranslate">${n}</span><div class="${n === 'Ben' ? 'Oaajhc' : ''}"></div></div>`).join('');
    const r = detect([document], 'meet', { activity: new Map() });
    expect('share', r.share, true);
    expect('active', r.active, ['Ben']);
    expect('follows', r.follows, true);
  });

  check('zoom: a "Spotlight" menu item outside the video area is not a spotlight', (expect) => {
    stage.innerHTML = zSpeaker('Ana', ['Pete', 'Ana', 'Ben'], 'Ana') +
      '<div class="footer-menu"><div class="menu-item spotlight-video-menu">Spotlight for everyone</div></div>';
    const r = detect([document], 'zoom');
    expect('pinned', r.pinned, false);
    expect('active', r.active, ['Ana']);
  });

  check('zoom roster pane decides even with nobody speaking', (expect) => {
    stage.innerHTML = zGallery(['Pete', 'Ana', 'Ben'], ['Ana']) + zRoster([['Pete (Host, me)', false], ['Ana', false], ['Ben', false]]);
    const r = detect([document], 'zoom');
    expect('layer', r.layer, 'roster');
    expect('active', r.active, []);
    expect('self', r.self, 'Pete');
    expect('disagreement lowers confidence', r.agree, false);
  });

  check('zoom roster pane speaking icon', (expect) => {
    stage.innerHTML = zGallery(['Pete', 'Ana', 'Ben'], ['Ben']) + zRoster([['Pete (Host, me)', false], ['Ana', false], ['Ben', true]]);
    const r = detect([document], 'zoom');
    expect('active', r.active, ['Ben']);
    expect('agree', r.agree, true);
    expect('confidence', r.confidence, 0.95);
    expect('matched', r.matched, ['roster:.participants-icon__voip-speaking-icon']);
  });

  check('zoom tile footer with "(me)" marks the user', (expect) => {
    stage.innerHTML = zGallery(['Ana', 'Ben'], []).replace('</div></div>', '</div></div>') +
      `<div class="tile gallery-video-container__video-frame">${zAvatar('Pete', 'Pete (me)')}</div>`;
    const r = detect([document], 'zoom');
    expect('self', r.self, 'Pete');
    expect('roster', r.roster, ['Ana', 'Ben', 'Pete']);
  });

  check('zoom renamed classes: the green border still finds the speaker', (expect) => {
    stage.innerHTML = ['Pete', 'Ana', 'Ben'].map(p => `<div class="tile x7f${p === 'Ana' ? ' green' : ''}"><canvas></canvas><div class="label">${p}</div></div>`).join('');
    const r = detect([document], 'zoom');
    expect('layer', r.layer, 'visual');
    expect('active', r.active, ['Ana']);
    expect('matched', r.matched, ['visual:green-edge']);
    expect('confidence', r.confidence, 0.5);
  });

  check('zoom empty page', (expect) => {
    stage.innerHTML = '<div>Joining...</div>';
    const r = detect([document], 'zoom');
    expect('state', [r.active, r.roster, r.view, r.layer, r.confidence], [[], [], 'unknown', null, 0]);
  });

  // ------------------------------------------------------------ Meet DOM

  const mTile = (p, { big, small, cls = '', label } = {}) => {
    const id = `spaces/x/devices/${p.id}`;
    const size = big ? ' big' : (small ? ' small' : '');
    return `<div class="tile${size}" data-participant-id="${id}" data-requested-participant-id="${id}">
      <div class="inner" data-participant-id="${id}" style="position:absolute;inset:0">
        <img alt="">
        <div class="label"><span class="notranslate">${label || (p.self ? 'You' : p.name)}</span></div>
        <div class="meter ${cls}"></div>
        ${p.self ? `<div data-self-name="${p.name}"></div>` : ''}
      </div></div>`;
  };
  const PEOPLE = [{ id: 1, name: 'Pete', self: true }, { id: 2, name: 'Ana' }, { id: 3, name: 'Ben' }];
  const mGrid = (opts = {}) => PEOPLE.map(p => mTile(p, typeof opts === 'function' ? opts(p) : opts)).join('');
  const act = (pairs) => new Map(pairs.map(([id, n]) => [`spaces/x/devices/${id}`, n]));

  check('meet: tiles, names and self from data-self-name', (expect) => {
    stage.innerHTML = mGrid();
    const r = detect([document], 'meet', { activity: new Map() });
    expect('roster', r.roster, ['Ana', 'Ben', 'Pete']);
    expect('self', r.self, 'Pete');
    expect('view', r.view, 'gallery');
    expect('layer', r.layer, 'activity');
    expect('active', r.active, []);
  });

  check('meet: a known speaking class names the speaker', (expect) => {
    stage.innerHTML = mGrid(p => ({ cls: p.name === 'Ana' ? 'Oaajhc' : '' }));
    const r = detect([document], 'meet', { activity: new Map() });
    expect('layer', r.layer, 'class');
    expect('active', r.active, ['Ana']);
    expect('matched', r.matched, ['class:.Oaajhc']);
  });

  check('meet: rotated speaking classes fall through to activity', (expect) => {
    stage.innerHTML = mGrid(p => ({ cls: p.name === 'Ana' ? 'Zz9q1' : '' }));
    const r = detect([document], 'meet', { activity: act([[2, 9], [3, 1]]) });
    expect('layer', r.layer, 'activity');
    expect('active', r.active, ['Ana']);
    expect('matched', r.matched, ['activity:meter-rate']);
  });

  check('meet: a meter just under the threshold is not speech', (expect) => {
    stage.innerHTML = mGrid();
    const r = detect([document], 'meet', { activity: act([[2, ACTIVITY_SLOTS - 1]]) });
    expect('active', r.active, []);
  });

  check('meet: every meter busy is a broken signal', (expect) => {
    stage.innerHTML = mGrid();
    const r = detect([document], 'meet', { activity: act([[1, 10], [2, 10], [3, 10]]) });
    expect('active', r.active, []);
    expect('suspect', r.suspect, true);
  });

  check('meet: a speaking class on every tile is a broken signal', (expect) => {
    stage.innerHTML = mGrid({ cls: 'Oaajhc' });
    const r = detect([document], 'meet', { activity: new Map() });
    expect('active', r.active, []);
    expect('suspect', r.suspect, true);
  });

  check('meet: a large spotlight tile is never taken for the speaker', (expect) => {
    stage.innerHTML = mGrid(p => (p.name === 'Ana' ? { big: true } : { small: true }));
    const r = detect([document], 'meet', { activity: new Map() });
    expect('view', r.view, 'speaker');
    expect('active', r.active, []);
    expect('no structure layer', r.layers.structure, undefined);
  });

  check('meet: a presentation tile is a screen, not a person', (expect) => {
    stage.innerHTML = mTile({ id: 9, name: 'Ana' }, { big: true, label: 'Ana (Presentation)' }) + mGrid({ small: true });
    const r = detect([document], 'meet', { activity: act([[3, 9]]) });
    expect('share', r.share, true);
    expect('roster', r.roster, ['Ana', 'Ben', 'Pete']);
    expect('active', r.active, ['Ben']);
  });

  check('meet: participants panel adds absent people and "(You)" marks the user', (expect) => {
    stage.innerHTML = mGrid().replace(/<div data-self-name="Pete"><\/div>/, '') +
      `<div role="list" aria-label="Participants">
        <div role="listitem" aria-label="Pete (You)"><span>Pete (You)</span></div>
        <div role="listitem" aria-label="Cleo"><span>Cleo</span></div></div>`;
    const r = detect([document], 'meet', { activity: new Map() });
    expect('roster', r.roster, ['Ana', 'Ben', 'Cleo', 'Pete']);
    expect('self', r.self, 'Pete');
  });

  check('meet: no call on the page', (expect) => {
    stage.innerHTML = '<div>Ready to join?</div>';
    const r = detect([document], 'meet', { activity: new Map() });
    expect('state', [r.active, r.roster, r.view, r.layer, r.confidence], [[], [], 'unknown', null, 0]);
  });

  check('probe: lit and unlit tile styles for re-tuning the green border', (expect) => {
    stage.innerHTML = zGallery(['Pete', 'Ana', 'Ben'], ['Ana']).replace('tile gallery-video-container__video-frame gallery-video-container__video-frame--active', 'tile gallery-video-container__video-frame gallery-video-container__video-frame--active green');
    const p = globalThis.VoxtypeSpeakerDetect.probe([document], 'zoom', {});
    expect('states', p.tileStyles.map(t => t.state), ['lit', 'unlit']);
    expect('lit shadow is green', hasGreen(p.tileStyles[0].tile.self.shadow), true);
    expect('unlit shadow is not', hasGreen(p.tileStyles[1].tile.self.shadow), false);
  });

  check('probe: a share lists the strip thumbnails and the big frame', (expect) => {
    stage.innerHTML = zShareStrip(['Pete', 'Ana', 'Ben'], ['Ben']);
    const p = globalThis.VoxtypeSpeakerDetect.probe([document], 'zoom', {});
    expect('states', p.tileStyles.map(t => t.state), ['strip-unlit', 'strip-unlit', 'strip', 'main']);
    expect('strip classes recorded', p.tileStyles[2].tile.cls.includes('share-strip-container__video-frame--active'), true);
  });

  // ------------------------------------------------------------ helpers

  check('cleanName', (expect) => {
    const cases = {
      'Ana': 'Ana', '  Ana   Smith ': 'Ana Smith', 'Pete (Host, me)': 'Pete', 'Pete (me)': 'Pete',
      'Pete (You)': 'Pete', 'Ana (Co-host)': 'Ana', 'Ana (Guest)': 'Ana', 'Ana (Presentation)': null,
      "Ben's screen": null, 'You': null, 'Muted': null, '12': null, '': null,
      'Zoë Ñúñez': 'Zoë Ñúñez', ['x'.repeat(65)]: null,
    };
    for (const [raw, want] of Object.entries(cases)) expect(`cleanName(${JSON.stringify(raw)})`, cleanName(raw), want);
  });

  check('hasGreen', (expect) => {
    expect('zoom green', hasGreen('rgb(35, 217, 89) 0px 0px 0px 3px inset'), true);
    expect('blue', hasGreen('rgb(26, 115, 232)'), false);
    expect('white', hasGreen('rgb(255, 255, 255)'), false);
    expect('transparent green', hasGreen('rgba(35, 217, 89, 0.2)'), false);
  });

  check('splitRowLabel', (expect) => {
    expect('roles', splitRowLabel('Stan (Host, me),computer audio muted,video off'), 'Stan (Host, me)');
    expect('plain', splitRowLabel('Ana'), 'Ana');
  });

  const failed = results.filter(r => !r.ok);
  document.getElementById('result').textContent = JSON.stringify({ passed: results.length - failed.length, failed: failed.length, results });
})();
