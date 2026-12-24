// Reads the meeting client's DOM: who is lit as speaking, who is present,
// which view is showing. No side effects; content.js decides when to call
// it and what to send.
//
// Layers for the active speaker. The first layer that is *present* (its
// structure exists in the page, whether or not anyone is lit) answers; the
// others only raise or lower the confidence by agreeing or not.
//
// Zoom:  roster, aria, data, class, strip, structure, visual
// Meet:  roster, aria, data, class, activity
//
//   roster     participants pane rows with the client's speaking icon
//   aria       aria-label that says someone is speaking (not seen yet)
//   data       data-* attribute that says so (not seen yet)
//   class      the client's own classes for the lit tile
//   strip      (Zoom, only under a share or pin) the thumbnails beside the
//              shared screen or pinned frame: a speaking modifier on one of
//              them, else its green border
//   structure  speaker view by geometry: one tile far larger than the rest
//   activity   (Meet) a tile whose audio meter keeps changing
//   visual     (Zoom) a tile drawn with a green border, whatever its classes
//
// The rule everything here follows: a detector that is unsure, or that
// looks broken, reports nobody. The daemon names a speaker only from
// sustained agreement between the voices and these events, so a missing
// event costs a name, and a wrong one could name the wrong person.
//
// Under a share or pin, an event that names someone carries `follows` when
// the deciding layer still tracks the voice there (a speaking icon or an explicit speaking
// class, not a frame that holds one person or a border colour). The daemon
// names single lines only from such events while a share or pin is on.

(() => {
  const { ZOOM, MEET } = globalThis.VoxtypeSelectors;

  const BASE_CONFIDENCE = {
    roster: 0.85, aria: 0.9, data: 0.9, class: 0.75, strip: 0.7, structure: 0.6, activity: 0.55, visual: 0.5,
  };
  const ORDER = {
    zoom: ['roster', 'aria', 'data', 'class', 'strip', 'structure', 'visual'],
    meet: ['roster', 'aria', 'data', 'class', 'activity'],
  };
  // How much a pinned, spotlit or shared layout lowers trust in every layer.
  const STICKY_PENALTY = 0.15;
  // A strip answer found by the green border alone: as trusted as the
  // visual layer, whose test it is.
  const STRIP_GREEN_CONFIDENCE = 0.5;
  // Layers that follow the voice even while a share or pin holds the main
  // area (see `follows` above). Zoom's strip qualifies only when an explicit
  // speaking class lit it.
  const FOLLOWS = {
    zoom: new Set(['roster', 'class', 'strip']),
    meet: new Set(['class', 'activity']),
  };
  // A Meet tile counts as talking when its meter changed in at least this
  // many of the last fifteen 100 ms slots (about 7 a second while talking,
  // under 1 when idle). A one-off re-render fills one or two slots.
  const ACTIVITY_SLOTS = 5;

  // Labels that sit where a name would but are not people.
  const JUNK = /('s screen|screen share|sharing|presenting|presentation|^you are|^muted$|^unmuted$|^pinned$|^spotlight|^recording|^\d+$|^me$|^you$)/i;
  const ME = /\((?:[^)]*,\s*)?(?:me|you)\)/i;
  const ROLE_SUFFIX = /\s*\((?:host|co-host|me|you|guest|host, me|co-host, me|[^)]*\b(?:me|you))\)\s*$/i;

  function collapse(s) {
    return String(s || '').replace(/\s+/g, ' ').trim();
  }

  function cleanName(raw) {
    let t = collapse(raw);
    if (/\(presentation\)\s*$/i.test(t)) return null;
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

  function hit(hits, key) {
    hits[key] = (hits[key] || 0) + 1;
  }

  // Which selector lit which layer's names, for the event's `matched` field.
  function because(why, layer, key) {
    (why[layer] = why[layer] || new Set()).add(`${layer}:${key}`);
  }

  // ------------------------------------------------------------ names

  // The one short text leaf inside `el` that looks like a name, preferring a
  // leaf inside a name or footer element; null when there is none and false
  // when there are several (a container of tiles, not a tile).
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
    return found.size ? false : null;
  }

  // Name and whether the tile marks it as the user ("Pete (me)").
  function zoomTileName(tile) {
    for (const { sel } of ZOOM.tileNames) {
      const el = tile.matches(sel) ? tile : tile.querySelector(sel);
      if (!el) continue;
      const name = cleanName(el.textContent);
      if (name) return { name, me: ME.test(el.textContent) };
    }
    const img = tile.querySelector(ZOOM.tileImgAlt.sel);
    const alt = img && cleanName(img.alt);
    if (alt) return { name: alt, me: ME.test(img.alt) };
    const leaf = nameLeaf(tile);
    return leaf ? { name: leaf, me: false } : null;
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

  function dominantOf(tiles) {
    const bySize = [...tiles].sort((a, b) => b.area - a.area);
    if (bySize.length >= 2 && bySize[0].area >= 2.5 * bySize[1].area) return bySize[0];
    return null;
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

  function zoomRoster(docs, hits) {
    const lists = [];
    for (const { sel } of ZOOM.rosterLists) {
      const found = each(docs, sel);
      if (found.length) hit(hits, `roster:${sel}`);
      lists.push(...found);
    }
    const rows = [...new Set(lists.flatMap(l => [...l.querySelectorAll(ZOOM.rosterRows)]))];
    const out = { present: rows.length > 0, names: [], speaking: [], self: null, why: new Set() };
    for (const row of rows) {
      const nameEl = row.querySelector(ZOOM.rosterRowName);
      const raw = row.getAttribute('aria-label') ? splitRowLabel(row.getAttribute('aria-label'))
        : (nameEl ? nameEl.textContent : '');
      const name = cleanName(raw) || (nameEl && cleanName(nameEl.textContent));
      if (!name) continue;
      out.names.push(name);
      if (ME.test(raw) || ME.test(nameEl ? nameEl.parentElement.textContent : '')) out.self = name;
      const icon = ZOOM.rosterSpeaking.find(({ sel }) => row.querySelector(sel));
      if (icon) {
        out.speaking.push(name);
        out.why.add(icon.sel);
      }
    }
    return out;
  }

  // Visible elements matching a semantic hook, noting which hook matched.
  function semantic(docs, list, layer, why) {
    const out = [];
    for (const { sel } of list) {
      const found = each(docs, sel).filter(visible);
      if (found.length) because(why, layer, sel);
      out.push(...found);
    }
    return out;
  }

  function nameFromAria(label) {
    const m = /^(.*?)\s+(?:is speaking|is talking|active speaker)/i.exec(label || '');
    return m ? cleanName(m[1]) : null;
  }

  // Visible markers inside the video area only: the toolbar and menus name
  // "Spotlight" and "Share screen" whether or not anything is spotlit.
  function markerIn(docs, markers, area, hits, tag) {
    const areas = area ? each(docs, area) : docs.map(d => d.documentElement);
    for (const { sel } of markers) {
      for (const a of areas) {
        let found;
        try { found = [...a.querySelectorAll(sel)]; } catch (_) { continue; }
        if (a.matches && a.matches(sel)) found.push(a);
        if (found.some(visible)) {
          hit(hits, `${tag}:${sel}`);
          return true;
        }
      }
    }
    return false;
  }

  // Strip tiles: Zoom video frames outside the shared screen and the big
  // frame, innermost per frame, each holding one name.
  function stripTiles(docs) {
    const shared = each(docs, ZOOM.shareArea);
    const frames = each(docs, ZOOM.stripFrames).filter(visible)
      .filter(el => !el.matches(ZOOM.speakerFrames) && !el.closest(ZOOM.speakerFrames))
      .filter(el => !shared.some(s => s.contains(el) || el.contains(s)));
    const inner = frames.filter(el => !frames.some(o => o !== el && el.contains(o)));
    const tiles = [];
    for (const el of inner) {
      const n = zoomTileName(el);
      if (n && nameLeaf(el) !== false) tiles.push({ el, name: n.name });
    }
    return tiles;
  }

  // The speaking modifier that lights a strip tile: on the tile, on an
  // ancestor that holds no other tile, or on an empty overlay inside it.
  function stripMark(tile, tiles) {
    for (const { sel } of ZOOM.stripActive) {
      if (tile.el.matches(sel)) return sel;
      for (let a = tile.el.parentElement, up = 0; a && up < 2; a = a.parentElement, up++) {
        if (tiles.some(o => o !== tile && a.contains(o.el))) break;
        if (a.matches(sel)) return sel;
      }
      for (const c of tile.el.querySelectorAll(sel)) {
        if (!c.textContent.trim()) return sel;
      }
    }
    return null;
  }

  // The strip layer: present under a share or pin when at least two named
  // thumbnails are on screen. `explicit` is false when any lit name was
  // found by its green border alone.
  function zoomStrip(docs, hits, why) {
    const tiles = stripTiles(docs);
    if (tiles.length < 2) return null;
    const names = [];
    let explicit = true;
    for (const t of tiles) {
      const sel = stripMark(t, tiles);
      if (sel) {
        hit(hits, `strip:${sel}`);
        because(why, 'strip', sel);
        names.push(t.name);
      } else if (tileIsGreen(t.el)) {
        hit(hits, 'strip:green-edge');
        because(why, 'strip', 'green-edge');
        names.push(t.name);
        explicit = false;
      }
    }
    return { names, explicit, tiles };
  }

  function zoomLayers(docs, hits, why) {
    const layers = {};
    const roster = zoomRoster(docs, hits);
    if (roster.present) layers.roster = roster.speaking;
    for (const sel of roster.why) because(why, 'roster', sel);

    const pinned = markerIn(docs, ZOOM.pinMarkers, ZOOM.videoArea, hits, 'pin');
    const share = markerIn(docs, ZOOM.shareMarkers, ZOOM.videoArea, hits, 'share');
    const sticky = pinned || share;

    const aria = semantic(docs, ZOOM.ariaSpeaking, 'aria', why);
    if (aria.length) layers.aria = aria.map(el => nameFromAria(el.getAttribute('aria-label')) || zoomTileName(el)?.name).filter(Boolean);

    const data = semantic(docs, ZOOM.dataSpeaking, 'data', why);
    if (data.length) layers.data = data.map(el => zoomTileName(el)?.name).filter(Boolean);

    const gallery = each(docs, ZOOM.galleryFrames).filter(visible);
    const speaker = each(docs, ZOOM.speakerFrames).filter(visible);
    // Under a pin or share the big frame is skipped below, so it cannot make
    // the class layer present: an empty answer from it would hide the strip.
    const classFrames = sticky ? each(docs, ZOOM.litFrames).filter(visible).length : gallery.length + speaker.length;
    if (classFrames) {
      const lit = [];
      for (const { sel, marks } of ZOOM.activeFrames) {
        // The big frame shows whoever is pinned, spotlit or sharing, not
        // whoever talks: only explicit "--active" frames count then.
        if (sticky && marks === 'main') continue;
        const found = each(docs, sel).filter(visible);
        if (found.length) hit(hits, `class:${sel}`);
        if (found.some(el => zoomTileName(el))) because(why, 'class', sel);
        lit.push(...found);
      }
      layers.class = lit.map(el => zoomTileName(el)?.name).filter(Boolean);
    }

    let stripExplicit = false;
    let strip = null;
    if (sticky) {
      strip = zoomStrip(docs, hits, why);
      if (strip) {
        layers.strip = strip.names;
        stripExplicit = strip.explicit;
      }
    }

    const sTiles = structuralTiles(docs);
    const dominant = dominantOf(sTiles);
    if (dominant && !sticky) {
      layers.structure = [dominant.name];
      because(why, 'structure', 'dominant-tile');
    }

    if (sTiles.length >= 2) {
      layers.visual = sTiles.filter(t => tileIsGreen(t.el)).map(t => t.name);
      if (layers.visual.length) because(why, 'visual', 'green-edge');
    }

    let view = 'unknown';
    if (gallery.length >= 2) view = 'gallery';
    else if (speaker.length || dominant) view = 'speaker';
    else if (sTiles.length >= 2) view = 'gallery';

    let self = roster.self;
    const tileNames = [];
    for (const el of each(docs, ZOOM.tiles).filter(visible)) {
      const n = zoomTileName(el);
      if (!n) continue;
      tileNames.push(n.name);
      if (n.me && !self) self = n.name;
    }
    tileNames.push(...sTiles.map(t => t.name));
    if (strip) tileNames.push(...strip.tiles.map(t => t.name));
    const tiles = Math.max(gallery.length + speaker.length, sTiles.length, strip ? strip.tiles.length : 0);
    return { layers, view, roster: [...roster.names, ...tileNames], self, tiles, pinned, share, stripExplicit };
  }

  // ------------------------------------------------------------ Meet

  function meetTileId(tile) {
    for (const a of MEET.tileId) {
      const v = tile.getAttribute(a);
      if (v) return v;
    }
    return null;
  }

  // Outermost visible element per participant id.
  function meetTiles(docs) {
    const all = each(docs, MEET.tiles).filter(visible);
    const byId = new Map();
    for (const el of all) {
      const id = meetTileId(el);
      if (!id) continue;
      const have = byId.get(id);
      if (!have || el.contains(have)) byId.set(id, el);
    }
    return [...byId.entries()].map(([id, el]) => ({ id, el }));
  }

  function meetTileName(tile) {
    for (const { sel, attr } of MEET.tileNames) {
      const els = tile.matches(sel) ? [tile] : [...tile.querySelectorAll(sel)];
      for (const el of els) {
        const raw = attr ? el.getAttribute(attr) : el.textContent;
        const name = cleanName(raw);
        if (name) return { name, raw: String(raw) };
      }
    }
    const leaf = nameLeaf(tile);
    return leaf ? { name: leaf, raw: leaf } : null;
  }

  function meetLayers(docs, ctx, hits, why) {
    const layers = {};
    const tiles = meetTiles(docs);
    let self = null;
    const names = [];
    const named = [];
    let presenting = false;
    for (const t of tiles) {
      const r = t.el.getBoundingClientRect();
      const n = meetTileName(t.el);
      // A presentation tile ("Ana (Presentation)") is a screen, not a voice.
      const label = collapse(t.el.textContent);
      if (/\(presentation\)/i.test(label)) presenting = true;
      if (!n) continue;
      names.push(n.name);
      named.push({ ...t, name: n.name, area: r.width * r.height });
      const selfEl = t.el.matches(MEET.selfMarker) ? t.el : t.el.querySelector(MEET.selfMarker);
      if (selfEl) {
        self = cleanName(selfEl.getAttribute('data-self-name')) || n.name;
        hit(hits, 'self:data-self-name');
      }
    }

    const lists = [];
    for (const { sel } of MEET.rosterLists) {
      const found = each(docs, sel);
      if (found.length) hit(hits, `roster:${sel}`);
      lists.push(...found);
    }
    for (const row of new Set(lists.flatMap(l => [...l.querySelectorAll(MEET.rosterRows)]))) {
      const raw = row.getAttribute('aria-label') || '';
      const name = cleanName(raw) || (nameLeaf(row) || null);
      if (!name) continue;
      names.push(name);
      if (ME.test(raw) || ME.test(row.textContent)) self = self || name;
    }

    if (markerIn(docs, MEET.presenting, MEET.tiles, hits, 'share')) presenting = true;
    const pinned = markerIn(docs, MEET.pinMarkers, MEET.tiles, hits, 'pin');

    const aria = semantic(docs, MEET.ariaSpeaking, 'aria', why);
    if (aria.length) {
      layers.aria = aria.map(el => nameFromAria(el.getAttribute('aria-label'))
        || named.find(t => t.el.contains(el) || el.contains(t.el))?.name).filter(Boolean);
    }
    const data = semantic(docs, MEET.dataSpeaking, 'data', why);
    if (data.length) {
      layers.data = data.map(el => named.find(t => t.el.contains(el) || el.contains(t.el))?.name).filter(Boolean);
    }

    // The obfuscated speaking classes: present only while at least one of
    // them exists in a tile, so a rotated set falls through to activity
    // instead of reporting silence forever.
    const marked = [];
    let classPresent = false;
    for (const { cls } of MEET.speakingClasses) {
      for (const t of named) {
        if (t.el.classList.contains(cls) || t.el.querySelector('.' + cls)) {
          classPresent = true;
          hit(hits, `class:.${cls}`);
          because(why, 'class', '.' + cls);
          marked.push(t.name);
        }
      }
    }
    if (classPresent) layers.class = marked;

    if (ctx && ctx.activity && named.length >= 2) {
      layers.activity = named.filter(t => (ctx.activity.get(t.id) || 0) >= ACTIVITY_SLOTS).map(t => t.name);
      if (layers.activity.length) because(why, 'activity', 'meter-rate');
    }

    // Spotlight and sidebar layouts show one tile large. In Meet that is
    // also the layout of every two-person call (the other person, always),
    // so geometry only picks the view, never a speaker.
    const dominant = dominantOf(named);
    const view = dominant ? 'speaker' : (named.length >= 2 ? 'gallery' : 'unknown');
    return { layers, view, roster: names, self, tiles: tiles.length, pinned, share: presenting };
  }

  // ------------------------------------------------------------ entry

  function sameSet(a, b) {
    return a.length === b.length && a.every(x => b.includes(x));
  }

  // ctx: { activity: Map<participant id, busy 100 ms slots> } for Meet.
  function detect(docs, platform, ctx) {
    const hits = {};
    const why = {};
    const r = platform === 'meet' ? meetLayers(docs, ctx, hits, why) : zoomLayers(docs, hits, why);
    const roster = [...new Set(r.roster)].sort();
    const order = ORDER[platform === 'meet' ? 'meet' : 'zoom'];
    const present = order.filter(l => r.layers[l] !== undefined);
    const layer = present[0] || null;
    let active = layer ? [...new Set(r.layers[layer])].sort() : [];
    let confidence = layer ? BASE_CONFIDENCE[layer] : 0;
    if (layer === 'strip' && !r.stripExplicit) confidence = STRIP_GREEN_CONFIDENCE;
    let agree = null;
    const others = present.slice(1).filter(l => r.layers[l].length || active.length);
    if (layer && others.length) {
      agree = others.some(l => sameSet([...new Set(r.layers[l])], active));
      confidence += agree ? 0.1 : -0.2;
    }
    if (r.pinned || r.share) confidence -= STICKY_PENALTY;
    // Most of the room lit at once is a selector that now matches every
    // tile, not a three-way conversation. Report nobody.
    let suspect = false;
    if (active.length >= 3 && active.length * 2 > Math.max(roster.length, r.tiles)) {
      suspect = true;
      active = [];
      confidence = 0;
    }
    confidence = !layer || suspect ? 0 : Math.max(0.1, Math.min(0.95, confidence));
    const sticky = !!(r.pinned || r.share);
    const follows = sticky && active.length > 0 && FOLLOWS[platform === 'meet' ? 'meet' : 'zoom'].has(layer)
      && (layer !== 'strip' || r.stripExplicit);
    return {
      active,
      roster,
      view: r.view,
      self: r.self,
      layer,
      agree,
      confidence: Math.round(confidence * 100) / 100,
      layers: Object.fromEntries(Object.entries(r.layers).map(([k, v]) => [k, [...new Set(v)].sort()])),
      pinned: !!r.pinned,
      share: !!r.share,
      follows,
      suspect,
      // The selectors behind the deciding layer's answer (diagnostic).
      matched: layer && (active.length || suspect) ? [...(why[layer] || [])].sort() : [],
      hits,
    };
  }

  // ------------------------------------------------------------ probe

  // A map of the page for re-tuning selectors after a client changes its
  // DOM. It stays on this machine like every other event.
  const HINT = /video|avatar|speak|active|participant|name|tile|gallery|talk|audio|footer|frame|single|bar|pin|spotlight|share|present/i;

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
        if (t && t.length <= 40 && [...el.classList].some(c => /name|footer|notranslate/i.test(c))) {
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

  // How a tile is drawn: what the visual layer would have to recognise.
  function edgeStyle(el) {
    const view = el.ownerDocument.defaultView;
    const one = (pseudo) => {
      const s = view.getComputedStyle(el, pseudo);
      return { border: `${s.borderTopWidth} ${s.borderTopStyle} ${s.borderTopColor}`,
        outline: `${s.outlineWidth} ${s.outlineStyle} ${s.outlineColor}`, shadow: s.boxShadow,
        content: pseudo ? s.content : undefined };
    };
    return { tag: el.tagName.toLowerCase(), cls: [...el.classList].join(' ').slice(0, 160),
      self: one(null), before: one('::before'), after: one('::after') };
  }

  // The lit tile next to an unlit one, with their parents and empty
  // overlay children, so the green-border heuristic can be checked against
  // what the client really draws.
  //
  // During a share or pin the strip's thumbnails are listed too (`strip`
  // when this detector lights one, `strip-unlit` otherwise), with the big
  // frame (`main`), so a probe taken while someone talks shows which class
  // or border Zoom uses for the strip's speaker.
  function tileStyles(docs, platform) {
    if (platform === 'meet') return [];
    const lit = ZOOM.activeFrames.filter(f => f.marks === 'lit')
      .flatMap(({ sel }) => each(docs, sel)).filter(visible).slice(0, 2);
    const unlit = each(docs, ZOOM.galleryFrames).filter(visible).filter(el => !lit.includes(el)).slice(0, 1);
    const entries = [...lit.map(el => ['lit', el]), ...unlit.map(el => ['unlit', el])];
    const sticky = markerIn(docs, ZOOM.pinMarkers, ZOOM.videoArea, {}, 'pin')
      || markerIn(docs, ZOOM.shareMarkers, ZOOM.videoArea, {}, 'share');
    if (sticky) {
      const tiles = stripTiles(docs);
      for (const t of tiles.slice(0, 6)) {
        if (!entries.some(([, el]) => el === t.el)) {
          entries.push([stripMark(t, tiles) || tileIsGreen(t.el) ? 'strip' : 'strip-unlit', t.el]);
        }
      }
      for (const el of each(docs, ZOOM.speakerFrames).filter(visible).slice(0, 1)) entries.push(['main', el]);
    }
    return entries.map(([state, el]) => ({
      state,
      tile: edgeStyle(el),
      parent: el.parentElement ? edgeStyle(el.parentElement) : null,
      overlays: [...el.children].filter(c => !c.textContent.trim()).slice(0, 4).map(edgeStyle),
    }));
  }

  function probe(docs, platform, ctx) {
    return {
      documents: docs.map((d, i) => probeDocument(d, i === 0 ? 'page' : 'pip')),
      tileStyles: tileStyles(docs, platform),
      detected: detect(docs, platform, ctx),
      frames: [...document.querySelectorAll('iframe')].map(f => ({ id: f.id, path: (f.src || '').replace(/^https?:\/\/[^/]+/, '').slice(0, 60) })),
    };
  }

  globalThis.VoxtypeSpeakerDetect = { detect, probe, cleanName, hasGreen, splitRowLabel, ACTIVITY_SLOTS };
})();
