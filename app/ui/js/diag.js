// Catches the page's own errors (window.onerror and unhandled promise rejections) and sends
// them to the local log through the `log_ui_error` command, which rate limits and caps them.
// `caught` keeps the same texts for the app's self-test. Imported first by main.js so that it
// is listening before any page code runs. Nothing here ever throws.

const MAX_CHARS = 500;

/** Every error caught so far, as text. */
export const caught = [];

function text(value) {
  const s = typeof value === 'string' ? value : String(value?.stack ?? value?.message ?? value);
  return s.length > MAX_CHARS ? `${s.slice(0, MAX_CHARS)}…` : s;
}

function record(message) {
  caught.push(message);
  try {
    const invoke = window.__TAURI__?.core?.invoke;
    if (invoke) invoke('log_ui_error', { message }).catch(() => {});
  } catch { /* logging must never cause another error */ }
}

window.addEventListener('error', (event) => {
  // A failed <img> or <script> load fires 'error' on the element, not here (it does not bubble).
  const where = event.filename ? ` (${event.filename.split('/').slice(-2).join('/')}:${event.lineno}:${event.colno})` : '';
  record(text(event.error ?? event.message) + where);
});

window.addEventListener('unhandledrejection', (event) => {
  record(`Unhandled rejection: ${text(event.reason)}`);
});
