// Selector ladders for the meeting web clients, most stable layer first.
//
// Every entry names the layer it belongs to and where it was learned, so a
// selector that stops matching can be traced and replaced. Sources:
//   vexa    Vexa-ai/vexa core/meetings/modules/zoom-capture/src/zoom-speakers.ts
//           and gmeet-capture (Apache-2.0), live-verified 2026
//   lma     aws-samples/amazon-transcribe-live-meeting-assistant
//           lma-browser-extension-stack/.../providers/zoom.js (MIT-0)
//   scribe  xav-ie/scribe extension/src/speaker/zoom.ts, meet.ts (MIT)
//   vibe    wanderingstan/vibeconf-app packages/calls/providers/zoom-selectors.js
//           (MIT), live recon of app.zoom.us 2026-07 to 2026-10
//   attn    noah-duncan/attendee google_meet_chromedriver_payload.js (ELv2;
//           read for facts only, no code taken)
//   guess   not seen in any source; a probe for a hook Zoom may add, cheap
//           to keep because it only matches if present
//
// Nothing here is code from those projects: these are the DOM facts they
// recorded, written out as data.

(() => {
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

    // Layer: aria. Hypothetical semantic hooks; none seen in Zoom so far.
    ariaSpeaking: [
      { sel: '[aria-label*="is speaking" i]:not(button)', src: 'guess' },
      { sel: '[aria-label*="is talking" i]:not(button)', src: 'guess' },
      { sel: '[aria-label*="active speaker" i]:not(button)', src: 'guess' },
    ],

    // Layer: data attributes. Hypothetical as well.
    dataSpeaking: [
      { sel: '[data-active-speaker="true"]', src: 'guess' },
      { sel: '[data-speaking="true"]', src: 'guess' },
      { sel: '[data-is-speaking="true"]', src: 'guess' },
    ],

    // Layer: class. The frame that marks the active speaker, per view.
    activeFrames: [
      { sel: '.speaker-active-container__video-frame', view: 'speaker', src: 'lma,scribe,vexa(old)' },
      { sel: '[class*="single-"][class*="-container__video-frame"]', view: 'speaker', src: 'vexa' },
      { sel: '.speaker-bar-container__video-frame--active', view: 'speaker', src: 'lma,scribe,vexa' },
      { sel: '.gallery-video-container__video-frame--active', view: 'gallery', src: 'lma,scribe' },
    ],
    galleryFrames: '[class*="gallery-video-container__video-frame"]',
    speakerFrames: '.speaker-active-container__video-frame, [class*="single-"][class*="-container__video-frame"]',
    // Tile and the name inside it.
    tiles: '.video-avatar__avatar, [class*="video-frame"]',
    tileNames: [
      { sel: '.video-avatar__avatar-footer span[role="none"]', src: 'lma,scribe' },
      { sel: '.video-avatar__avatar-footer', src: 'vexa,vibe' },
      { sel: '.video-avatar__avatar-name', src: 'lma,scribe' },
    ],
    tileImgAlt: { sel: 'img.video-avatar__avatar-img[alt]', src: 'lma,scribe' },
    // Same-origin iframe that holds the meeting in the PWA shell.
    shellIframe: '#webclient',
  };

  const MEET = {
    rosterLists: [
      { sel: '[role="list"][aria-label="Participants" i]', src: 'attn' },
    ],
    rosterRows: '[role="listitem"]',
    tiles: '[data-participant-id]',
    selfMarker: '[data-self-name]',
    tileNames: [
      { sel: '[data-self-name]', attr: 'data-self-name', src: 'vexa' },
      { sel: 'span.notranslate', src: 'vexa,scribe' },
    ],
    // Obfuscated classes Google rotates every few months.
    speakingClasses: ['Oaajhc', 'HX2H7', 'wEsLMd', 'OgVli'],
    captionsRegion: 'div[role="region"][tabindex="0"]',
  };

  globalThis.VoxtypeSelectors = { ZOOM, MEET };
})();
