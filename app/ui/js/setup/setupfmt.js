// S8a: the setup's and the Local AI control's rules, without the DOM: when the setup opens,
// which steps it shows, the system check's rows, which curated models fit this PC, and the
// words for each Local AI state. Pure: runs under `node --test`.

import { fitCheck, gpuMemory, OLLAMA_CONTEXT, ROUGH_KV_PER_TOKEN, WORKING_ALLOWANCE } from '../chat/fit.js';
import { isLinux } from '../platform.js';

export const STEPS = ['welcome', 'system', 'ollama', 'model', 'find', 'prefs', 'tour', 'done'];

export const STEP_TITLES = {
  welcome: 'Welcome',
  system: 'System check',
  ollama: 'Ollama',
  model: 'First model',
  find: 'Find your own model',
  prefs: 'Preferences',
  tour: 'Quick tour',
  done: 'All set',
};

const isObj = (v) => v !== null && typeof v === 'object' && !Array.isArray(v);

/** Why that models folder (the core's `models.source`). S9 adds the Linux service's two. */
const MODELS_SOURCE = {
  'ollama-models': 'Ollama’s models folder, set by OLLAMA_MODELS',
  default: 'Ollama’s models folder',
  service: 'the Ollama service’s models folder',
  'service-ollama-models': 'the Ollama service’s models folder, set by OLLAMA_MODELS in its settings',
};
const positive = (v) => typeof v === 'number' && Number.isFinite(v) && v > 0;

/** The `setup` setting with defaults: 'skip' or { state, step, path, noticeDismissed }. */
export function setupOf(settings) {
  const s = settings?.setup;
  if (s === 'skip') return 'skip';
  const o = isObj(s) ? s : {};
  return {
    state: ['active', 'paused', 'done', 'skipped'].includes(o.state) ? o.state : null,
    step: STEPS.includes(o.step) ? o.step : 'welcome',
    path: o.path === 'custom' ? 'custom' : 'recommended',
    noticeDismissed: o.noticeDismissed === true,
  };
}

/**
 * Whether the setup may save its progress. When it was opened by hand while `setup` is "skip"
 * (`skipAtOpen`), only finishing it does: the skip stays otherwise, so it never opens or shows
 * its notice by itself.
 */
export function setupSaveAllowed(skipAtOpen, patch) {
  return !skipAtOpen || patch?.state === 'done';
}

/**
 * The permission profiles the Preferences step offers: Chat Only always; Coding on the Custom
 * path, and whenever it is already the setting (so the list never shows a blank choice).
 */
export function profileChoices(path, mode) {
  const list = [['chat', 'Chat Only (recommended): the model sees only what you type and attach']];
  if (path === 'custom' || mode === 'developer') list.push(['developer', 'Coding: may read folders you allow (Developer mode)']);
  return list;
}

/**
 * What the window shows at start: 'wizard' (open the setup at the start), 'resume' (open it
 * at the saved step: it was open when Observatory closed), 'notice' (the dismissible "Quick
 * setup available" line) or 'none'. `setup: "skip"` in settings.json hides it for good.
 */
export function setupMode({ firstRun, settings }) {
  const s = setupOf(settings);
  if (s === 'skip') return 'none';
  if (s.state === 'done' || s.state === 'skipped') return 'none';
  if (s.state === 'active') return 'resume';
  if (firstRun && s.state === null) return 'wizard';
  return s.noticeDismissed ? 'none' : 'notice';
}

/** The notice's words: a setup left part-way, or one never opened (an existing user). */
export function noticeText(settings) {
  const s = setupOf(settings);
  return s !== 'skip' && s.state === 'paused'
    ? 'Setup isn’t finished. Continue where you left off, whenever you like.'
    : 'Quick setup available: check this PC, switch on local AI and get a first model.';
}

/**
 * The steps shown, in order. The Ollama step only when Ollama is missing or not running
 * (`ollamaReady` false), or when it is the saved step.
 */
export function visibleSteps({ ollamaReady, current = null }) {
  return STEPS.filter((s) => s !== 'ollama' || !ollamaReady || current === 'ollama');
}

/** The step after (or before, `dir` −1) `step` among the visible ones. */
export function stepFrom(step, dir, visible) {
  const i = visible.indexOf(step);
  if (i < 0) return visible[0];
  return visible[Math.max(0, Math.min(visible.length - 1, i + dir))];
}

// ---- sizes ---------------------------------------------------------------------------------

/** 5_200_000_000 → "5.2 GB"; 815_000_000 → "815 MB". Decimal, as Ollama writes sizes. */
export function downloadSize(bytes) {
  if (bytes === 0) return '0 MB';
  if (!positive(bytes)) return '?';
  if (bytes >= 1e9) return `${(bytes / 1e9).toFixed(1)} GB`;
  return `${Math.round(bytes / 1e6)} MB`;
}

const GIB = 1024 ** 3;
const gibText = (bytes) => `${(bytes / GIB).toFixed(bytes >= 10 * GIB ? 0 : 1)} GB`;

// ---- the system check ----------------------------------------------------------------------

/**
 * The rows: [{ id, label, value, state: 'ok' | 'warn' | 'missing' | 'unknown' }]. `snapshot`
 * is a telemetry sample (memory, graphics card); `check` is `setup_check`'s answer.
 */
export function systemRows(snapshot, check) {
  const rows = [];
  const ram = snapshot?.memory_total_bytes;
  rows.push({
    id: 'memory', label: 'Memory',
    value: positive(ram) ? `${gibText(ram)} of memory (RAM)` : 'Not measured yet',
    state: !positive(ram) ? 'unknown' : ram < 8 * GIB ? 'warn' : 'ok',
  });
  const gpu = snapshot?.gpu;
  const vram = gpu?.memory_total_bytes;
  if (gpu?.state === 'running' && positive(vram)) {
    rows.push({
      id: 'gpu', label: 'Graphics card',
      value: `${gpu.name || 'NVIDIA graphics card'}, ${gibText(vram)} of video memory`,
      state: vram < 6 * GIB ? 'warn' : 'ok',
    });
  } else if (gpu && gpu.state && gpu.state !== 'starting') {
    rows.push({
      id: 'gpu', label: 'Graphics card',
      value: 'No NVIDIA graphics card found. Models will run on the processor: that works, but replies are much slower, so the setup suggests small models.',
      state: 'warn',
    });
  } else {
    rows.push({ id: 'gpu', label: 'Graphics card', value: 'Still looking…', state: 'unknown' });
  }
  const free = check?.models?.freeBytes;
  const folder = check?.models?.folder;
  const drive = typeof check?.models?.drive === 'string' && check.models.drive ? `drive ${check.models.drive}` : 'the drive';
  // Which folder and why: the one Ollama really downloads into.
  const why = MODELS_SOURCE[check?.models?.source] ?? 'Ollama’s models folder';
  rows.push({
    id: 'disk', label: 'Free disk space',
    value: positive(free)
      ? `${downloadSize(free)} free on ${drive} (${why}${folder ? `: ${folder}` : ''})`
      : folder ? `Can’t tell how much space is free for ${folder}`
        : isLinux() ? 'Can’t tell where Ollama keeps its models: the Ollama service’s settings don’t say. Check its free space yourself before a big download.'
          : 'Can’t tell where Ollama keeps its models',
    state: !positive(free) ? 'unknown' : free < 10e9 ? 'warn' : 'ok',
  });
  const o = check?.ollama ?? {};
  rows.push({
    id: 'installed', label: 'Ollama installed',
    value: o.installed ? (o.path ? `Yes (${o.path})` : 'Yes') : 'No. The next step shows how to get it.',
    state: o.installed ? 'ok' : 'missing',
  });
  rows.push({
    id: 'running', label: 'Ollama running',
    value: o.running
      ? `Yes${o.version ? `, version ${o.version}` : ''}${o.owner === 'outside' ? ' (started outside Observatory)' : ''}`
      : o.installed ? 'No. You can switch it on in the next step.' : 'No',
    state: o.running ? 'ok' : 'missing',
  });
  const others = Array.isArray(check?.otherApps) ? check.otherApps.filter((x) => typeof x === 'string') : [];
  rows.push({
    id: 'others', label: 'Other local AI apps',
    value: others.length ? `${others.join(', ')} found. Observatory works with Ollama only for now.` : 'None found',
    state: 'ok',
  });
  return rows;
}

// ---- picking models --------------------------------------------------------------------------

export const TIER_TITLES = {
  light: 'Fast and light',
  balanced: 'Balanced',
  best: 'Best quality that fits',
  alt: 'A dependable alternative',
};

const context = { tokens: OLLAMA_CONTEXT, source: 'Ollama’s default', assumed: true };

/**
 * The graphics card as the setup judges it: its whole memory, as if nothing else were loaded
 * (models loaded now are unloaded again after a few minutes; the model picker uses what is
 * free right now). Null without a card reading.
 */
function wholeCard(gpu, ramBytes = null) {
  return gpu ? gpuMemory({ ...gpu, memory_used_bytes: 0 }, 0, ramBytes) : null;
}

/** The fit of one catalogue model on this PC's graphics card, or null without a card. */
export function modelFit(model, gpu, ramBytes = null) {
  const memory = wholeCard(gpu, ramBytes);
  return memory ? fitCheck({ size: model.sizeBytes, context, memory }) : null;
}

/** "Balanced" leaves this share of the card for a longer chat (a bigger context). */
export const BALANCED_SHARE = 0.75;

/** "Light" is clearly smaller than the pick above it: at most this share of its size. */
export const LIGHT_SHARE = 0.6;

/**
 * The three choices to offer: { cpuOnly, tiers: [{ id, model, fit }], recommended } with the
 * tiers in the order shown (light, balanced in the middle, best or alt) and `recommended` the
 * balanced one's tag (it is pre-selected). `gpu` is the telemetry sample's `gpu`; `ramBytes`
 * its total memory.
 *
 * With a graphics card: of the models that fit it (and the computer's memory), Best is the
 * largest; Balanced the largest that still leaves a quarter of the card free, preferring an
 * all-rounder over a light model; Light the largest light model at most LIGHT_SHARE of
 * Balanced's size (else any light model smaller than Balanced), so "fast and light" is never
 * the same size as the recommended one.
 * Without one (no NVIDIA reading): the catalogue's three CPU picks that the memory allows.
 */
export function pickTiers(catalog, { gpu, ramBytes }) {
  const ram = positive(ramBytes) ? ramBytes : 8 * GIB;
  const enoughRam = (m) => m.minRamGb * GIB * 0.95 <= ram;
  const card = wholeCard(gpu);
  if (!card) {
    const role = (r) => catalog.find((m) => m.cpu === r && enoughRam(m)) ?? null;
    const picks = [['light', role('light')], ['balanced', role('balanced')], ['alt', role('alt')]].filter(([, m]) => m);
    const tiers = picks.map(([id, model]) => ({ id, model, fit: null }));
    // Too little memory for any: the smallest CPU pick, so there is always one choice.
    if (!tiers.length) {
      const small = catalog.filter((m) => m.cpu).sort((a, b) => a.sizeBytes - b.sizeBytes)[0];
      if (small) tiers.push({ id: 'light', model: small, fit: null });
    }
    const rec = tiers.find((t) => t.id === 'balanced') ?? tiers[0];
    return { cpuOnly: true, tiers, recommended: rec?.model.tag ?? null };
  }
  const need = (m) => fitCheck({ size: m.sizeBytes, context, memory: card });
  const fitting = catalog
    .filter((m) => need(m)?.level === 'fits' && enoughRam(m))
    .sort((a, b) => b.sizeBytes - a.sizeBytes); // stable: equal sizes keep the catalogue order
  const best = fitting[0] ?? null;
  // The memory a model needs at Ollama's default context, as the fit check counts it.
  const needBytes = (m) => m.sizeBytes + ROUGH_KV_PER_TOKEN * OLLAMA_CONTEXT + WORKING_ALLOWANCE;
  const roomy = (m) => m !== best && needBytes(m) <= card.total * BALANCED_SHARE;
  const balanced = fitting.find((m) => roomy(m) && m.tier !== 'light') ?? fitting.find(roomy) ?? null;
  const top = balanced ?? best;
  const lightCandidate = (m) => m.tier === 'light' && m !== best && m !== balanced && top;
  const light =
    fitting.find((m) => lightCandidate(m) && m.sizeBytes <= top.sizeBytes * LIGHT_SHARE) ??
    fitting.find((m) => lightCandidate(m) && m.sizeBytes < top.sizeBytes) ??
    null;
  const tiers = [];
  if (light) tiers.push({ id: 'light', model: light, fit: modelFit(light, gpu, ramBytes) });
  if (balanced) tiers.push({ id: 'balanced', model: balanced, fit: modelFit(balanced, gpu, ramBytes) });
  if (best) tiers.push({ id: 'best', model: best, fit: modelFit(best, gpu, ramBytes) });
  return { cpuOnly: false, tiers, recommended: (balanced ?? best ?? light)?.tag ?? null };
}

/** The Download button's words: who downloads what, from where. */
export function pullButtonText(model) {
  return `Download: Ollama will download about ${downloadSize(model.sizeBytes)} from ollama.com`;
}

/** Whether the drive has room (with 1 GB to spare, as the core checks), or the reason not. */
export function diskProblem(model, freeBytes) {
  if (!positive(freeBytes)) return null; // unknown: the core checks again
  const need = model.sizeBytes + 1024 ** 3;
  return freeBytes < need
    ? `Not enough free space: ${model.name} needs about ${downloadSize(model.sizeBytes)} plus 1 GB to spare, and the drive has ${downloadSize(freeBytes)} free.`
    : null;
}

/** The progress line: "Downloading… 1.2 GB of 5.2 GB (23%)" or Ollama's own step. */
export function pullProgressText(p) {
  const total = positive(p?.total) ? p.total : 0;
  const done = positive(p?.completed) ? Math.min(p.completed, total || p.completed) : 0;
  if (total) {
    const pct = Math.floor((done / total) * 100);
    return { text: `Downloading… ${downloadSize(done)} of ${downloadSize(total)} (${pct}%)`, pct };
  }
  const status = typeof p?.status === 'string' && p.status ? p.status : 'Starting';
  const words = {
    'pulling manifest': 'Asking ollama.com what to download…',
    'verifying sha256 digest': 'Checking the download…',
    'writing manifest': 'Finishing…',
    success: 'Done',
  };
  return { text: words[status] ?? `${status.charAt(0).toUpperCase()}${status.slice(1)}…`, pct: null };
}

// ---- S8b: installing Ollama for the owner ----------------------------------------------------

/** The install button's words: what it downloads, from where, and what happens next. */
export const INSTALL_OLLAMA_LABEL = 'Install Ollama for me: download OllamaSetup.exe from ollama.com, check it is signed by Ollama Inc., then open its installer';

/** The progress line for ollama_install's events: { text, pct } (pct null when unknown). */
export function installProgressText(p) {
  if (p?.phase === 'checking') return { text: 'Checking the installer’s signature (it must be signed by Ollama Inc.)…', pct: 100 };
  if (p?.phase === 'installing') return { text: 'Ollama’s installer is open in its own window. Follow it there; this page waits for it to finish.', pct: null };
  const total = positive(p?.total) ? p.total : 0;
  const done = positive(p?.received) ? p.received : 0;
  if (total) {
    const pct = Math.min(100, Math.floor((done / total) * 100));
    return { text: `Downloading Ollama’s installer from ollama.com… ${downloadSize(done)} of ${downloadSize(total)} (${pct}%)`, pct };
  }
  return { text: done ? `Downloading Ollama’s installer from ollama.com… ${downloadSize(done)}` : 'Asking ollama.com for the installer…', pct: null };
}

/** What ollama_install's answer means, in one line: { text, ok }. */
export function installOutcomeText(result) {
  switch (result?.outcome) {
    case 'installed': return { text: 'Ollama is installed. Turn on local AI to continue.', ok: true };
    case 'cancelled': return { text: 'The download was cancelled and the part downloaded was deleted. Nothing was installed.', ok: false };
    case 'not-installed': {
      const code = Number.isInteger(result.exitCode) ? ` (it ended with code ${result.exitCode})` : '';
      return { text: `The installer closed without installing Ollama${code}. You can try again, or download it yourself.`, ok: false };
    }
    default: return { text: 'The installer finished, but Observatory couldn’t tell whether Ollama was installed. Press Check again.', ok: false };
  }
}

// ---- Local AI ------------------------------------------------------------------------------

/** The words for an Ollama started outside Observatory (S9: on Linux, usually its service). */
const OUTSIDE_TITLE = () => (isLinux()
  ? 'Running (started outside Observatory, usually as a system service). Turning it off here unloads models to free memory; Ollama itself keeps running until you stop it yourself (in a terminal: systemctl stop ollama).'
  : 'Running (started outside Observatory). Turning it off here unloads models to free memory; Ollama itself keeps running until you quit it from its tray icon.');

/**
 * The control's words for a status from the core: { label, dot, action, actionLabel, title,
 * busy }. `action` is what clicking does: 'start' | 'stop' | 'setup' | null (busy).
 */
export function localAiView(status) {
  const s = isObj(status) ? status : { state: 'off' };
  switch (s.state) {
    case 'starting':
      return { label: 'Local AI: starting…', dot: 'busy', action: null, actionLabel: 'Starting…', busy: true, title: 'Starting Ollama. This usually takes a few seconds.' };
    case 'stopping':
      return { label: 'Local AI: stopping…', dot: 'busy', action: null, actionLabel: 'Stopping…', busy: true, title: 'Unloading models and stopping Ollama.' };
    case 'on':
      return s.owner === 'outside'
        ? { label: 'Local AI: on', dot: 'on', action: 'stop', actionLabel: 'Turn off', busy: false, title: OUTSIDE_TITLE() }
        : { label: 'Local AI: on', dot: 'on', action: 'stop', actionLabel: 'Turn off', busy: false, title: `Running${s.version ? ` (Ollama ${s.version})` : ''}. Turning it off unloads models and stops Ollama.` };
    case 'failed':
      return { label: 'Local AI: failed', dot: 'error', action: 'start', actionLabel: 'Retry', busy: false, title: s.reason || 'Ollama could not start.' };
    case 'not-installed':
      return { label: 'Local AI: not installed', dot: 'off', action: 'setup', actionLabel: 'Set up', busy: false, title: 'Ollama isn’t installed. The setup shows how to get it.' };
    default:
      return { label: 'Local AI: off', dot: 'off', action: 'start', actionLabel: 'Turn on', busy: false, title: 'Ollama is not running. Turn it on to chat.' };
  }
}

/** What is said aloud when the state changes (null when nothing worth saying). */
export function localAiAnnouncement(status, before) {
  if (!isObj(status) || status.state === before?.state) {
    if (status?.note && status.note !== before?.note) return status.note;
    return null;
  }
  switch (status.state) {
    case 'on': return status.owner === 'outside' ? 'Local AI is on (started outside Observatory).' : 'Local AI is on.';
    case 'off': return status.note || 'Local AI is off.';
    case 'failed': return `Local AI could not start. ${status.reason ?? ''}`.trim();
    case 'not-installed': return 'Ollama isn’t installed.';
    case 'starting': return 'Starting local AI…';
    case 'stopping': return 'Stopping local AI…';
    default: return null;
  }
}

// ---- the backup reminder -------------------------------------------------------------------

const DAY = 24 * 60 * 60 * 1000;

/**
 * Whether the backup reminder is due: 'weekly' after 7 days, 'monthly' after 30, counted from
 * the last backup made in Observatory (`lastBackupAt`); due at once when there was none.
 */
export function backupDue(settings, now = Date.now()) {
  const every = settings?.backupReminder === 'weekly' ? 7 : settings?.backupReminder === 'monthly' ? 30 : 0;
  if (!every) return false;
  const last = Date.parse(settings?.lastBackupAt ?? '');
  if (!Number.isFinite(last)) return true;
  return now - last >= every * DAY;
}
