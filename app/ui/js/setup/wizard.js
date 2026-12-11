// S8a: the setup. A dialog with eight steps (setupfmt.js STEPS); every step has Back, Skip
// step and Next, and the place is saved in settings.json (`setup`), so closing it keeps the app
// usable and opening it again resumes. Each choice it offers is an ordinary setting, saved at
// once, with its default and Reset in Settings. Downloads happen only after the owner presses
// the labelled Download button, and Ollama does them (models_pull) through the shared download
// state (pulls.js), so closing the setup never loses one. `setup: "skip"` stays as it is when
// the setup is run by hand, unless it is finished. Text nodes only.

import { el, setText, setHidden } from '../dom.js';
import { announce } from '../announce.js';
import { toast } from '../chat/dialog.js';
import { errorText } from '../chat/chatfmt.js';
import { LINKS, libraryPage, OLLAMA_LINUX_INSTALL_COMMAND } from './links.js';
import { isLinux } from '../platform.js';
import { CATALOG } from './catalog.js';
import { pullNameFrom } from './modelref.js';
import {
  STEPS, STEP_TITLES, TIER_TITLES, setupOf, visibleSteps, stepFrom, systemRows, pickTiers,
  pullButtonText, diskProblem, downloadSize, setupSaveAllowed, profileChoices,
  INSTALL_OLLAMA_LABEL, installProgressText, installOutcomeText,
} from './setupfmt.js';
import { UPDATE_MODES, updatesOf, setupUpdateHelp } from '../updatesfmt.js';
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
 * Local AI control; `pulls` the shared download state (pulls.js); `startTour()` runs the coach
 * marks (resolves when they end);
 * `goChat(prompt)` shows Chat with `prompt` in the message box (not sent) and the cursor there.
 * Returns { open(step?), close(), isOpen(), element }.
 */
export function createSetup({ api, settings, localAi, pulls, startTour, goChat, goModels }) {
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
  let pullNote = ''; // how the last download from the setup ended, shown until the next one
  let chosen = null; // the model card selected on the First model step (a tag)
  let ended = false; // finished or skipped: closing does not mark it paused
  let keepSkip = false; // opened by hand while `setup` is "skip": only finishing changes that
  // S8b: "Install Ollama for me". Kept here, not in the step, so closing the setup or changing
  // step never loses it: { running, phase, progress: {text, pct}, note: {text, ok} | null }.
  const install = { running: false, phase: null, progress: null, note: null };
  // The Ollama step on screen listens here: onProgress(), and onDone() when it ends.
  let installView = null;

  const ollamaReady = () => Boolean(check?.ollama?.running || localAi.status?.state === 'on');
  const steps = () => visibleSteps({ ollamaReady: ollamaReady(), current: step });

  function saveSetup(patch) {
    // `setup: "skip"` stays (the notice and first-run window stay hidden) unless it is finished.
    if (!setupSaveAllowed(keepSkip, patch)) return Promise.resolve();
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
    if (keepSkip) {
      body.append(para('The setup is turned off on this PC (setup: "skip" in settings.json), so it never opens or reminds you by itself. Running it by hand keeps it that way unless you finish it.', 'setup-p setup-muted'));
    }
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

  /** Runs "Install Ollama for me". The Ollama step, when shown, follows it (installView). */
  async function runInstall() {
    if (install.running) return;
    Object.assign(install, { running: true, phase: 'downloading', progress: installProgressText(null), note: null });
    installView?.onDone();
    try {
      const result = await api.ollamaInstall((p) => {
        install.phase = p?.phase ?? install.phase;
        install.progress = installProgressText(p);
        installView?.onProgress();
      });
      if (result?.check) check = result.check;
      install.note = installOutcomeText(result);
    } catch (err) {
      install.note = { text: errorText(err), ok: false };
    } finally {
      Object.assign(install, { running: false, phase: null, progress: null });
    }
    announce(install.note.text, { priority: install.note.ok ? 'polite' : 'assertive' });
    installView?.onDone();
  }

  /**
   * S9, Linux: Observatory installs nothing itself. Ollama's own command, to copy and run in a terminal (it
   * asks for the owner's password); Observatory never runs it.
   */
  function linuxInstall(area) {
    area.append(para('On Linux, Ollama installs with one command in a terminal. Observatory never runs it for you.', 'setup-p'));
    const line = el('div', 'path-line');
    const command = el('code', 'set-path', OLLAMA_LINUX_INSTALL_COMMAND);
    const copy = btn('Copy');
    copy.setAttribute('aria-label', 'Copy the install command');
    copy.addEventListener('click', async () => {
      try {
        await navigator.clipboard.writeText(OLLAMA_LINUX_INSTALL_COMMAND);
        toast('Copied the install command.');
      } catch {
        toast('Couldn’t copy. Select the command and copy it yourself.', { kind: 'error' });
      }
    });
    line.append(command, copy);
    const guide = el('ol', 'setup-steps');
    guide.append(
      el('li', '', 'Open a terminal (on Ubuntu: Ctrl+Alt+T).'),
      el('li', '', 'Paste the command and press Enter. It asks for your password, because it installs Ollama for the whole computer and sets it up to start by itself as a service.'),
      el('li', '', 'Come back here. This page notices by itself, or press Check again.'),
    );
    const page = btn('Open Ollama’s Linux download page');
    page.addEventListener('click', () => api.openExternal(LINKS.ollamaDownloadLinux).catch((err) => toast(errorText(err), { kind: 'error' })));
    area.append(line, guide, page);
  }

  function ollama() {
    body.append(para('Ollama is the free program that runs AI models on this PC. Observatory talks to it on this PC only; it never sends your chats anywhere.'));
    const status = el('p', 'setup-status', '');
    status.setAttribute('role', 'status');
    const area = el('div', 'setup-ollama');
    // S8b: "Install Ollama for me", built once and updated in place (progress arrives many times
    // a second; rebuilding would move the keyboard focus off Cancel). The manual way stays below.
    const installBox = el('div', 'setup-install');
    const installRow = el('div', 'setup-pull');
    const go = btn(INSTALL_OLLAMA_LABEL, 'btn btn-primary');
    const bar = el('progress', 'setup-bar');
    bar.max = 100;
    const installText = el('span', 'setup-pull-text', '');
    const cancel = btn('Cancel');
    cancel.setAttribute('aria-label', 'Cancel the Ollama download (the part downloaded is deleted)');
    installRow.append(go, bar, installText, cancel);
    installBox.append(installRow, para('Ollama’s installer is a normal Windows installer: it installs for you only, needs no administrator rights, and you can uninstall it from Windows Settings like any app. If it isn’t signed by Ollama Inc., Observatory deletes it without running it.', 'setup-p setup-muted'));
    go.addEventListener('click', () => {
      runInstall();
      cancel.focus(); // the button hides while it runs: keep the keyboard on this row
    });
    cancel.addEventListener('click', () => api.ollamaInstallCancel().catch((err) => toast(errorText(err), { kind: 'error' })));
    body.append(installBox, area, status);
    function drawInstall() {
      const o = check?.ollama ?? {};
      const running = install.running || check?.installingOllama === true;
      setHidden(installBox, Boolean(o.installed) || ollamaReady() || !(check?.canInstallOllama === true || running));
      const p = install.progress ?? (running ? { text: 'An Ollama installation is running…', pct: null } : null);
      setHidden(go, running);
      setHidden(bar, !running);
      if (p?.pct === null || p?.pct === undefined) bar.removeAttribute('value');
      else bar.value = p.pct;
      setText(installText, running ? (p?.text ?? '') : (install.note?.text ?? ''));
      installText.classList.toggle('setup-warn', !running && install.note?.ok === false);
      // Cancel only while downloading: once Ollama's installer is open, it closes there.
      setHidden(cancel, !running || install.phase === 'installing' || install.phase === 'checking');
      return running;
    }
    function draw() {
      const running = drawInstall();
      area.replaceChildren();
      const o = check?.ollama ?? {};
      if (ollamaReady()) {
        setText(status, 'Ollama is running. Press Next to choose a model.');
        return;
      }
      if (!o.installed && isLinux()) {
        linuxInstall(area);
        setText(status, 'Ollama isn’t installed yet.');
      } else if (!o.installed) {
        const dl = btn('Download Ollama (opens ollama.com in your browser)', check?.canInstallOllama ? 'btn' : 'btn btn-primary');
        dl.addEventListener('click', () => api.openExternal(LINKS.ollamaDownload).catch((err) => toast(errorText(err), { kind: 'error' })));
        const guide = el('ol', 'setup-steps');
        guide.append(
          el('li', '', 'Download the Windows installer from ollama.com and run it.'),
          el('li', '', 'Follow the installer. Ollama starts by itself and shows a llama icon by the clock.'),
          el('li', '', 'Come back here. This page notices by itself, or press Check again.'),
        );
        if (check?.canInstallOllama) area.append(para('Or do it yourself:', 'setup-p'));
        area.append(dl, guide);
        setText(status, running ? 'Installing Ollama…' : 'Ollama isn’t installed yet.');
      } else {
        const on = btn('Turn on local AI', 'btn btn-primary');
        on.addEventListener('click', () => localAi.start());
        area.append(on);
        const s = localAi.status;
        setText(status, s?.state === 'starting' ? 'Starting Ollama…'
          : s?.state === 'failed' ? `Ollama could not start. ${s.reason ?? ''}`.trim()
            : install.note?.ok ? install.note.text
              : isLinux() ? 'Ollama is installed but not running. Turn it on here, or start its service in a terminal: sudo systemctl start ollama'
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
    installView = { onProgress: drawInstall, onDone: draw };
    cleanup.push(() => clearInterval(timer), off, () => { installView = null; });
  }

  /**
   * The download row. While a download runs (whoever started it, even before the setup was
   * closed and opened again) it shows its progress and Cancel; otherwise the Download button
   * for `target()`: { name, sizeBytes (null when unknown), label, installed } or null.
   * Returns { draw, off }: redraw after the target changes; stop following the download.
   */
  function downloadArea(container, target) {
    const row = el('div', 'setup-pull');
    const start = btn('', 'btn btn-primary');
    const bar = el('progress', 'setup-bar');
    bar.max = 100;
    const text = el('span', 'setup-pull-text');
    text.setAttribute('role', 'status');
    const cancel = btn('Cancel');
    row.append(start, bar, text, cancel);
    container.append(row);
    let lastPct = -1;
    cancel.addEventListener('click', () => {
      cancel.disabled = true;
      pulls.cancel();
    });
    function draw() {
      const cur = pulls.current;
      const t = target();
      if (cur) {
        setHidden(start, true);
        setHidden(bar, false);
        setHidden(cancel, false);
        const pct = cur.view?.pct ?? null;
        if (pct === null) bar.removeAttribute('value');
        else bar.value = pct;
        setText(text, `${cur.name}: ${cur.view?.text ?? 'Downloading…'}`);
        cancel.setAttribute('aria-label', `Cancel the download of ${cur.name}`);
        // Said every 25 % so a screen reader isn't flooded.
        if (pct !== null && Math.floor(pct / 25) !== Math.floor(lastPct / 25) && dlg.open) announce(text.textContent);
        lastPct = pct ?? lastPct;
        return;
      }
      lastPct = -1;
      cancel.disabled = false;
      setHidden(bar, true);
      setHidden(cancel, true);
      const ready = t && !t.installed;
      setHidden(start, !ready);
      if (ready) setText(start, t.label);
      setText(text, pullNote || (t?.installed ? `${t.name} is already on this PC. Press Next.` : ''));
    }
    start.addEventListener('click', async () => {
      const t = target();
      if (!t || pulls.current) return;
      const problem = t.sizeBytes ? diskProblem({ name: t.name, sizeBytes: t.sizeBytes }, check?.models?.freeBytes) : null;
      if (problem) {
        pullNote = problem;
        draw();
        announce(problem, { priority: 'assertive' });
        return;
      }
      pullNote = '';
      announce(`Downloading ${t.name}.`);
      try {
        const done = await pulls.start(t.name, t.sizeBytes);
        if (done?.outcome === 'completed') {
          pullNote = `${done.name} is ready.`;
          announce(pullNote);
          await refreshFacts();
          // The first model becomes the default when the current default isn't installed.
          const have = installed.map((m) => m.name);
          if (settings.current && !have.includes(settings.current.model)) {
            await settings.save({ model: done.name }).catch(() => null);
          }
          if (dlg.open && step === 'model') go('model', { save: false });
        } else {
          pullNote = 'Download cancelled. Ollama keeps what it has, and continues from there next time.';
          announce('Download cancelled.');
        }
      } catch (err) {
        pullNote = errorText(err);
        announce(pullNote, { priority: 'assertive' });
      }
      draw();
    });
    const off = pulls.onChange(() => draw());
    cleanup.push(off);
    draw();
    return { draw, off };
  }

  function modelLibraryLink() {
    if (!goModels) return;
    const open = btn('Browse more models in Observatory', 'btn');
    open.addEventListener('click', () => {
      close();
      goModels();
    });
    body.append(open);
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
    const picks = pickTiers(CATALOG, { gpu: snapshot?.gpu, ramBytes: snapshot?.memory_total_bytes });
    const have = (tag) => installed.some((x) => x.name === tag);
    const intro = picks.cpuOnly
      ? 'No NVIDIA graphics card was found, so models run on the processor (slower). These are small enough to be usable.'
      : 'Three models that fit this PC’s graphics card. Sizes and fits are estimates.';
    body.append(para(installed.length ? `${intro} You already have ${installed.length === 1 ? 'one model' : `${installed.length} models`}, ready to use.` : intro));
    modelLibraryLink();
    if (!picks.tiers.length) {
      body.append(para('None of the curated models fit this PC. The next step shows how to find a smaller one.'));
      return;
    }
    if (!picks.tiers.some((t) => t.model.tag === chosen)) chosen = picks.recommended;
    const list = el('div', 'setup-tiers');
    list.setAttribute('role', 'radiogroup');
    list.setAttribute('aria-label', 'Choose a first model');
    const cards = [];
    let area = null;
    const mark = () => {
      for (const c of cards) c.classList.toggle('setup-tier-on', c.dataset.tag === chosen);
    };
    for (const t of picks.tiers) {
      const m = t.model;
      const card = el('div', 'setup-tier');
      card.dataset.tag = m.tag;
      cards.push(card);
      const pick = el('label', 'setup-tier-pick');
      const radio = el('input', 'setup-tier-radio');
      radio.type = 'radio';
      radio.name = 'setup-model';
      radio.value = m.tag;
      radio.checked = m.tag === chosen;
      radio.addEventListener('change', () => {
        if (!radio.checked) return;
        chosen = m.tag;
        mark();
        area?.draw();
      });
      const head = el('span', 'setup-tier-head');
      head.append(el('span', 'setup-tier-title', TIER_TITLES[t.id] ?? ''));
      if (m.tag === picks.recommended) head.append(el('span', 'setup-rec', 'Recommended'));
      const name = el('span', 'setup-tier-name');
      name.append(el('strong', '', m.name), el('code', 'setup-tag', m.tag));
      const lines = el('span', 'setup-tier-lines');
      lines.append(
        el('span', '', `About ${downloadSize(m.sizeBytes)} · ${m.context} context`),
        el('span', '', m.goodFor),
      );
      if (t.fit) lines.append(el('span', `setup-fit setup-fit-${t.fit.level}`, `${t.fit.label} on your graphics card`));
      else lines.append(el('span', 'setup-fit', 'Runs on the processor'));
      if (have(m.tag)) lines.append(el('span', 'setup-ok', 'Already on this PC'));
      pick.append(radio, head, name, lines);
      const more = el('details', 'setup-more');
      more.append(el('summary', '', 'More'));
      more.append(
        para(m.about, 'setup-p setup-more-line'),
        para(`Can use: ${(m.features ?? []).join(', ') || 'text only'}.`, 'setup-p setup-more-line'),
        para(m.licence ? `Licence: ${m.licence}` : 'Licence: see the model page.', 'setup-p setup-more-line'),
      );
      const page = libraryPage(m.tag);
      if (page) {
        const link = btn('Model page on ollama.com (opens in your browser)', 'btn-link');
        link.addEventListener('click', () => api.openExternal(page).catch((err) => toast(errorText(err), { kind: 'error' })));
        more.append(link);
      }
      card.append(pick, more);
      list.append(card);
    }
    body.append(list);
    mark();
    area = downloadArea(body, () => {
      const m = CATALOG.find((x) => x.tag === chosen);
      return m ? { name: m.tag, sizeBytes: m.sizeBytes, label: pullButtonText(m), installed: have(m.tag) } : null;
    });
  }

  function find() {
    modelLibraryLink();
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
      el('li', '', 'Model variants can behave differently. Check the model card for what changed before you choose one.'),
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
    let area = null;
    const clear = () => {
      area?.off();
      area = null;
      holder.replaceChildren();
    };
    const update = () => {
      const r = pullNameFrom(input.value);
      const key = r.ok ? r.name : '';
      if (!input.value.trim()) {
        setText(result, '');
        clear();
        shown = '';
        return;
      }
      if (!r.ok) {
        setText(result, r.reason);
        clear();
        shown = '';
        return;
      }
      setText(result, `Ollama name: ${r.name}${r.note ? `. ${r.note}` : ''}`);
      if (key === shown) return;
      shown = key;
      clear();
      const from = r.source === 'huggingface' ? 'huggingface.co' : 'ollama.com';
      // The size isn't known yet: Ollama says it as the download starts, and the core stops
      // a download that won't fit on the drive then.
      if (ollamaReady()) {
        const label = `Download: Ollama will download ${r.name} from ${from} (the size shows as it starts; it stops if the drive is too full)`;
        pullNote = '';
        area = downloadArea(holder, () => ({ name: r.name, sizeBytes: null, label, installed: installed.some((x) => x.name === r.name) }));
      }
      else holder.append(para('Turn on local AI first (Ollama step), then download.', 'setup-p setup-warn'));
    };
    input.addEventListener('input', update);
  }

  function prefs() {
    const s = settings.current;
    const save = (changes) => settings.save(changes).catch((err) => toast(errorText(err), { kind: 'error' }));
    body.append(para('Every choice here is an ordinary setting: Settings shows its default and a Reset.'));
    const form = el('div', 'setup-form');
    form.append(selectRow('Theme', isLinux() ? 'Default: System (follows your desktop).' : 'Default: System (follows Windows).', THEMES, themeOf(s), (v) => save({ theme: v })).el);
    const names = installed.map((m) => m.name);
    if (names.length) {
      const current = names.includes(s?.model) ? s.model : names[0];
      form.append(selectRow('Model for new chats', 'Each chat can still pick its own.', names.map((n) => [n, n]), current, (v) => save({ model: v })).el);
    }
    const profiles = profileChoices(path, s?.mode);
    const prof = selectRow('Permission profile for new chats',
      isLinux() ? 'Default: Chat Only. Coding asks you to confirm in a dialog. On Linux it can’t read folders yet.'
        : path === 'custom' ? 'Default: Chat Only. Coding asks you to confirm in a Windows dialog; choose its folders in Settings › Developer.' : 'Default: Chat Only. Coding (reading your folders) is in Custom setup or Settings › Developer.',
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
      interfaceOf(s).sideChat === 'open', (on) => save({ interface: { sideChat: on ? 'open' : 'closed' } })).el);
    form.append(selectRow('Backup reminder', 'Default: Off. A reminder line when it has been a while since your last backup.',
      REMINDERS, s?.backupReminder ?? 'off', (v) => save({ backupReminder: v })).el);
    form.append(checkRow('Start local AI when Observatory opens', 'Default: off (the Recommended setup turns it on).',
      s?.localAi?.startOnOpen === true, (on) => save({ localAi: { startOnOpen: on } })).el);
    // S9: on Linux an Ollama Observatory started always stops with it, so there's no choice.
    if (!isLinux()) {
      form.append(checkRow('Stop local AI when Observatory closes', 'Default: on. Only an Ollama that Observatory started is stopped.',
        s?.localAi?.stopOnClose !== false, (on) => save({ localAi: { stopOnClose: on } })).el);
    }
    // S8b: what an update check contacts and sends is said here, next to the choice; showing it
    // counts as telling the owner, so start-up checks may begin from the next start.
    const upd = updatesOf(s);
    form.append(selectRow('Updates', setupUpdateHelp(), UPDATE_MODES, upd.mode,
      (v) => save({ updates: { mode: v, disclosed: true } })).el);
    if (s && !upd.disclosed) save({ updates: { disclosed: true } });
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
    if (pulls.current) toast(`${pulls.current.name} keeps downloading. The top bar shows it, with Cancel.`);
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
    keepSkip = s === 'skip';
    path = s === 'skip' ? 'recommended' : s.path;
    const to = at ?? (s === 'skip' || s.state === 'done' || s.state === 'skipped' ? 'welcome' : s.step);
    if (!dlg.open) dlg.showModal();
    await refreshFacts();
    go(to);
  }

  return { open, close, isOpen: () => dlg.open || touring, element: dlg };
}
