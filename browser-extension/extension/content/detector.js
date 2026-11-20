// Reads the meeting client's DOM: who is lit as speaking, who is present,
// which view is showing. No side effects; content.js decides when to call
// it and what to send.
//
// Layers for the active speaker, most stable first. The first layer that is
// *present* (its structure exists in the page, whether or not anyone is lit)
// answers; the others only raise or lower the confidence by agreeing or not.
//
//   roster     participants pane rows (role/aria-label) with Zoom's speaking icon
//   aria       aria-label that says someone is speaking (none seen yet in Zoom)
//   data       data-* attribute that says so (none seen yet in Zoom)
//   structure  speaker view found by geometry: one tile far larger than the rest
//   class      Zoom's BEM classes for the active frame, per view
//   visual     a tile drawn with a green border, whatever its classes

(() => {
  const { ZOOM, MEET } = globalThis.VoxtypeSelectors;

  const BASE_CONFIDENCE = {
    roster: 0.85, aria: 0.9, data: 0.9, structure: 0.6, class: 0.75, visual: 0.5,
  };
  // Labels that sit where a name would but are not people.
  const JUNK = /('s screen|screen share|sharing|^you are|^muted$|^unmuted$|^pinned$|^spotlight|^recording|^\d+$|^me$)/i;
  const ME = /\((?:[^)]*,\s*)?me\)/i;
  const ROLE_SUFFIX = /\s*\((?:host|co-host|me|guest|host, me|co-host, me|[^)]*\bme)\)\s*$/i;

  function collapse(s) {
    return String(s || '').replace(/\s+/g, ' ').trim();
  }

  function cleanName(raw) {
    let t = collapse(raw);
    for (let i = 0; i < 2; i++) t = t.replace(ROLE_SUFFIX, '').trim();
    if (!t || t.length > 64 || JUNK.test(t)) return null;
    return t;
  }

  function each(docs, sel) {
    const out = [];
    for (const d of docs) {
      try { out.push(...d.querySelectorAll(sel)); } catch (_) { /* bad selector in this engine */ }
    }
    return out;
  }

  function visible(el) {
    if (!el || !el.getClientRects || el.getClientRects().length === 0) return false;
    const view = el.ownerDocument.defaultView || globalThis;
    const s = view.getComputedStyle(el);
    return s.display !== 'none' && s.visibility !== 'hidden' && s.opacity !== '0';
  }

  function area(el) {
    const r = el.getBoundingClientRect();
    return r.width * r.height;
  }

  // ------------------------------------------------------------ names

  // The one short text leaf inside `el` that looks like a name, preferring a
  // leaf inside a name or footer element; null when there are several.
  function nameLeaf(el) {
    const doc = el.ownerDocument;
    const walker = doc.createTreeWalker(el, NodeFilter.SHOW_TEXT);
    const found = new Map();
    for (let n = walker.nextNode(); n; n = walker.nextNode()) {
      const parent = n.parentElement;
      if (!parent || parent.closest('button, [role="button"], svg, style, script, [aria-hidden="true"]')) continue;
      const name = cleanName(n.textContent);
      if (!name) continue;
      const hinted = !!parent.closest('[class*="name" i], [class*="footer" i]');
      found.set(name, (found.get(name) || false) || hinted);
    }
    if (found.size === 1) return [...found.keys()][0];
    const hinted = [...found].filter(([, h]) => h).map(([n]) => n);
    if (hinted.length === 1) return hinted[0];
    return found.size ? false : null;  // false: several names, a container of tiles
  }

  function zoomTileName(tile) {
    for (const { sel } of ZOOM.tileNames) {
      const el = tile.matches(sel) ? tile : tile.querySelector(sel);
      const name = el && cleanName(el.textContent);
      if (name) return name;
    }
    const img = tile.querySelector(ZOOM.tileImgAlt.sel);
    return (img && cleanName(img.alt)) || nameLeaf(tile) || null;
  }

  // Tiles found without class names: a media element (video, canvas, avatar
  // image, Zoom's <video-player>) inside a box of tile size that holds one
  // name.
  function structuralTiles(docs) {
    const tiles = new Map();
    for (const media of each(docs, 'video, canvas, img, video-player')) {
      let el = media.parentElement;
      for (let up = 0; up < 7 && el && el.tagName !== 'BODY'; up++, el = el.parentElement) {
        const r = el.getBoundingClientRect();
        if (r.width < 80 || r.height < 45) continue;
        const name = nameLeaf(el);
        if (name === null) continue;  // no name yet: the footer may be a sibling higher up
        if (name && visible(el)) tiles.set(el, { el, name, area: r.width * r.height });
        break;
      }
    }
    // Keep the innermost box per name.
    const list = [...tiles.values()];
    return list.filter(t => !list.some(o => o !== t && o.name === t.name && t.el.contains(o.el)));
  }

  // ------------------------------------------------------------ green border

  const RGB = /rgba?\((\d+),\s*(\d+),\s*(\d+)(?:,\s*([\d.]+))?\)/g;

  function hasGreen(text) {
    for (const m of String(text).matchAll(RGB)) {
      const [r, g, b, a] = [+m[1], +m[2], +m[3], m[4] === undefined ? 1 : +m[4]];
      if (a > 0.5 && g >= 120 && g >= 1.4 * r && g >= 1.25 * b) return true;
    }
    return false;
  }

  function greenEdge(el) {
    const view = el.ownerDocument.defaultView;
    for (const pseudo of [null, '::after', '::before']) {
      const s = view.getComputedStyle(el, pseudo);
      if (pseudo && (s.content === 'none' || s.content === 'normal')) continue;
      const border = parseFloat(s.borderTopWidth) > 0 && s.borderTopStyle !== 'none' && hasGreen(s.borderTopColor);
      const outline = parseFloat(s.outlineWidth) > 0 && s.outlineStyle !== 'none' && hasGreen(s.outlineColor);
      const shadow = s.boxShadow !== 'none' && hasGreen(s.boxShadow);
      if (border || outline || shadow) return true;
    }
    return false;
  }

  function tileIsGreen(tile) {
    if (greenEdge(tile)) return true;
    if (tile.parentElement && greenEdge(tile.parentElement)) return true;
    for (const child of tile.children) {
      if (!child.textContent.trim() && greenEdge(child)) return true;
    }
    return false;
  }

  // ------------------------------------------------------------ Zoom

  function splitRowLabel(label) {
    // "Stan (Host, me),computer audio muted,video off": the name runs to the
    // first comma outside parentheses.
    let depth = 0;
    for (let i = 0; i < label.length; i++) {
      const c = label[i];
      if (c === '(') depth++;
      else if (c === ')') depth = Math.max(0, depth - 1);
      else if (c === ',' && depth === 0) return label.slice(0, i);
    }
    return label;
  }

  function zoomRoster(docs) {
    const lists = ZOOM.rosterLists.flatMap(({ sel }) => each(docs, sel));
    const rows = [...new Set(lists.flatMap(l => [...l.querySelectorAll(ZOOM.rosterRows)]))];
    const out = { present: rows.length > 0, names: [], speaking: [], self: null };
    for (const row of rows) {
      const nameEl = row.querySelector(ZOOM.rosterRowName);
      const raw = row.getAttribute('aria-label') ? splitRowLabel(row.getAttribute('aria-label'))
        : (nameEl ? nameEl.textContent : '');
      const name = cleanName(raw) || (nameEl && cleanName(nameEl.textContent));
      if (!name) continue;
      out.names.push(name);
      if (ME.test(raw) || ME.test(nameEl ? nameEl.parentElement.textContent : '')) out.self = name;
      if (ZOOM.rosterSpeaking.some(({ sel }) => row.querySelector(sel))) out.speaking.push(name);
    }
    return out;
  }

  function nameFromAria(label) {
    const m = /^(.*?)\s+(?:is speaking|is talking|active speaker)/i.exec(label || '');
    return m ? cleanName(m[1]) : null;
  }

  function zoomLayers(docs) {
    const layers = {};
    const roster = zoomRoster(docs);
    if (roster.present) layers.roster = roster.speaking;

    const aria = ZOOM.ariaSpeaking.flatMap(({ sel }) => each(docs, sel)).filter(visible);
    if (aria.length) layers.aria = aria.map(el => nameFromAria(el.getAttribute('aria-label')) || zoomTileName(el)).filter(Boolean);

    const data = ZOOM.dataSpeaking.flatMap(({ sel }) => each(docs, sel)).filter(visible);
    if (data.length) layers.data = data.map(zoomTileName).filter(Boolean);

    const sTiles = structuralTiles(docs);
    const bySize = [...sTiles].sort((a, b) => b.area - a.area);
    let dominant = null;
    if (bySize.length >= 2 && bySize[0].area >= 2.5 * bySize[1].area) dominant = bySize[0];
    if (dominant) layers.structure = [dominant.name];

    const gallery = each(docs, ZOOM.galleryFrames).filter(visible);
    const speaker = each(docs, ZOOM.speakerFrames).filter(visible);
    if (gallery.length || speaker.length) {
      const lit = ZOOM.activeFrames.flatMap(({ sel }) => each(docs, sel)).filter(visible);
      layers.class = lit.map(zoomTileName).filter(Boolean);
    }

    if (sTiles.length >= 2) layers.visual = sTiles.filter(t => tileIsGreen(t.el)).map(t => t.name);

    let view = 'unknown';
    if (gallery.length >= 2) view = 'gallery';
    else if (speaker.length || dominant) view = 'speaker';
    else if (sTiles.length >= 2) view = 'gallery';

    const tileNames = [
      ...each(docs, ZOOM.tiles).filter(visible).map(zoomTileName),
      ...sTiles.map(t => t.name),
    ].filter(Boolean);
    return { layers, view, roster: [...roster.names, ...tileNames], self: roster.self };
  }

  // ------------------------------------------------------------ Meet

  function meetLayers(docs) {
    const layers = {};
    const tiles = each(docs, MEET.tiles);
    let self = null;
    const nameOf = (tile) => {
      for (const { sel, attr } of MEET.tileNames) {
        const el = tile.matches(sel) ? tile : tile.querySelector(sel);
        const name = el && cleanName(attr ? el.getAttribute(attr) : el.textContent);
        if (name) return name;
      }
      return null;
    };
    const names = [];
    for (const tile of tiles) {
      const name = nameOf(tile);
      if (!name) continue;
      names.push(name);
      if (tile.matches(MEET.selfMarker) || tile.querySelector(MEET.selfMarker)) self = name;
    }
    const lists = MEET.rosterLists.flatMap(({ sel }) => each(docs, sel));
    for (const row of lists.flatMap(l => [...l.querySelectorAll(MEET.rosterRows)])) {
      const name = cleanName(row.getAttribute('aria-label'));
      if (name) names.push(name);
    }
    if (tiles.length) {
      layers.class = tiles.filter(t => MEET.speakingClasses.some(c => t.classList.contains(c) || t.querySelector('.' + c)))
        .map(nameOf).filter(Boolean);
    }
    return { layers, view: tiles.length >= 2 ? 'gallery' : 'unknown', roster: names, self };
  }

  // ------------------------------------------------------------ entry

  const ORDER = ['roster', 'aria', 'data', 'structure', 'class', 'visual'];

  function sameSet(a, b) {
    return a.length === b.length && a.every(x => b.includes(x));
  }

  function detect(docs, platform) {
    const r = platform === 'meet' ? meetLayers(docs) : zoomLayers(docs);
    const present = ORDER.filter(l => r.layers[l] !== undefined);
    const layer = present[0] || null;
    const active = layer ? [...new Set(r.layers[layer])].sort() : [];
    let confidence = layer ? BASE_CONFIDENCE[layer] : 0;
    let agree = null;
    const others = present.slice(1).filter(l => r.layers[l].length || active.length);
    if (layer && others.length) {
      agree = others.some(l => sameSet([...new Set(r.layers[l])], active));
      confidence = Math.max(0.1, Math.min(0.95, confidence + (agree ? 0.1 : -0.2)));
    }
    return {
      active,
      roster: [...new Set(r.roster)].sort(),
      view: r.view,
      self: r.self,
      layer,
      agree,
      confidence: Math.round(confidence * 100) / 100,
      layers: Object.fromEntries(Object.entries(r.layers).map(([k, v]) => [k, [...new Set(v)].sort()])),
    };
  }

  // ------------------------------------------------------------ probe

  // A map of the page for re-tuning selectors after Zoom changes its DOM.
  // It stays on this machine like every other event.
  const HINT = /video|avatar|speak|active|participant|name|tile|gallery|talk|audio|footer|frame|single|bar/i;

  function probeDocument(doc, where) {
    const classes = new Map(), aria = new Map(), roles = new Map(), data = new Map(), leaves = [];
    for (const el of doc.querySelectorAll('*')) {
      for (const c of el.classList) if (HINT.test(c)) classes.set(c, (classes.get(c) || 0) + 1);
      const label = el.getAttribute('aria-label');
      if (label) aria.set(label.slice(0, 80), (aria.get(label.slice(0, 80)) || 0) + 1);
      const role = el.getAttribute('role');
      if (role) roles.set(role, (roles.get(role) || 0) + 1);
      for (const a of el.getAttributeNames()) if (a.startsWith('data-')) data.set(a, (data.get(a) || 0) + 1);
      if (leaves.length < 40 && el.children.length === 0) {
        const t = collapse(el.textContent);
        if (t && t.length <= 40 && [...el.classList].some(c => /name|footer/i.test(c))) {
          const chain = [];
          for (let p = el, i = 0; p && i < 5; p = p.parentElement, i++) chain.push(`${p.tagName.toLowerCase()}.${[...p.classList].join('.')}`);
          leaves.push({ text: t, chain });
        }
      }
    }
    const top = (m, n) => [...m].sort((a, b) => b[1] - a[1]).slice(0, n);
    return {
      where, elements: doc.querySelectorAll('*').length,
      classes: top(classes, 120), aria: top(aria, 60), roles: top(roles, 30), data: top(data, 40),
      leaves,
      media: ['video', 'canvas', 'img', 'video-player', 'iframe'].map(t => [t, doc.querySelectorAll(t).length]),
    };
  }

  function probe(docs, platform) {
    return {
      documents: docs.map((d, i) => probeDocument(d, i === 0 ? 'page' : 'pip')),
      detected: detect(docs, platform),
      frames: [...document.querySelectorAll('iframe')].map(f => ({ id: f.id, path: (f.src || '').replace(/^https?:\/\/[^/]+/, '').slice(0, 60) })),
    };
  }

  globalThis.VoxtypeSpeakerDetect = { detect, probe, cleanName, hasGreen, splitRowLabel };
})();
