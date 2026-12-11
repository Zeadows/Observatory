// S8a: the model download that is running, shared by the setup and the top bar. Ollama does the
// download (models_pull); this keeps who is downloading what and how far, so closing the setup
// never loses the download: the top bar shows it with Cancel, and opening the setup again shows
// its progress and Cancel too. One download at a time (the core refuses a second). Text nodes
// only.

import { el, setText, setHidden } from '../dom.js';
import { toast } from '../chat/dialog.js';
import { errorText } from '../chat/chatfmt.js';
import { pullProgressText } from './setupfmt.js';

/**
 * The shared download state. `api` has modelsPull and modelsPullCancel. Returns
 * { current, start(name, sizeBytes), cancel(), onChange(fn) }: `current` is null or
 * { name, sizeBytes, view: { text, pct } }; `start` resolves with the core's answer
 * ({ outcome: 'completed' | 'cancelled', name }) or rejects with its error; every change
 * (progress included) calls the onChange listeners, and each end calls the onEnd listeners
 * with (result, error); both return an unsubscribe.
 */
export function createPulls(api) {
  let current = null;
  const listeners = new Set();
  const enders = new Set();
  const emit = () => {
    for (const fn of listeners) fn(current);
  };

  async function start(name, sizeBytes = null, options) {
    if (current) throw new Error(`${current.name} is still downloading. Wait for it or cancel it first.`);
    current = { name, sizeBytes, view: { text: 'Starting the download…', pct: null } };
    emit();
    try {
      const done = await api.modelsPull(name, sizeBytes, (p) => {
        if (!current) return;
        current = { ...current, view: pullProgressText(p) };
        emit();
      }, options);
      if (done?.outcome === 'completed') window.dispatchEvent(new CustomEvent('observatory:models-changed'));
      current = null;
      emit();
      for (const fn of enders) fn(done ?? { name }, null);
      return done;
    } catch (err) {
      current = null;
      emit();
      for (const fn of enders) fn({ name }, err);
      throw err;
    }
  }

  return {
    get current() { return current; },
    start,
    cancel: () => api.modelsPullCancel().catch(() => false),
    onChange(fn) {
      listeners.add(fn);
      return () => listeners.delete(fn);
    },
    onEnd(fn) {
      enders.add(fn);
      return () => enders.delete(fn);
    },
  };
}

/**
 * The small "Downloading …" line in the top bar, beside the Local AI control: the model, how
 * far, and Cancel. Hidden while nothing downloads. Says nothing aloud while it runs (the setup
 * announces progress); its end is told by a toast when the setup is not open to show it.
 */
export function mountPullIndicator(host, pulls, { setupOpen = () => false } = {}) {
  if (!host) return;
  host.classList.add('pull-indicator');
  const text = el('span', 'pull-indicator-text num');
  const bar = el('progress', 'pull-indicator-bar');
  bar.max = 100;
  const cancel = el('button', 'btn btn-small', 'Cancel');
  cancel.type = 'button';
  host.append(text, bar, cancel);
  let name = null;
  cancel.addEventListener('click', async () => {
    cancel.disabled = true;
    await pulls.cancel();
  });
  function draw(cur) {
    if (!cur) {
      setHidden(host, true);
      name = null;
      cancel.disabled = false;
      return;
    }
    name = cur.name;
    setHidden(host, false);
    const pct = cur.view?.pct;
    setText(text, `Downloading ${cur.name}${pct === null || pct === undefined ? '…' : ` · ${pct}%`}`);
    host.title = cur.view?.text ?? '';
    cancel.setAttribute('aria-label', `Cancel the download of ${cur.name}`);
    if (pct === null || pct === undefined) bar.removeAttribute('value');
    else bar.value = pct;
  }
  pulls.onChange(draw);
  pulls.onEnd((result, err) => {
    if (setupOpen()) return;
    const what = result?.name ?? name ?? 'the model';
    if (err) toast(`Download of ${what} stopped: ${errorText(err)}`, { kind: 'error' });
    else if (result?.outcome === 'completed') toast(`${what} is downloaded and ready to chat.`);
    else if (result?.outcome === 'cancelled') toast(`Download of ${what} cancelled.`);
  });
  draw(pulls.current);
}
