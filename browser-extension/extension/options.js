const MEET = { origins: ['https://meet.google.com/*'] };

async function refresh() {
  const status = await chrome.runtime.sendMessage({ cmd: 'status' }).catch(() => null);
  document.getElementById('status').textContent = !status ? 'unknown'
    : status.connected ? 'connected' : `not connected (${status.lastError || 'not started yet'})`;
  const on = await chrome.permissions.contains(MEET);
  document.getElementById('meet').textContent = on ? 'on' : 'off';
  document.getElementById('meet-toggle').textContent = on ? 'Turn off' : 'Turn on';
}

document.getElementById('meet-toggle').addEventListener('click', async () => {
  if (await chrome.permissions.contains(MEET)) await chrome.permissions.remove(MEET);
  else await chrome.permissions.request(MEET);
  document.getElementById('verbose').addEventListener('click', () => {
  chrome.runtime.sendMessage({ cmd: 'verbose' });
});
refresh();
});
document.getElementById('probe').addEventListener('click', () => {
  chrome.runtime.sendMessage({ cmd: 'probe' });
});
document.getElementById('verbose').addEventListener('click', () => {
  chrome.runtime.sendMessage({ cmd: 'verbose' });
});
refresh();
