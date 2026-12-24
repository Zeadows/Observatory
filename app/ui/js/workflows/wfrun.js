// A run as the page shows it: the core's snapshot and its events (`workflow-run`, live.rs) put
// together, and the words for each state. Pure: no DOM.

const MOST_LOG = 500;
const MOST_TEXT = 40_000;

export const WF_STATES = {
  waiting: 'Waiting', running: 'Running', asking: 'Waiting for you', done: 'Done', reused: 'Unchanged',
  skipped: 'Skipped', failed: 'Failed', stopped: 'Stopped',
};
export const WF_OUTCOMES = { done: 'Finished', failed: 'Failed', stopped: 'Stopped' };

/** A run from `workflow_status` or `workflow_record`, or null. */
export function runFrom(snapshot) {
  if (!snapshot?.run) return null;
  return {
    run: snapshot.run,
    workflow: snapshot.workflow,
    name: snapshot.name ?? '',
    seq: snapshot.seq ?? 0,
    startedAt: snapshot.startedAt ?? null,
    outcome: snapshot.outcome ?? null,
    error: snapshot.error ?? null,
    ms: snapshot.ms ?? null,
    paused: snapshot.paused === true,
    ask: snapshot.ask ?? null,
    boxes: new Map(Object.entries(snapshot.boxes ?? {})),
    log: [...(snapshot.log ?? [])],
    logDropped: snapshot.logDropped ?? 0,
  };
}

const NOT_FIELDS = new Set(['type', 'seq', 'run', 'workflow', 'box', 'fresh']);

/**
 * `run` after one event: { run, changed }, where `changed` is the box it was about (or null).
 * `run` is null when an event was missed or its run is not the one held here: the caller then
 * asks for the whole state.
 */
export function applyRunEvent(run, event) {
  if (run && run.run === event.run && event.seq <= run.seq) return { run, changed: null }; // had it
  if (!run || run.run !== event.run || event.seq > run.seq + 1) return { run: null, changed: null };
  run.seq = event.seq;
  let changed = event.box ?? null;
  const patch = (id, more) => run.boxes.set(id, { ...run.boxes.get(id), ...more });
  switch (event.type) {
    case 'box': {
      const before = run.boxes.get(event.box) ?? {};
      const next = event.fresh ? { requests: before.requests } : { ...before };
      for (const [key, value] of Object.entries(event)) {
        if (NOT_FIELDS.has(key)) continue;
        if (value === null) delete next[key];
        else next[key] = value;
      }
      run.boxes.set(event.box, next);
      break;
    }
    case 'text': {
      const text = (run.boxes.get(event.box)?.text ?? '') + event.text;
      patch(event.box, { text: text.length > MOST_TEXT ? text.slice(-MOST_TEXT / 2) : text });
      break;
    }
    case 'request':
      patch(event.box, { requests: event.requests });
      break;
    case 'log':
      run.log.push(event.line);
      if (run.log.length > MOST_LOG) {
        run.log.shift();
        run.logDropped += 1;
      }
      break;
    case 'paused':
      run.paused = event.paused;
      break;
    case 'ask':
      run.ask = event.ask;
      changed = event.ask?.box ?? null;
      break;
    case 'done':
      Object.assign(run, { outcome: event.outcome, error: event.error ?? null, ms: event.ms, paused: false, ask: null });
      for (const [id, b] of run.boxes) {
        if (b.state === 'running' || b.state === 'asking') patch(id, { state: 'stopped' });
      }
      break;
    default:
  }
  return { run, changed };
}

export const isRunning = (run) => Boolean(run) && !run.outcome;

/** Boxes finished of those that take part. */
export function runProgress(run) {
  let done = 0;
  for (const b of run?.boxes.values() ?? []) if (['done', 'reused', 'skipped'].includes(b.state)) done += 1;
  return { done, of: run?.boxes.size ?? 0 };
}

/** 850 → "0.9 s", 75000 → "1 min 15 s". */
export function tookText(ms) {
  if (typeof ms !== 'number') return '';
  if (ms < 100) return 'under 0.1 s';
  if (ms < 59_950) return `${(ms / 1000).toFixed(1)} s`;
  const s = Math.round(ms / 1000);
  return `${Math.floor(s / 60)} min ${s % 60} s`;
}

export const charsWord = (n) => `${n.toLocaleString('en')} character${n === 1 ? '' : 's'}`;

/** One line for how a box is doing, shown under it. */
export function stateLine(b) {
  if (!b) return '';
  const word = WF_STATES[b.state] ?? '';
  if (b.state === 'failed') return b.error ? `Failed: ${b.error}` : word;
  if (b.state === 'running' && b.progress) return `Running, ${b.progress.done} of ${b.progress.of}`;
  if (b.state === 'running' && b.text) return `Writing, ${charsWord(b.text.length)}`;
  const parts = [word];
  if (b.state === 'done' && b.ms >= 100) parts.push(tookText(b.ms));
  if (b.note && b.state !== 'reused') parts.push(b.note);
  return parts.join(' · ');
}

const KIND_NAMES = { text: 'Text', number: 'Number', toggle: 'On or off', list: 'List', data: 'Data', any: 'Anything' };
export const kindName = (kind) => KIND_NAMES[kind] ?? kind;

/** What went through a wire, for its card: { title, text }. `value` is an output's preview. */
export function wireCard(kind, value) {
  if (!value) return { title: kindName(kind), text: null };
  let size = '';
  if (value.kind === 'list' && typeof value.items === 'number') size = `${value.items} item${value.items === 1 ? '' : 's'}`;
  else if (value.kind === 'text') size = charsWord(value.chars);
  return {
    title: [kindName(value.kind), size].filter(Boolean).join(' · '),
    text: value.text === '' ? '(empty)' : value.text + (value.cut ? '…' : ''),
  };
}
