// Forwards events from the content scripts to the native host, which is
// voxtype itself (`voxtype meeting speaker-host`). Nothing goes anywhere
// else: the extension makes no network requests of its own.

const HOST = 'io.voxtype.meeting_speaker';
const QUEUE_MAX = 1000;
const MEETING_URLS = ['https://app.zoom.us/*', 'https://meet.google.com/*'];

let port = null;
let ready = false;
let queue = [];
let retryMs = 1000;
let retryTimer = null;
let lastError = null;

function connect() {
  retryTimer = null;
  ready = false;
  try {
    port = chrome.runtime.connectNative(HOST);
  } catch (e) {
    lastError = String(e);
    port = null;
    retry();
    return;
  }
  port.onMessage.addListener((msg) => {
    if (msg && msg.ready) {
      ready = true;
      retryMs = 1000;
      lastError = null;
      flush();
    } else if (msg && msg.cmd === 'probe') {
      toMeetingTabs('probe');
    }
  });
  port.onDisconnect.addListener(() => {
    lastError = chrome.runtime.lastError ? chrome.runtime.lastError.message : 'host exited';
    port = null;
    ready = false;
    retry();
  });
}

function retry() {
  if (retryTimer) return;
  retryTimer = setTimeout(connect, retryMs);
  retryMs = Math.min(retryMs * 2, 60_000);
}

function flush() {
  while (port && ready && queue.length) {
    const ev = queue.shift();
    try {
      port.postMessage(ev);
    } catch (e) {
      queue.unshift(ev);
      break;
    }
  }
}

function send(ev) {
  queue.push(ev);
  if (queue.length > QUEUE_MAX) queue.shift();
  if (!port && !retryTimer) connect();
  flush();
}

chrome.runtime.onMessage.addListener((msg, sender, reply) => {
  if (sender.id !== chrome.runtime.id || !msg) return;
  if (msg.cmd === 'status') {
    if (!port && !retryTimer) connect();
    // Give a fresh connection a moment to say it is ready.
    setTimeout(() => reply({
      connected: !!port && ready, lastError, queued: queue.length, id: chrome.runtime.id,
    }), 300);
    return true;
  }
  if (msg.cmd === 'probe' || msg.cmd === 'verbose') {
    toMeetingTabs(msg.cmd);
    return;
  }
  if (!msg.kind || !sender.tab) return;
  send({ ...msg, tab: sender.tab.id, frame: sender.frameId });
});

// Every meeting tab, not just the active one: the options page, where the
// probe button is, is the active tab when it is pressed, and a web-app
// window may not pass shortcuts on.
async function toMeetingTabs(cmd) {
  const tabs = await chrome.tabs.query({ url: MEETING_URLS });
  for (const tab of tabs) {
    chrome.tabs.sendMessage(tab.id, { cmd }).catch(() => {});
  }
}

chrome.commands.onCommand.addListener((command) => {
  if (command === 'probe' || command === 'verbose') toMeetingTabs(command);
});

chrome.runtime.onInstalled.addListener(() => {
  send({ kind: 'hello', source: 'extension', t: Date.now(), version: chrome.runtime.getManifest().version });
});

// The toolbar button opens the status page.
chrome.action.onClicked.addListener(() => chrome.runtime.openOptionsPage());
