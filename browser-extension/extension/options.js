async function refresh() {
  const status = await chrome.runtime.sendMessage({ cmd: 'status' }).catch(() => null);
  const el = document.getElementById('status');
  if (!status) {
    el.textContent = 'unknown';
  } else if (status.connected) {
    el.textContent = 'connected';
  } else {
    el.textContent = `not connected (${status.lastError || 'not started yet'})`;
    document.getElementById('setup').hidden = false;
  }
  document.getElementById('id').textContent = chrome.runtime.id;
}

document.getElementById('probe').addEventListener('click', () => {
  chrome.runtime.sendMessage({ cmd: 'probe' });
});
document.getElementById('verbose').addEventListener('click', () => {
  chrome.runtime.sendMessage({ cmd: 'verbose' });
});
refresh();
