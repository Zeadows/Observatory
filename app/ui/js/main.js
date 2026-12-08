// Entry point: starts the shell, then each page. Pages talk to the Rust core only through
// `window.__TAURI__` commands and events allowed in capabilities/default.json.

import { startShell, registerPage, addActions } from './shell.js';
import { startMonitor } from './pages/monitor.js';
import { renderRoadmap } from './pages/roadmap.js';

const tauri = window.__TAURI__;

function showError(message) {
  const banner = document.querySelector('#error');
  banner.textContent = message;
  banner.hidden = false;
}

async function start() {
  renderRoadmap();
  startShell();
  if (!tauri?.core) {
    showError('Observatory core is not connected. Open this page through the Observatory app.');
    return;
  }
  const monitor = await startMonitor(tauri, { onError: showError });
  registerPage('monitor', monitor);
  addActions(monitor.actions);
}

start().catch((err) => showError(`Startup failed: ${err}`));
