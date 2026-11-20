// Forwards events from the content scripts to the native host, which
// writes them where Voxtype reads them. Nothing goes anywhere else.

const HOST = 'io.voxtype.meeting_speaker';
const QUEUE_MAX = 1000;
const MEET = 'https://meet.google.com/*';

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
      requestProbe();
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
    setTimeout(() => reply({ connected: !!port && ready, lastError, queued: queue.length }), 300);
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
  const tabs = await chrome.tabs.query({ url: ['https://app.zoom.us/*', MEET] });
  for (const tab of tabs) {
    chrome.tabs.sendMessage(tab.id, { cmd }).catch(() => {});
  }
}

const requestProbe = () => toMeetingTabs('probe');

chrome.commands.onCommand.addListener((command) => {
  if (command === 'probe') requestProbe();
  if (command === 'verbose') toMeetingTabs('verbose');
});

// Google Meet is opt-in: its content script is registered only after the
// user grants the meet.google.com permission from the options page.
async function syncMeet() {
  const granted = await chrome.permissions.contains({ origins: [MEET] });
  const registered = await chrome.scripting.getRegisteredContentScripts({ ids: ['meet'] });
  if (granted && !registered.length) {
    await chrome.scripting.registerContentScripts([{
      id: 'meet', matches: [MEET], runAt: 'document_idle', allFrames: false,
      js: ['content/selectors.js', 'content/detector.js', 'content/content.js'],
    }]);
  } else if (!granted && registered.length) {
    await chrome.scripting.unregisterContentScripts({ ids: ['meet'] });
  }
}

chrome.runtime.onInstalled.addListener(() => {
  syncMeet();
  send({ kind: 'hello', source: 'extension', t: Date.now(), version: chrome.runtime.getManifest().version });
});
chrome.runtime.onStartup.addListener(syncMeet);
chrome.permissions.onAdded.addListener(syncMeet);
chrome.permissions.onRemoved.addListener(syncMeet);
