// Text for the Monitor's "Recent events" card (S5, review 04 observability item 1): the
// in-session event log from `diag_events`. Events carry no message content. A kind the page
// does not know yet (S2b adds permission decisions) shows under its own name. Pure: runs
// under `node --test`.

/** Plain names for the kinds the core records (events.rs `EventKind`, snake_case). */
export const KIND_LABELS = {
  model_load: 'Model loaded',
  model_unload: 'Model unloaded',
  retry: 'Retry',
  error: 'Error',
  context_overflow: 'Too long for the context',
  possible_truncation: 'Possible truncation',
  compaction: 'Summary',
  cancellation: 'Stopped',
  permission_decision: 'Permission',
  mcp_server: 'Plug-in',
  mcp_call: 'Plug-in call',
};

/** Kinds shown with a warning colour. */
const WARN_KINDS = new Set(['retry', 'possible_truncation', 'cancellation']);
const BAD_KINDS = new Set(['error', 'context_overflow']);

/** "Model loaded", or "permission_decision" → "Permission decision" for kinds added later. */
export function kindLabel(kind) {
  if (KIND_LABELS[kind]) return KIND_LABELS[kind];
  const s = String(kind ?? 'event').replace(/_/g, ' ');
  return s.charAt(0).toUpperCase() + s.slice(1);
}

/** 'ok' | 'warn' | 'bad' for the row's dot. */
export function kindTone(kind) {
  if (BAD_KINDS.has(kind)) return 'bad';
  if (WARN_KINDS.has(kind)) return 'warn';
  return 'ok';
}

/** "14:03:27" in local time, or '' when the time cannot be read. */
export function timeText(at) {
  const t = new Date(at).getTime();
  if (!Number.isFinite(t)) return '';
  return new Date(t).toLocaleTimeString('en-GB');
}

/** Filter choices: 'all', then every known kind, then any other kind seen. [[value, label]]. */
export function filterChoices(events) {
  const kinds = new Set(Object.keys(KIND_LABELS));
  for (const e of events ?? []) if (e?.kind) kinds.add(e.kind);
  return [['all', 'All kinds'], ...[...kinds].map((k) => [k, kindLabel(k)])];
}

/** Rows to show, newest first, for `filter` ('all' or a kind), at most `limit`. */
export function eventRows(events, filter = 'all', limit = 100) {
  return (events ?? [])
    .filter((e) => e && (filter === 'all' || e.kind === filter))
    .slice(-limit)
    .reverse()
    .map((e) => ({
      seq: e.seq,
      time: timeText(e.at),
      kind: e.kind,
      label: kindLabel(e.kind),
      tone: kindTone(e.kind),
      text: String(e.text ?? ''),
    }));
}

/**
 * Merges a `diag_events` answer into what the page holds (events after `since` only), keeping
 * at most `max`. Returns the new list.
 */
export function mergeEvents(held, fresh, max = 500) {
  const seen = new Set((held ?? []).map((e) => e.seq));
  const out = (held ?? []).concat((fresh ?? []).filter((e) => e && !seen.has(e.seq)));
  out.sort((a, b) => a.seq - b.seq);
  return out.slice(-max);
}

/** The card's empty state for the current filter. */
export function emptyText(filter, total) {
  if (!total) return 'Nothing has happened yet this session. Model loads, retries, errors, summaries and stopped replies appear here.';
  return `No ${kindLabel(filter).toLowerCase()} events this session.`;
}
