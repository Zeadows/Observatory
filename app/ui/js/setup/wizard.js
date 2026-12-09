// S8a: the setup. A dialog with eight steps (setupfmt.js STEPS); every step has Back, Skip
// step and Next, and the place is saved in settings.json (`setup`), so closing it keeps the app
// usable and opening it again resumes. Each choice it offers is an ordinary setting, saved at
// once, with its default and Reset in Settings. Downloads happen only after the owner presses
// the labelled Download button, and Ollama does them (models_pull). Text nodes only.

import { el, setText, setHidden } from '../dom.js';
import { announce } from '../announce.js';
import { toast } from '../chat/dialog.js';
import { errorText } from '../chat/chatfmt.js';
import { LINKS, libraryPage } from './links.js';
import { CATALOG } from './catalog.js';
import { pullNameFrom } from './modelref.js';
import {
  STEPS, STEP_TITLES, TIER_TITLES, setupOf, visibleSteps, stepFrom, systemRows, pickTiers,
  pullButtonText, pullProgressText, diskProblem, downloadSize,
} from './setupfmt.js';
import { interfaceOf } from '../settings/interfacefmt.js';
import { THEMES, themeOf } from '../settings/prefs.js';

/** How often the Ollama step checks again while it is shown (stops when it closes). */
export const OLLAMA_POLL_MS = 4000;

const CONTEXT_CHOICES = [[0, 'The model’s own setting'], [4096, '4,096 tokens'], [8192, '8,192 tokens'], [16384, '16,384 tokens'], [32768, '32,768 tokens']];
const REMINDERS = [['off', 'Off'], ['weekly', 'Every week'], ['monthly', 'Every month']];
const STATE_WORDS = { ok: 'OK', warn: 'Attention', missing: 'Problem', unknown: 'Checking' };
/** The first message the tour suggests (put in the box, never sent by itself). */
export const FIRST_PROMPT = 'Hi! In three short points, what can you help me with?';

function btn(label, cls = 'btn') {
  const b = el('button', cls, label);
  b.type = 'button';
  return b;
}

function para(text, cls = 'setup-p') {
  return el('p', cls, text);
}

/** A labelled <select>. Returns { el, select }. */
function selectRow(label, help, choices, value, onChange) {
  const wrap = el('label', 'setup-field');
  const head = el('span', 'setup-field-label', label);
  const select = el('select', 'set-select');
  for (const [v, text] of choices) {
    const o = el('option', '', text);
    o.value = String(v);
    select.append(o);
  }
  select.value = String(value);
  select.addEventListener('change', () => onChange(select.value, select));
  wrap.append(head, select);
  if (help) wrap.append(el('span', 'setup-field-help', help));
  return { el: wrap, select };
}

/** A labelled checkbox. Returns { el, input }. */
function checkRow(label, help, checked, onChange) {
  const wrap = el('label', 'setup-check');
  const input = document.createElement('input');
  input.type = 'checkbox';
  input.checked = checked;
  input.addEventListener('change', () => onChange(input.checked, input));
  const text = el('span', 'setup-check-text');
  text.append(el('span', 'setup-field-label', label));
  if (help) text.append(el('span', 'setup-field-help', help));
  wrap.append(input, text);
  return { el: wrap, input };
}

/**
 * Builds the setup. `api` is settingsApi; `settings` the shared settings; `localAi` the shared
 * Local AI control; `startTour()` runs the coach marks (resolves when they end);
 * `goChat(prompt)` shows Chat with `prompt` in the message box (not sent) and the cursor there.
 * Returns { open(step?), close(), isOpen(), element }.
 */
export function createSetup({ api, settings, localAi, startTour, goChat }) {
  const dlg = el('dialog', 'dialog setup-dialog');
  dlg.setAttribute('aria-labelledby', 'setup-title');
  const box = el('div', 'dialog-box setup-box');
  const head = el('div', 'setup-head');
  const title = el('h2', 'setup-title', 'Set up Observatory');
  title.id = 'setup-title';
  const progress = el('p', 'setup-progress num');
  const closeBtn = btn('Close', 'btn btn-small');
  closeBtn.title = 'Close the setup. Your place is kept: open it again from the notice or Settings › General.';
  head.append(title, progress, closeBtn);
  const body = el('div', 'setup-body');
  body.tabIndex = -1;
  const foot = el('div', 'setup-foot');
  const back = btn('Back');
  const skip = btn('Skip step', 'btn-link');
  const next = btn('Next', 'btn btn-primary');
  foot.append(back, el('span', 'spacer'), skip, next);
  box.append(head, body, foot);
  dlg.append(box);
  document.body.append(dlg);

  let step = 'welcome';
  let path = 'recommended';
  let check = null; // setup_check's answer
  let snapshot = null; // telemetry
  let installed = []; // chat_models' models
  let cleanup = []; // timers of the step on screen
  let pulling = null; // { name } while a download runs
  let ended = false; // finished or skipped: closing does not mark it paused

  const ollamaReady = () => Boolean(check?.ollama?.running || localAi.status?.state === 'on');
  const steps = () => visibleSteps({ ollamaReady: ollamaReady(), current: step });

  function saveSetup(patch) {
    const s = setupOf(settings.current);
    const base = s === 'skip' ? {} : { state: s.state ?? 'active', step: s.step, path: s.path, noticeDismissed: s.noticeDismissed };
    return settings.save({ setup: { ...base, ...patch } }).catch((err) => toast(errorText(err), { kind: 'error' }));
  }

  async function refreshFacts() {
    const [c, t, m] = await Promise.all([
      api.setupCheck().catch(() => null),
      api.telemetry().catch(() => null),
      api.models().catch(() => null),
    ]);
    check = c ?? check;
    snapshot = t ?? snapshot;
    installed = Array.isArray(m?.models) ? m.models : installed;
  }

  function stopStepWork() {
    for (const fn of cleanup) fn();
    cleanup = [];
  }

  function go(to, { save = true } = {}) {
    stopStepWork();
    step = STEPS.includes(to) ? to : 'welcome';
    if (save) saveSetup({ state: 'active', step, path });
    render();
    body.focus();
    announce(`${STEP_TITLES[step]}. ${progress.textContent}`);
  }

  // ---- steps -------------------------------------------------------------------------------

  function welcome() {
    body.append(
      para('Observatory is a private AI assistant. Everything runs on this PC: nothing you type leaves it.'),
      para('The setup checks this PC, switches on the local AI engine (Ollama) and helps you get a first model. It only downloads something when you press a button that says what and how big. You can close it at any time and come back where you left off.'),
    );
    const choices = el('div', 'setup-choices');
    const rec = btn('', 'setup-choice setup-choice-primary');
    rec.append(el('strong', '', 'Recommended'), el('span', '', 'Sensible choices for this PC. Local AI starts with Observatory.'));
    const custom = btn('', 'setup-choice');
    custom.append(el('strong', '', 'Custom'), el('span', '', 'The same steps, with more choices (Coding profile, context size, folders).'));
    const none = btn('', 'setup-choice');
    none.append(el('strong', '', 'Skip setup'), el('span', '', 'Go straight to the app. Settings › General can run it later.'));
    rec.addEventListener('click', async () => {
      path = 'recommended';
      await settings.save({ localAi: { startOnOpen: true } }).catch(() => null);
      go('system');
    });
    custom.addEventListener('click', () => {
      path = 'custom';
      go('system');
    });
    none.addEventListener('click', async () => {
      ended = true;
      await saveSetup({ state: 'skipped', step: 'welcome' });
      close();
      toast('Setup skipped. Settings › General › Run setup again opens it.');
    });
    choices.append(rec, custom, none);
    body.append(choices);
  }

  function system() {
    body.append(para('What Observatory found on this PC. Nothing was changed or sent anywhere.'));
    const list = el('dl', 'setup-rows');
    const again = btn('Check again');
    function draw() {
      list.replaceChildren();
      for (const r of systemRows(snapshot, check)) {
        const dt = el('dt', '', r.label);
        // The state in words as well as colour: OK, Attention, Problem or Checking.
        const badge = el('span', `setup-badge setup-badge-${r.state}`, STATE_WORDS[r.state] ?? '');
        const dd = el('dd', `setup-row-${r.state}`);
        dd.append(badge, el('span', 'setup-row-text', r.value));
        dd.dataset.row = r.id;
        list.append(dt, dd);
      }
    }
    again.addEventListener('click', async () => {
      again.disabled = true;
      setText(again, 'Checking…');
      await refreshFacts();
      draw();
      again.disabled = false;
      setText(again, 'Check again');
      announce('Checked again.');
    });
    draw();
    body.append(list, again);
    // The graphics card is read a moment after start: ask once more if it wasn't yet.
    if (!snapshot?.gpu || snapshot.gpu.state === 'starting') {
      const t = setTimeout(async () => {
        snapshot = (await api.telemetry().catch(() => null)) ?? snapshot;
        if (step === 'system') draw();
      }, 2000);
      cleanup.push(() => clearTimeout(t));
    }
  }

  function ollama() {
    body.append(para('Ollama is the free program that runs AI models on this PC. Observatory talks to it on this PC only; it never sends your chats anywhere.'));
    const status = el('p', 'setup-status', '');
    status.setAttribute('role', 'status');
    const area = el('div', 'setup-ollama');
    body.append(area, status);
    function draw() {
      area.replaceChildren();
      const o = check?.ollama ?? {};
      if (ollamaReady()) {
        setText(status, 'Ollama is running. Press Next to choose a model.');
        return;
      }
      if (!o.installed) {
        const dl = btn('Download Ollama (opens ollama.com in your browser)', 'btn btn-primary');
        dl.addEventListener('click', () => api.openExternal(LINKS.ollamaDownload).catch((err) => toast(errorText(err), { kind: 'error' })));
        const guide = el('ol', 'setup-steps');
        guide.append(
          el('li', '', 'Download the Windows installer from ollama.com and run it.'),
          el('li', '', 'Follow the installer. Ollama starts by itself and shows a llama icon by the clock.'),
          el('li', '', 'Come back here. This page notices by itself, or press Check again.'),
        );
        area.append(dl, guide);
        setText(status, 'Ollama isn’t installed yet.');
      } else {
        const on = btn('Turn on local AI', 'btn btn-primary');
        on.addEventListener('click', () => localAi.start());
        area.append(on);
        const s = localAi.status;
        setText(status, s?.state === 'starting' ? 'Starting Ollama…'
          : s?.state === 'failed' ? `Ollama could not start. ${s.reason ?? ''}`.trim()
            : 'Ollama is installed but not running. Turn it on here, or start it from the Start menu.');
      }
      const again = btn('Check again');
      again.addEventListener('click', async () => {
        await refreshFacts();
        draw();
      });
      area.append(again);
    }
    draw();
    // Gentle: one check every few seconds, only while this step is on screen.
    const timer = setInterval(async () => {
      if (document.hidden) return;
      check = (await api.setupCheck().catch(() => null)) ?? check;
      if (step === 'ollama') draw();
    }, OLLAMA_POLL_MS);
    const off = localAi.onChange(() => { if (step === 'ollama') draw(); });
    cleanup.push(() => clearInterval(timer), off);
  }

  function pullUi(container, { name, sizeBytes = null, label }) {
    const row = el('div', 'setup-pull');
    const start = btn(label, 'btn btn-primary');
    const bar = el('progress', 'setup-bar');
    bar.max = 100;
    bar.hidden = true;
    const text = el('span', 'setup-pull-text');
    text.setAttribute('role', 'status');
    const cancel = btn('Cancel');
    cancel.hidden = true;
    row.append(start, bar, text, cancel);
    container.append(row);
    cancel.addEventListener('click', () => api.modelsPullCancel().catch(() => false));
    start.addEventListener('click', async () => {
      if (pulling) {
        toast(`${pulling.name} is still downloading. Wait for it or cancel it first.`);
        return;
      }
      const problem = sizeBytes ? diskProblem({ name, sizeBytes }, check?.models?.freeBytes) : null;
      if (problem) {
        setText(text, problem);
        announce(problem, { priority: 'assertive' });
        return;
      }
      pulling = { name };
      start.disabled = true;
      cancel.hidden = false;
      bar.hidden = false;
      bar.removeAttribute('value');
      setText(text, 'Starting the download…');
      announce(`Downloading ${name}.`);
      let lastPct = -1;
      try {
        const done = await api.modelsPull(name, sizeBytes, (p) => {
          const view = pullProgressText(p);
          setText(text, view.text);
          if (view.pct === null) bar.removeAttribute('value');
          else bar.value = view.pct;
          // Said every 25 % so a screen reader isn't flooded.
          if (view.pct !== null && Math.floor(view.pct / 25) !== Math.floor(lastPct / 25)) announce(view.text);
          lastPct = view.pct ?? lastPct;
        });
        if (done?.outcome === 'completed') {
          setText(text, `${name} is ready.`);
          bar.value = 100;
          toast(`${name} is downloaded and ready to chat.`);
          window.dispatchEvent(new CustomEvent('observatory:models-changed'));
          await refreshFacts();
          // The first model becomes the default when the current default isn't installed.
          const have = installed.map((m) => m.name);
          if (settings.current && !have.includes(settings.current.model)) {
            await settings.save({ model: done.name }).catch(() => null);
          }
        } else {
          setText(text, 'Download cancelled. Nothing is kept half-done: Ollama resumes from where it stopped next time.');
          bar.hidden = true;
          announce('Download cancelled.');
        }
      } catch (err) {
        setText(text, errorText(err));
        bar.hidden = true;
        announce(errorText(err), { priority: 'assertive' });
      } finally {
        pulling = null;
        start.disabled = false;
        cancel.hidden = true;
      }
    });
    return row;
  }

  function model() {
    if (!ollamaReady()) {
      body.append(para('Ollama has to be running to download a model.', 'setup-p setup-warn'));
      const on = btn('Turn on local AI', 'btn btn-primary');
      on.addEventListener('click', async () => {
        await localAi.start();
      });
      body.append(on);
      const off = localAi.onChange((s) => {
        if (step === 'model' && s?.state === 'on') refreshFacts().then(() => go('model', { save: false }));
      });
      cleanup.push(off);
      return;
    }
    if (installed.length) {
      body.append(para(`Already on this PC: ${installed.map((m) => m.name).join(', ')}. You can use them now, or add another below.`));
    }
    const picks = pickTiers(CATALOG, { gpu: snapshot?.gpu, ramBytes: snapshot?.memory_total_bytes });
    body.append(para(picks.cpuOnly
      ? 'No NVIDIA graphics card was found, so models run on the processor. This one is small enough to be usable; replies will still be slower than with a graphics card.'
      : 'Chosen for this PC’s graphics card, using the same fit check as the model picker. The sizes are estimates.'));
    const list = el('div', 'setup-tiers');
    for (const t of picks.tiers) {
      const m = t.model;
      const card = el('section', `setup-tier${m.tag === picks.recommended ? ' setup-tier-rec' : ''}`);
      card.dataset.tag = m.tag;
      const h = el('h3', 'setup-tier-title', TIER_TITLES[t.id]);
      const name = el('p', 'setup-tier-name');
      name.append(el('strong', '', m.name), el('code', 'setup-tag', m.tag));
      const facts = el('ul', 'setup-facts');
      facts.append(
        el('li', '', m.about),
        el('li', '', `Good for: ${m.goodFor}.`),
        el('li', '', `Download: about ${downloadSize(m.sizeBytes)}. Guide: ${m.minVramGb} GB of video memory, ${m.minRamGb} GB of RAM.`),
        el('li', '', `Licence: ${m.licence}`),
      );
      if (t.fit) facts.append(el('li', `setup-fit setup-fit-${t.fit.level}`, `${t.fit.label} on your graphics card (estimate).`));
      card.append(h, name, facts);
      const page = libraryPage(m.tag);
      if (page) {
        const more = btn('About this model on ollama.com', 'btn-link');
        more.addEventListener('click', () => api.openExternal(page).catch((err) => toast(errorText(err), { kind: 'error' })));
        card.append(more);
      }
      if (installed.some((x) => x.name === m.tag)) card.append(para('Already downloaded.', 'setup-p setup-ok'));
      else pullUi(card, { name: m.tag, sizeBytes: m.sizeBytes, label: pullButtonText(m) });
      list.append(card);
    }
    body.append(list);
    if (!picks.tiers.length) body.append(para('None of the curated models fit this PC. The next step shows how to find a smaller one.'));
  }

  function find() {
    body.append(para('Thousands of other models run in Ollama. Two places help you choose one that suits this PC:'));
    const links = el('div', 'setup-links');
    const canirun = btn('canirun.ai (opens in your browser)', 'btn');
    canirun.addEventListener('click', () => api.openExternal(LINKS.canIRun).catch((err) => toast(errorText(err), { kind: 'error' })));
    const hf = btn('Hugging Face GGUF models (opens in your browser)', 'btn');
    hf.addEventListener('click', () => api.openExternal(LINKS.huggingFaceGguf).catch((err) => toast(errorText(err), { kind: 'error' })));
    links.append(canirun, hf);
    const notes = el('ul', 'setup-facts');
    notes.append(
      el('li', '', 'canirun.ai runs in your browser and grades each model and quantisation from S (runs great) to F (won’t run) for your hardware. The grades are estimates.'),
      el('li', '', 'Quantisation (the “Q” in a file name) is how much a model is compressed. Q4_K_M is the usual sweet spot. Q5 and Q6 are better if they fit. Q8 is close to the original. IQ quants squeeze big models into small memory, with some loss.'),
      el('li', '', 'Hugging Face lists models in GGUF, the format Ollama runs. Copy a model’s page link and paste it below.'),
      el('li', '', '“Abliterated” models have had their refusals removed. They answer more freely, and are less careful as a result.'),
    );
    body.append(links, notes);
    const field = el('label', 'setup-field');
    field.append(el('span', 'setup-field-label', 'Paste a Hugging Face link or an Ollama name'));
    const input = el('input', 'setup-input');
    input.type = 'text';
    input.spellcheck = false;
    input.autocomplete = 'off';
    input.maxLength = 400;
    input.placeholder = 'huggingface.co/user/model-GGUF link, or qwen3:8b';
    field.append(input);
    const result = el('p', 'setup-p setup-ref');
    result.setAttribute('role', 'status');
    const holder = el('div', 'setup-ref-pull');
    body.append(field, result, holder);
    let shown = '';
    const update = () => {
      const r = pullNameFrom(input.value);
      const key = r.ok ? r.name : '';
      if (!input.value.trim()) {
        setText(result, '');
        holder.replaceChildren();
        shown = '';
        return;
      }
      if (!r.ok) {
        setText(result, r.reason);
        holder.replaceChildren();
        shown = '';
        return;
      }
      setText(result, `Ollama name: ${r.name}${r.note ? `. ${r.note}` : ''}`);
      if (key === shown) return;
      shown = key;
      holder.replaceChildren();
      const from = r.source === 'huggingface' ? 'huggingface.co' : 'ollama.com';
      if (ollamaReady()) pullUi(holder, { name: r.name, label: `Download: Ollama will download ${r.name} from ${from} (the size shows as it starts)` });
      else holder.append(para('Turn on local AI first (Ollama step), then download.', 'setup-p setup-warn'));
    };
    input.addEventListener('input', update);
  }

  function prefs() {
    const s = settings.current;
    const save = (changes) => settings.save(changes).catch((err) => toast(errorText(err), { kind: 'error' }));
    body.append(para('Every choice here is an ordinary setting: Settings shows its default and a Reset.'));
    const form = el('div', 'setup-form');
    form.append(selectRow('Theme', 'Default: System (follows Windows).', THEMES, themeOf(s), (v) => save({ theme: v })).el);
    const names = installed.map((m) => m.name);
    if (names.length) {
      const current = names.includes(s?.model) ? s.model : names[0];
      form.append(selectRow('Model for new chats', 'Each chat can still pick its own.', names.map((n) => [n, n]), current, (v) => save({ model: v })).el);
    }
    const profiles = path === 'custom'
      ? [['chat', 'Chat Only (recommended): the model sees only what you type and attach'], ['developer', 'Coding: may read folders you allow (Developer mode)']]
      : [['chat', 'Chat Only (recommended): the model sees only what you type and attach']];
    const prof = selectRow('Permission profile for new chats',
      path === 'custom' ? 'Default: Chat Only. Coding asks you to confirm in a Windows dialog; choose its folders in Settings › Developer.' : 'Default: Chat Only. Coding (reading your folders) is in Custom setup or Settings › Developer.',
      profiles, s?.mode === 'developer' ? 'developer' : 'chat', async (v, select) => {
        try {
          const r = await api.permissionSetProfile(null, v === 'developer' ? 'coding' : 'chatOnly', 'default');
          if (r?.settings) settings.adopt(r.settings);
          else await settings.load();
        } catch (err) {
          toast(errorText(err), { kind: 'error' });
          select.value = settings.current?.mode === 'developer' ? 'developer' : 'chat';
        }
      });
    form.append(prof.el);
    form.append(checkRow('Open the side chat when Chat opens', 'Default: as you left it. A side chat is for quick questions and is never saved.',
      interfaceOf(s).sideChat === 'open', (on) => save({ interface: { sideChat: on ? 'open' : 'remember' } })).el);
    form.append(selectRow('Backup reminder', 'Default: Off. A reminder line when it has been a while since your last backup.',
      REMINDERS, s?.backupReminder ?? 'off', (v) => save({ backupReminder: v })).el);
    form.append(checkRow('Start local AI when Observatory opens', 'Default: off (the Recommended setup turns it on).',
      s?.localAi?.startOnOpen === true, (on) => save({ localAi: { startOnOpen: on } })).el);
    form.append(checkRow('Stop local AI when Observatory closes', 'Default: on. Only an Ollama that Observatory started is stopped.',
      s?.localAi?.stopOnClose !== false, (on) => save({ localAi: { stopOnClose: on } })).el);
    if (path === 'custom') {
      const model = names.includes(s?.model) ? s.model : null;
      if (model) {
        const ctx = s?.perModel?.[model]?.options?.num_ctx ?? 0;
        form.append(selectRow(`Context size for ${model}`, 'Default: the model’s own setting. Bigger remembers more of a chat but needs more video memory.',
          CONTEXT_CHOICES, CONTEXT_CHOICES.some(([v]) => v === ctx) ? ctx : 0, async (v) => {
            const n = Number(v);
            try {
              await settings.saveModel(n ? { model, options: { num_ctx: n } } : { model, options: { num_ctx: null } });
            } catch (err) {
              toast(errorText(err), { kind: 'error' });
            }
          }).el);
      }
      body.append(form, para('Your chats and settings stay in Observatory’s own data folder (Settings › Data shows it). Backups go to a folder you choose each time you back up, in Settings › Data.', 'setup-p setup-muted'));
      return;
    }
    body.append(form);
  }

  function tour() {
    body.append(
      para('A short tour points out four things: where to type, the context meter, reply versions, and the Monitor with the Local AI switch.'),
      para('It closes this window while it runs, then brings you back here.', 'setup-p setup-muted'),
    );
    const start = btn('Start the tour', 'btn btn-primary');
    start.addEventListener('click', async () => {
      touring = true; // the setup is still under way: keep the "not finished" notice away
      dlg.close();
      try {
        await startTour();
      } finally {
        touring = false;
      }
      open('done');
    });
    body.append(start);
  }

  function done() {
    const s = settings.current;
    const o = check?.ollama ?? {};
    body.append(para('Setup is finished. Here is what is set:'));
    const list = el('dl', 'setup-rows');
    const add = (k, v) => list.append(el('dt', '', k), el('dd', '', v));
    add('Local AI', localAi.status?.state === 'on' ? 'On' : o.installed ? 'Installed, off' : 'Ollama not installed');
    add('Models on this PC', installed.length ? installed.map((m) => m.name).join(', ') : 'None yet');
    add('Model for new chats', s?.model ?? '—');
    add('Permission profile', s?.mode === 'developer' ? 'Coding' : 'Chat Only');
    add('Start local AI with Observatory', s?.localAi?.startOnOpen ? 'Yes' : 'No');
    add('Backup reminder', REMINDERS.find(([v]) => v === (s?.backupReminder ?? 'off'))?.[1] ?? 'Off');
    body.append(list, para('Change any of it in Settings. Settings › General › Run setup again opens this again.', 'setup-p setup-muted'));
    body.append(para(`Suggested first message: “${FIRST_PROMPT}”`, 'setup-p setup-muted'));
    const tryIt = btn('Try your first message', 'btn btn-primary');
    tryIt.addEventListener('click', () => {
      finish();
      goChat(FIRST_PROMPT);
    });
    body.append(tryIt);
  }

  const BODIES = { welcome, system, ollama, model, find, prefs, tour, done };

  function render() {
    body.replaceChildren();
    const visible = steps();
    const i = visible.indexOf(step);
    setText(progress, `Step ${i + 1} of ${visible.length}: ${STEP_TITLES[step]}`);
    dlg.dataset.step = step;
    BODIES[step]();
    setHidden(back, step === 'welcome');
    setHidden(skip, step === 'welcome' || step === 'done');
    setHidden(next, step === 'welcome');
    setText(next, step === 'done' ? 'Finish' : 'Next');
  }

  async function finish() {
    ended = true;
    await saveSetup({ state: 'done', step: 'done', path });
    close();
  }

  back.addEventListener('click', () => go(stepFrom(step, -1, steps())));
  skip.addEventListener('click', () => go(stepFrom(step, 1, steps())));
  next.addEventListener('click', () => (step === 'done' ? finish() : go(stepFrom(step, 1, steps()))));
  closeBtn.addEventListener('click', () => close());
  dlg.addEventListener('close', () => {
    stopStepWork();
    if (!ended) saveSetup({ state: 'paused', step, path });
    if (pulling) toast(`${pulling.name} keeps downloading in Ollama. Open the setup again to watch it.`);
    window.dispatchEvent(new CustomEvent('observatory:setup-closed'));
  });

  /** True while the tour runs (the dialog is closed then, but the setup is not). */
  let touring = false;

  function close() {
    if (dlg.open) dlg.close();
  }

  /** Opens the setup at `at`, or where it was left. */
  async function open(at = null) {
    const s = setupOf(settings.current);
    ended = false;
    path = s === 'skip' ? 'recommended' : s.path;
    const to = at ?? (s === 'skip' || s.state === 'done' || s.state === 'skipped' ? 'welcome' : s.step);
    if (!dlg.open) dlg.showModal();
    await refreshFacts();
    go(to);
  }

  return { open, close, isOpen: () => dlg.open || touring, element: dlg };
}
