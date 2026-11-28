// Selector ladders for the meeting web clients, most stable layer first.
//
// Every entry names the layer it belongs to and where it was learned, so a
// selector that stops matching can be traced and replaced. Sources:
//   live    Pete's two-hour Zoom web call, 2026-11-20 (heartbeat counts)
//   vexa    Vexa-ai/vexa zoom-capture and gmeet-capture (Apache-2.0)
//   lma     aws-samples/amazon-transcribe-live-meeting-assistant, the
//           browser extension's Zoom provider (MIT-0)
//   scribe  xav-ie/scribe extension speaker detectors (MIT)
//   vibe    wanderingstan/vibeconf-app Zoom selectors (MIT), live recon of
//           app.zoom.us 2026-07 to 2026-10
//   attn    noah-duncan/attendee (ELv2; read for facts only, no code taken)
//   guess   not seen in any source; a probe for a hook the client may have
//           or add. Guesses only ever make the detector more careful (a
//           pin or share marker) or match nothing.
//
// Nothing here is code from those projects: these are the DOM facts they
// recorded, written out as data.

(() => {
  // Shared hypothetical semantic hooks. None has been seen in either client
  // yet; they cost nothing while absent and would beat every class name if
  // a client added them.
  const ARIA_SPEAKING = [
    { sel: '[aria-label*="is speaking" i]:not(button)', src: 'guess' },
    { sel: '[aria-label*="is talking" i]:not(button)', src: 'guess' },
    { sel: '[aria-label*="active speaker" i]:not(button)', src: 'guess' },
  ];
  const DATA_SPEAKING = [
    { sel: '[data-active-speaker="true"]', src: 'guess' },
    { sel: '[data-speaking="true"]', src: 'guess' },
    { sel: '[data-is-speaking="true"]', src: 'guess' },
  ];

  const ZOOM = {
    // Participants pane (only while it is open; the list is virtualized, so
    // it holds the visible rows only).
    rosterLists: [
      { sel: '#participants-ul', src: 'vibe' },
      { sel: '[role="list"][aria-label="Participants list" i]', src: 'vibe' },
      { sel: '[aria-label^="participants list" i]', src: 'guess' },
    ],
    rosterRows: '[role="listitem"], .participants-li',
    rosterRowName: '.participants-item__display-name',
    // Zoom swaps the row's mic icon for this element while the person talks.
    rosterSpeaking: [
      { sel: '.participants-icon__voip-speaking-icon', src: 'vibe' },
    ],

    ariaSpeaking: ARIA_SPEAKING,
    dataSpeaking: DATA_SPEAKING,

    // Layer: class. `marks: 'lit'` frames carry an explicit active modifier;
    // `marks: 'main'` frames are the big tile of speaker view, which follows
    // the speaker only while nothing is pinned, spotlit or shared.
    activeFrames: [
      { sel: '.speaker-active-container__video-frame', view: 'speaker', marks: 'main', src: 'lma,scribe,vexa(old),live' },
      { sel: '[class*="single-"][class*="-container__video-frame"]', view: 'speaker', marks: 'main', src: 'vexa' },
      { sel: '.speaker-bar-container__video-frame--active', view: 'speaker', marks: 'lit', src: 'lma,scribe,vexa' },
      { sel: '.gallery-video-container__video-frame--active', view: 'gallery', marks: 'lit', src: 'lma,scribe,live' },
    ],
    galleryFrames: '[class*="gallery-video-container__video-frame"]',
    speakerFrames: '.speaker-active-container__video-frame, [class*="single-"][class*="-container__video-frame"]',
    // Frame families that carry an explicit `--active` modifier. While a
    // pin or share holds the big frame, the class layer only counts as
    // present when one of these is on screen: a big frame alone says
    // nothing about who talks.
    litFrames: '[class*="gallery-video-container__video-frame"], [class*="speaker-bar-container__video-frame"]',

    // Layer: strip. While a share or pin holds the main area, the
    // thumbnails beside it still follow the voice. Zoom names its video
    // frames `<container>__video-frame` in every layout, so any such frame
    // outside the shared screen and the big frame is a strip tile, whatever
    // its container is called.
    stripFrames: '[class*="video-frame"]',
    // Explicit speaking modifiers on a strip tile (or an empty overlay in
    // it). The first is Zoom's own BEM modifier, generalised from the
    // gallery and speaker-bar frames to any container; the rest are probes.
    stripActive: [
      { sel: '[class*="video-frame--active"]', src: 'lma,scribe,live (gallery and speaker-bar), generalised' },
      { sel: '[class*="active-speaker" i]', src: 'guess' },
      { sel: '[class*="--speaking" i], [class*="is-speaking" i]', src: 'guess' },
    ],
    // Tile and the name inside it.
    tiles: '.video-avatar__avatar, [class*="video-frame"]',
    tileNames: [
      { sel: '.video-avatar__avatar-footer span[role="none"]', src: 'lma,scribe' },
      { sel: '.video-avatar__avatar-footer', src: 'vexa,vibe' },
      { sel: '.video-avatar__avatar-name', src: 'lma,scribe' },
    ],
    tileImgAlt: { sel: 'img.video-avatar__avatar-img[alt]', src: 'lma,scribe' },

    // A pinned or spotlit tile keeps the big frame while others talk.
    pinMarkers: [
      { sel: '[class*="spotlight" i]', src: 'guess' },
      { sel: '[class*="pinned" i], [class*="pin-icon" i]', src: 'guess' },
      { sel: '[aria-label*="spotlight" i]:not(button):not([role="menuitem"])', src: 'guess' },
      { sel: '[aria-label*="pinned" i]:not(button):not([role="menuitem"])', src: 'guess' },
    ],
    // Somebody's screen share fills the main area; the strip of thumbnails
    // is all that still follows the speaker.
    shareMarkers: [
      { sel: '#sharee-container, [class*="sharee-container"]', src: 'guess (Zoom web SDK naming)' },
      { sel: '[class*="share-layout" i], [class*="sharing-layout" i]', src: 'guess' },
      { sel: '[aria-label*="\'s screen" i]:not(button), [aria-label*="is sharing" i]:not(button)', src: 'guess' },
    ],
    // Where pin and share markers count: the meeting's video area, not the
    // menus and toolbars, which name "Spotlight" and "Share" all the time.
    videoArea: '#wc-container-left, .meeting-client-inner, [class*="video-layout" i], [class*="gallery-video-container"], [class*="speaker-active-container"], [class*="speaker-bar-container"]',
    // The shared screen itself: never a strip tile.
    shareArea: '#sharee-container, [class*="sharee-container"]',
    // Same-origin iframe that holds the meeting in the PWA shell.
    shellIframe: '#webclient',
  };

  const MEET = {
    // One element per participant tile. Some builds nest a second element
    // with the same id inside the tile; the outermost one is the tile.
    tiles: '[data-participant-id], [data-requested-participant-id]',
    tileId: ['data-participant-id', 'data-requested-participant-id'],
    // The user's own tile holds an element carrying their display name.
    selfMarker: '[data-self-name]',
    tileNames: [
      { sel: '[data-self-name]', attr: 'data-self-name', src: 'vexa' },
      { sel: 'span.notranslate', src: 'vexa,scribe' },
      { sel: '[data-tooltip][jsname] span', src: 'guess' },
    ],
    // Participants side panel.
    rosterLists: [
      { sel: '[role="list"][aria-label="Participants" i]', src: 'attn' },
      { sel: '[role="list"][aria-label*="participants" i]', src: 'guess' },
    ],
    rosterRows: '[role="listitem"]',

    ariaSpeaking: ARIA_SPEAKING,
    dataSpeaking: DATA_SPEAKING,

    // Layer: class. Obfuscated classes Google puts on a tile's speaking
    // indicator; rotated every few months, so stale ones match nothing.
    speakingClasses: [
      { cls: 'Oaajhc', src: 'vexa' },
      { cls: 'HX2H7', src: 'vexa' },
      { cls: 'wEsLMd', src: 'vexa' },
      { cls: 'OgVli', src: 'vexa' },
    ],

    // Layer: activity. While someone talks, the audio meter inside their
    // tile changes its classes about 7 times a second, and under once a
    // second when idle (scribe). content.js counts those mutations per tile.

    // Presentation tiles and their labels.
    presenting: [
      { sel: '[aria-label*="presenting" i]:not(button)', src: 'guess' },
      { sel: '[aria-label*="presentation" i]:not(button)', src: 'guess' },
    ],
    // A pinned tile has an "Unpin" control on it.
    pinMarkers: [
      { sel: '[aria-label^="unpin" i]', src: 'guess' },
    ],
    captionsRegion: 'div[role="region"][aria-label*="captions" i]',
  };

  globalThis.VoxtypeSelectors = { ZOOM, MEET };
})();
