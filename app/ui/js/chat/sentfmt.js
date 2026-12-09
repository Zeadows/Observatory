// "What was sent" (principle 9): the request record stored with a reply (`message.request`,
// see the 2d-3/4 section of docs/architecture/2026-12-09-phase2c-chat-contract.md) as plain
// lines for the view. Pure: no DOM, so it runs under `node --test`.

import { TOOL_LABEL } from './toolfmt.js';
import { decisionLine } from './permfmt.js';

const fmt = (n) => (typeof n === 'number' && Number.isFinite(n) ? n.toLocaleString('en-GB') : '?');

export function charsText(n) {
  return `${fmt(n)} character${n === 1 ? '' : 's'}`;
}

/** "850 ms", "2.4 s", "1 min 5 s". */
export function msText(ms) {
  if (typeof ms !== 'number' || !Number.isFinite(ms)) return '';
  if (ms < 1000) return `${Math.round(ms)} ms`;
  if (ms < 60000) return `${(ms / 1000).toFixed(1)} s`;
  const m = Math.floor(ms / 60000);
  return `${m} min ${Math.round((ms % 60000) / 1000)} s`;
}

const FINISH = {
  completed: 'answered',
  'length limit': 'stopped at the length limit',
  stopped: 'stopped by you',
  failed: 'failed',
};

/** Plain names for Ollama's option keys ("context" for num_ctx). Unknown keys show as they are. */
export const OPTION_NAMES = {
  num_ctx: 'context',
  num_predict: 'max reply length',
  temperature: 'temperature',
  top_p: 'top P',
  top_k: 'top K',
  min_p: 'min P',
  repeat_penalty: 'repetition penalty',
  presence_penalty: 'presence penalty',
};

const optionValue = (k, v) => {
  if (k === 'num_predict' && v === -1) return 'no limit';
  return typeof v === 'number' ? v.toLocaleString('en-GB', { maximumFractionDigits: 6 }) : String(v);
};

/** Option values as the model got them ("context 8,192"). Empty: the model's own settings. */
export function optionsLines(options) {
  if (!options || typeof options !== 'object') return [];
  return Object.entries(options).map(([k, v]) => `${OPTION_NAMES[k] || k} ${optionValue(k, v)}`);
}

const DONE_REASON = { stop: 'finished normally', length: 'hit the length limit', load: 'only loaded the model', unload: 'unloaded the model' };

/** What came back for one request round: [label, value] pairs (empty when nothing was recorded). */
export function cameBackRows(r) {
  const rows = [];
  if (r.doneReason) rows.push(['Done reason', `${DONE_REASON[r.doneReason] || r.doneReason} (${r.doneReason})`]);
  if (typeof r.promptTokens === 'number') rows.push(['Prompt tokens', fmt(r.promptTokens)]);
  if (typeof r.outputTokens === 'number') rows.push(['Output tokens', fmt(r.outputTokens)]);
  if (typeof r.promptEvalMs === 'number') rows.push(['Reading the prompt', msText(r.promptEvalMs)]);
  if (typeof r.evalMs === 'number') rows.push(['Writing the reply', msText(r.evalMs)]);
  if (typeof r.loadMs === 'number' && r.loadMs > 0) rows.push(['Loading the model', msText(r.loadMs)]);
  if (typeof r.ollamaTotalMs === 'number') rows.push(['Ollama’s total', msText(r.ollamaTotalMs)]);
  if (typeof r.ms === 'number') rows.push(['Round trip', msText(r.ms)]);
  if (typeof r.firstTokenMs === 'number') rows.push(['First word after', msText(r.firstTokenMs)]);
  return rows;
}

/** The header facts: [label, value] pairs. */
export function summaryRows(req) {
  const rows = [['Model', req.model || '?']];
  rows.push(['Mode', req.mode === 'developer' ? 'Developer (read-only lookups in your folders)' : 'Chat (no file tools)']);
  rows.push(['Thinking', req.think === null || req.think === undefined ? 'Not supported by this model' : req.think ? 'On' : 'Off']);
  if (req.contextLimit) rows.push(['Memory (context)', `${fmt(req.contextLimit)} tokens`]);
  const rounds = Array.isArray(req.rounds) ? req.rounds.length : 0;
  rows.push(['Requests', rounds === 1 ? '1 (no tools used)' : `${fmt(rounds)} (tools were used in between)`]);
  if (typeof req.totalMs === 'number') rows.push(['Total time', msText(req.totalMs)]);
  return rows;
}

/** One stored message and what the model got for it. */
export function messageView(m, index) {
  const who = m.role === 'user' ? 'You' : m.role === 'assistant' ? 'Model' : m.role || '?';
  const out = { who, index, sent: !m.skipped, line: '', details: [], files: [] };
  if (m.skipped) {
    out.line = `Not sent: ${m.skipped}.`;
    return out;
  }
  if (m.same) out.line = `Sent as written · ${charsText(m.chars)}`;
  else {
    out.line = `Sent with changes · ${charsText(m.chars)} (your text: ${charsText(m.ownChars ?? 0)})`;
    if (m.sentHead) out.details.push(`It starts: ${m.sentHead}${(m.chars ?? 0) > m.sentHead.length ? '…' : ''}`);
  }
  if (m.note) out.details.push(m.note.charAt(0).toUpperCase() + m.note.slice(1) + '.');
  if (m.images) out.details.push(`${fmt(m.images)} image${m.images === 1 ? '' : 's'} sent as pictures.`);
  for (const f of m.attachments ?? []) {
    if (f.kind === 'image') {
      out.files.push({ name: f.name || 'image', line: `Image · ${f.sent || 'sent'}`, head: null });
    } else if (f.chars !== undefined) {
      const what = f.kind === 'pdf' ? 'PDF text' : 'Text';
      out.files.push({
        name: f.name || 'file',
        line: `${what} · ${charsText(f.chars)}${f.truncated ? ' (the file was longer; only the first part is included)' : ''}`,
        head: f.head ?? null,
      });
    } else {
      out.files.push({ name: f.name || 'file', line: f.sent ? `Sent: ${f.sent}` : 'Attached', head: null });
    }
  }
  return out;
}

/** One request round: what was offered, what the model asked for, what came back. */
export function roundView(r, i, total) {
  const offered = r.toolsOffered ?? [];
  const lines = [];
  lines.push(offered.length ? `Tools offered: ${offered.join(', ')}` : 'No tools offered: the model had to answer.');
  if (r.extraMessages) lines.push(`Also sent: ${fmt(r.extraMessages)} message${r.extraMessages === 1 ? '' : 's'} from earlier lookups in this reply.`);
  const timing = [];
  if (typeof r.ms === 'number') timing.push(`took ${msText(r.ms)}`);
  if (typeof r.firstTokenMs === 'number') timing.push(`first token after ${msText(r.firstTokenMs)}`);
  if (typeof r.loadMs === 'number' && r.loadMs > 0) timing.push(`model load ${msText(r.loadMs)}`);
  if (typeof r.promptTokens === 'number') timing.push(`${fmt(r.promptTokens)} tokens in`);
  if (typeof r.outputTokens === 'number') timing.push(`${fmt(r.outputTokens)} out`);
  const calls = (r.toolCalls ?? []).map((c) => ({
    name: TOOL_LABEL[c.name] || (c.name === 'load_skill' ? 'Load skill' : c.name),
    args: c.args === null || c.args === undefined ? '' : JSON.stringify(c.args),
  }));
  const results = (r.results ?? []).map((x) => {
    const what = x.skill !== undefined ? `Skill ${x.skill}` : TOOL_LABEL[x.tool] || x.tool;
    const status = x.status === 'loaded' || x.status === 'done' ? 'returned' : x.status === 'not run' ? 'not run (limit)' : 'refused';
    return {
      line: `${what}: ${status} · ${charsText(x.chars ?? 0)}`,
      head: x.head ?? null,
      lookupId: x.lookupId ?? null,
      skill: x.skill ?? null,
    };
  });
  return {
    title: total > 1 ? `Request ${i + 1} of ${total}` : 'The request',
    finish: r.finish === 'completed' && calls.length ? 'asked for tools' : FINISH[r.finish] || r.finish || '',
    lines,
    timing: timing.join(' · '),
    cameBack: cameBackRows(r),
    calls,
    results,
    // S2b: each tool call's permission decision (allowed, asked, refused, and why).
    permissions: (Array.isArray(r.permissions) ? r.permissions : []).map(decisionLine),
  };
}

/**
 * The Messages section from `chat_request_body`'s answer (a compact record's list, rebuilt
 * from the chat): the message views, how many were left out, and the core's own notes.
 */
export function rebuiltMessages(body) {
  const list = Array.isArray(body?.messages) ? body.messages : [];
  return {
    messages: list.map(messageView),
    messagesLeftOut: typeof body?.messagesLeftOut === 'number' ? body.messagesLeftOut : 0,
    exact: body?.exact === true,
  };
}

/** Everything the view shows, in order. `null` when the reply has no record (older replies). */
export function sentView(req) {
  if (!req || typeof req !== 'object') return null;
  const system = req.system ?? null;
  const rounds = Array.isArray(req.rounds) ? req.rounds : [];
  return {
    summary: summaryRows(req),
    options: optionsLines(req.options),
    system: system && {
      text: system.text ?? '',
      chars: system.chars ?? (system.text ?? '').length,
      parts: (system.parts ?? []).map((p) => `${p.label}: ${charsText(p.chars)}`),
      note: system.note ?? null,
      partial: Boolean(system.textTrimmed),
    },
    messages: (Array.isArray(req.messages) ? req.messages : []).map(messageView),
    messagesLeftOut: req.messagesLeftOut ?? 0,
    // Records since S1a keep a fingerprint instead of the list (`history`): the view asks the
    // core to rebuild the list (chat_request_body's `messages`).
    messagesPending: !Array.isArray(req.messages) && Boolean(req.history) && typeof req.history === 'object',
    messageCount: typeof req.history?.count === 'number' ? req.history.count : null,
    rounds: rounds.map((r, i) => roundView(r, i, rounds.length)),
    trimmed: req.trimmed ?? null,
  };
}
