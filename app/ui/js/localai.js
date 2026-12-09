// S8a: the Local AI On/Off control's shared state and its button in the top bar. The same
// state shows in Settings › General and in the setup. The core sends every change as the
// `local-ai` event (local_ai/bridge.rs); the page also asks now and then, because Ollama can be
// started or quit outside Observatory.

import { localAiView, localAiAnnouncement } from './setup/setupfmt.js';
import { announce } from './announce.js';
import { toast } from './chat/dialog.js';
import { errorText } from './chat/chatfmt.js';
import { setText, setHidden } from './dom.js';

/** How often the state is asked for while the window is visible (Ollama may change outside). */
export const POLL_MS = 10_000;

/**
 * The shared control. `api` is settingsApi; `listen(event, fn)` is Tauri's event listener.
 * `openSetup(step)` opens the setup (for "not installed").
 */
export function createLocalAi(api, { listen = null, openSetup = () => {} } = {}) {
  const listeners = new Set();
  let status = null;
  let pending = false;

  function apply(next, { quiet = false } = {}) {
    if (!next || typeof next !== 'object') return status;
    const before = status;
    status = next;
    const said = quiet ? null : localAiAnnouncement(next, before);
    // A failure is shown (and so said) as a toast with its reason; other changes are only said.
    if (said && next.state === 'failed' && before?.state !== 'failed') toast(said, { kind: 'error', timeout: 9000 });
    else if (said) announce(said);
    // Models appear or disappear with Ollama: the chat page asks again.
    if ((before?.state === 'on') !== (next.state === 'on') && before) {
      window.dispatchEvent(new CustomEvent('observatory:models-changed'));
    }
    for (const fn of listeners) {
      try { fn(next, before); } catch (err) { console.error(err); }
    }
    return next;
  }

  async function refresh() {
    try {
      return apply(await api.localAiStatus(), { quiet: status === null });
    } catch {
      return status;
    }
  }

  async function run(action) {
    if (pending) return status;
    if (action === 'setup') {
      openSetup('ollama');
      return status;
    }
    pending = true;
    try {
      const got = action === 'stop' ? await api.localAiStop() : await api.localAiStart();
      // Off for an Ollama started outside: it keeps running, and the toast says why and how
      // to quit it (the toast is said aloud, so the change itself stays quiet).
      const outside = action === 'stop' && got?.state === 'on' && Boolean(got.note);
      const next = apply(got, { quiet: outside });
      if (outside) toast(got.note, { timeout: 12000 });
      return next;
    } catch (err) {
      toast(errorText(err), { kind: 'error' });
      return status;
    } finally {
      pending = false;
    }
  }

  listen?.('local-ai', (e) => apply(e?.payload));
  setInterval(() => {
    if (!document.hidden) refresh();
  }, POLL_MS);
  document.addEventListener('visibilitychange', () => {
    if (!document.hidden) refresh();
  });

  return {
    get status() { return status; },
    refresh,
    start: () => run('start'),
    stop: () => run('stop'),
    /** What the button for the current state does. */
    act: () => run(localAiView(status).action),
    /** Calls `fn(status, before)` on every change. Returns an unsubscribe function. */
    onChange(fn) {
      listeners.add(fn);
      return () => listeners.delete(fn);
    },
  };
}

/** The top bar's button: "● Local AI: on". Clicking does what its title says. */
export function mountLocalAiButton(button, localAi) {
  const text = button.querySelector('.local-ai-text');
  function render(s) {
    const v = localAiView(s);
    setHidden(button, !s);
    setText(text, v.label);
    button.dataset.state = s?.state ?? 'off';
    button.dataset.dot = v.dot;
    button.disabled = v.busy;
    button.setAttribute('aria-busy', String(v.busy));
    const name = v.action ? `${v.label}. ${v.actionLabel}` : v.label;
    if (button.getAttribute('aria-label') !== name) button.setAttribute('aria-label', name);
    const title = v.action ? `${v.title}\nClick: ${v.actionLabel.toLowerCase()}.` : v.title;
    if (button.title !== title) button.title = title;
  }
  button.addEventListener('click', () => localAi.act());
  localAi.onChange(render);
  render(localAi.status);
}
