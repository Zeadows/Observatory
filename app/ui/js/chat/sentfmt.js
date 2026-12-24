// "What was sent" (principle 9): the request record stored with a reply (`message.request`,
// see the 2d-3/4 section of docs/architecture/2026-12-09-phase2c-chat-contract.md) as plain
// lines for the view. Pure: no DOM, so it runs under `node --test`.

import { toolName } from './toolfmt.js';
import { isPluginTool, pluginResultText, visible } from './pluginfmt.js';
import { decisionLine } from './permfmt.js';
import { usedView } from './knowledgefmt.js';
import { memoryUsedView } from './memoryfmt.js';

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

/** Which server a record's request went to, for the lines that name it (stage 7: `api`). */
const serverOf = (req) => (req?.api === 'openai' ? 'your server' : 'Ollama');
const totalLabel = (server) => (server === 'Ollama' ? 'Ollama’s total' : 'The server’s total');

/**
 * What came back for one request round: [label, value] pairs (empty when nothing was recorded).
 * Your own server may leave its counts out; an answered request then says so.
 */
export function cameBackRows(r, server = 'Ollama') {
  const rows = [];
  if (typeof r.peerIp === 'string') {
    rows.push(['Connected IP', typeof r.approvedPeerIp === 'string'
      ? `${r.peerIp} (was ${r.approvedPeerIp} at approval)` : r.peerIp]);
  }
  if (r.doneReason) rows.push(['Done reason', `${DONE_REASON[r.doneReason] || r.doneReason} (${r.doneReason})`]);
  const missing = server !== 'Ollama' && r.finish === 'completed' ? 'Unavailable: your server did not report it' : null;
  if (typeof r.promptTokens === 'number') rows.push(['Prompt tokens', fmt(r.promptTokens)]);
  else if (missing) rows.push(['Prompt tokens', missing]);
  if (typeof r.cachedTokens === 'number') {
    rows.push(['Reused from the server’s cache', `${fmt(r.cachedTokens)}${typeof r.promptTokens === 'number' ? ` of ${fmt(r.promptTokens)}` : ''} prompt tokens`]);
  }
  if (typeof r.stablePrefix === 'boolean') rows.push(['Initial prompt and tools', r.stablePrefix ? 'Same as the first request' : 'Changed']);
  if (r.retired?.length) rows.push(['Retired file payloads', String(r.retired.length)]);
  if (typeof r.outputTokens === 'number') rows.push(['Output tokens', fmt(r.outputTokens)]);
  else if (missing) rows.push(['Output tokens', missing]);
  if (typeof r.promptEvalMs === 'number') rows.push(['Reading the prompt', msText(r.promptEvalMs)]);
  if (typeof r.evalMs === 'number') rows.push(['Writing the reply', msText(r.evalMs)]);
  if (typeof r.loadMs === 'number' && r.loadMs > 0) rows.push(['Loading the model', msText(r.loadMs)]);
  if (typeof r.ollamaTotalMs === 'number') rows.push([totalLabel(server), msText(r.ollamaTotalMs)]);
  if (typeof r.ms === 'number') rows.push(['Round trip', msText(r.ms)]);
  if (typeof r.firstTokenMs === 'number') rows.push(['First word after', msText(r.firstTokenMs)]);
  return rows;
}

const num = (v) => typeof v === 'number' && Number.isFinite(v);

/**
 * S5: the request's timeline, each step labelled 'measured' (Ollama's own timings, or the
 * app's clock for the first word and the round trip) or 'estimated' (worked out from the others
 * when Ollama did not report it). [{ label, value, how }].
 */
export function timelineRows(r, server = 'Ollama') {
  const rows = [];
  const add = (label, ms, how) => { if (num(ms) && ms >= 0) rows.push({ label, value: msText(ms), how }); };
  const waited = (r.retries ?? []).reduce((t, x) => t + (num(x.waitedMs) ? x.waitedMs : 0), 0);
  if (waited) add('Waiting to retry', waited, 'measured');
  if (num(r.loadMs) && r.loadMs > 0) add('Loading the model', r.loadMs, 'measured');
  let promptMs = r.promptEvalMs;
  let promptHow = 'measured';
  if (!num(promptMs) && num(r.ollamaTotalMs) && num(r.evalMs)) {
    promptMs = Math.max(0, r.ollamaTotalMs - (r.loadMs || 0) - r.evalMs);
    promptHow = 'estimated';
  }
  add('Reading the prompt', promptMs, promptHow);
  if (num(r.firstTokenMs)) add('First word after', r.firstTokenMs, 'measured');
  else if (num(promptMs)) add('First word after', (r.loadMs || 0) + promptMs + waited, 'estimated');
  add('Writing the reply', r.evalMs, 'measured');
  add(totalLabel(server), r.ollamaTotalMs, 'measured');
  add('Round trip', r.ms, 'measured');
  return rows;
}

/**
 * S5 (D16): the attempts behind one request when Ollama was busy or not answering at first.
 * Retries only happen before anything arrived, so no text or tool call is ever repeated.
 */
export function retryLines(r, server = 'Ollama') {
  const list = Array.isArray(r?.retries) ? r.retries : [];
  if (!list.length) return [];
  const lines = list.map((x) => `Attempt ${x.attempt ?? '?'} did not start (${x.error || `${server} did not answer`})`
    + `${num(x.waitedMs) && x.waitedMs > 0 ? `; tried again after ${msText(x.waitedMs)}` : ''}.`);
  // The last attempt as the round's own Delivery state has it (older rounds: by how it ended).
  const last = r.finish === 'failed' ? 'failed as well; Observatory stopped trying'
    : { notSent: 'was not sent', unconfirmed: 'got no answer' }[r.delivery] ?? 'went through';
  lines.push(`Attempt ${list.length + 1} ${last}.`);
  return lines;
}

/** Where the effective context came from (estimatefmt.js SOURCE_TEXT, shorter). */
const SOURCE_SHORT = {
  option: 'set in Settings',
  model: 'the model’s own setting',
  loaded: 'as Ollama loaded the model',
  default: 'Ollama’s default',
  server: 'as your server reports it',
  setting: 'the context length in Settings › Model',
};

/**
 * S5: the estimate made before sending against what Ollama counted: [label, value] pairs.
 * `promptTokens` is the first request's real count (or null).
 */
export function estimateRows(est, promptTokens, server = 'Ollama') {
  if (!est || typeof est !== 'object' || !num(est.tokens)) return [];
  const rows = [];
  const method = est.method === 'calibrated' ? 'calibrated from the previous reply' : 'about 4 characters per token';
  rows.push(['Estimated before sending', `about ${fmt(est.tokens)} tokens (${method})`]);
  if (num(promptTokens)) rows.push([`Counted by ${server}`, `${fmt(promptTokens)} tokens`]);
  if (num(est.reserve)) rows.push(['Kept for the reply', `${fmt(est.reserve)} tokens`]);
  if (num(est.effective)) {
    const trained = num(est.trained) && est.trained > est.effective ? `; the model supports up to ${fmt(est.trained)}` : '';
    rows.push(['Context', `${fmt(est.effective)} tokens (${server !== 'Ollama' && est.source === 'default' ? 'assumed; your server did not report its own' : SOURCE_SHORT[est.source] ?? 'source unknown'}${trained})`]);
  }
  return rows;
}

/** S5: the warning when Ollama read far fewer tokens than estimated, or null. */
export function truncationText(flag, server = 'Ollama') {
  if (!flag || typeof flag !== 'object') return null;
  return `Possible truncation: ${server} read ${fmt(flag.evaluated)} tokens, far fewer than the ${fmt(flag.estimated)} estimated `
    + 'before sending. Part of this request may have been left out (cut from the start). ' + (server === 'Ollama' ? 'Check the context size in Settings.' : 'Check the context size your server was started with.');
}

function tokenBreakdownRows(breakdown) {
  return [
    ['system', 'System instructions'], ['instructions', 'Your custom instructions'], ['tools', 'Tool definitions'],
    ['history', 'History'], ['workspace', 'Workspace context'], ['knowledge', 'Knowledge passages'], ['memory', 'Notes from memory'],
    ['attachments', 'Attachments'], ['skills', 'Skills'], ['template', 'Message formatting'],
  ].filter(([key]) => num(breakdown?.[key])).map(([key, label]) => [label, fmt(breakdown[key])]);
}

/** S5: the summaries sent in place of older messages: [{ line, text }]. */
export function summaryLines(list, delivery = 'answered') {
  return (Array.isArray(list) ? list : []).filter((s) => s && typeof s === 'object').map((s) => {
    const n = num(s.count) ? s.count : (num(s.lastIndex) && num(s.firstIndex) ? s.lastIndex - s.firstIndex + 1 : null);
    return {
      line: `Summary of messages ${num(s.firstIndex) ? s.firstIndex + 1 : '?'}–${num(s.lastIndex) ? s.lastIndex + 1 : '?'}`
        + ` ${sentWords(delivery).past} instead of ${n === null ? 'the originals' : `those ${fmt(n)} messages`} · ${charsText(s.chars ?? (s.text ?? '').length)}`,
      text: typeof s.text === 'string' ? s.text : '',
      ...(s.compaction && {
        compaction: {
          automatic: s.compaction.automatic === true,
          instructions: s.compaction.instructions,
          usage: cameBackRows(s.compaction),
          tokenBreakdown: tokenBreakdownRows(s.compaction.tokenBreakdown),
        },
      }),
    };
  });
}

export function agentStopText(stop) {
  return {
    stepLimit: 'Step limit reached', budget: 'Tool budget exhausted', outOfSteps: 'Out of steps',
    repeats: 'Stopped after repeated tool calls', corrections: 'Tool correction limit reached',
    maxTokens: 'Reply cut off at the token limit', contextFull: 'Reply cut off because the context filled',
    stopped: 'Stopped', failed: 'Run failed',
    testsFailed: 'Tests failed', verified: 'Verified', partial: 'Partially verified', notVerified: 'Not verified',
  }[stop];
}

/**
 * Review (2026-12-17): how far the request got, from Rust's one record (`delivery`): refused or
 * stopped before sending, tried with no answer, or answered. Older records only say whether a
 * connection was tried: one with counts back from Ollama arrived; for any other it is 'unknown'
 * (final review F8: also when the record doesn't even say a connection was tried).
 */
export function deliveryOf(req) {
  if (DELIVERY_ORDER.includes(req.delivery)) return req.delivery;
  if (req.requestAttempted === false) return 'notSent';
  const rounds = Array.isArray(req.rounds) ? req.rounds : [];
  // A record for this PC keeps it per request round only; the reply's is the furthest one got.
  const per = rounds.map((r) => DELIVERY_ORDER.indexOf(r?.delivery)).filter((i) => i >= 0);
  if (per.length) return DELIVERY_ORDER[Math.max(...per)];
  return rounds.some(answeredEvidence) ? 'answered' : 'unknown';
}

/** An older round shows Ollama answered: counts came back, or it finished with an answer. */
function answeredEvidence(r) {
  return Boolean(num(r?.promptTokens) || num(r?.outputTokens) || r?.finish === 'completed' || r?.finish === 'length limit');
}

/**
 * Final review F8: how far one request round got. Rust records it per round, so a later round
 * that was refused or got no answer says so even when an earlier one was answered. A record
 * without it: a single round shares the reply's state; in a longer one, a round with counts
 * back or an answered finish was answered and any other is 'unknown' (never "sent" without
 * evidence).
 */
export function roundDeliveryOf(round, replyDelivery, total) {
  if (DELIVERY_ORDER.includes(round?.delivery)) return round.delivery;
  if (total <= 1) return replyDelivery;
  if (replyDelivery === 'notSent') return 'notSent';
  return answeredEvidence(round) ? 'answered' : 'unknown';
}

const DELIVERY_ORDER = ['notSent', 'unconfirmed', 'answered'];

/**
 * The words every "sent" line uses, from the one Delivery state, so no line says "Sent" for a
 * request that was not sent or got no answer: those say what the request included instead.
 */
export function sentWords(delivery) {
  return delivery === 'answered'
    ? { verb: 'Sent', past: 'sent' }
    : { verb: 'Included', past: 'included' };
}

/** The header facts: [label, value] pairs. */
export function summaryRows(req) {
  const rows = [['Model', req.model || '?']];
  if (serverOf(req) !== 'Ollama') rows.push(['Server', 'Your own server, through the OpenAI chat API']);
  const delivery = deliveryOf(req);
  if (typeof req.destination === 'string') {
    rows.push({
      notSent: ['Would have gone to', `${req.destination} · not sent`],
      unconfirmed: ['Tried to send to', `${req.destination} · no answer came, so it may not have arrived`],
      answered: ['Sent to', req.destination],
      unknown: ['Tried to send to', `${req.destination} · this older record doesn’t say whether it arrived`],
    }[delivery]);
  } else if (delivery !== 'answered') {
    // A request for this PC: say it too, since the lines below then say "Included", not "Sent".
    rows.push(['Delivery', {
      notSent: 'Not sent',
      unconfirmed: 'No answer came, so it may not have arrived',
      unknown: 'This older record doesn’t say whether it arrived',
    }[delivery]]);
  }
  // Review step 1: what you chose for messages written for another machine.
  const history = req.historyChoice;
  if (history && typeof history === 'object') {
    rows.push(['Earlier messages', history.choice === 'quick'
      ? `${fmt(history.withheld)} not sent: each quick ask starts fresh`
      : history.choice === 'fresh'
      ? `${fmt(history.withheld)} not sent: they were for another computer, and you chose Start fresh`
      : {
        notSent: 'Included, as you chose, but this request was not sent',
        unconfirmed: 'Included, as you chose (they were for another computer), but the request may not have arrived',
        answered: 'Sent, as you chose: they were for another computer',
        unknown: 'Included, as you chose (they were for another computer), but the request may not have arrived',
      }[delivery]]);
  }
  const modeLabels = { manual: 'Manual', 'accept-edits': 'Accept edits', plan: 'Plan', auto: 'Auto', bypass: 'Bypass permissions' };
  const effortLabels = { low: 'Low', medium: 'Medium', high: 'High' };
  const agent = req.agent;
  if (agent?.bundle) {
    rows.push(['Permission mode', modeLabels[agent.mode] ?? 'Coding']);
    rows.push(['Effort', effortLabels[agent.bundle.effort] ?? '—']);
    rows.push(['Agent steps', fmt(agent.stepsUsed) + ' of ' + fmt(agent.bundle.steps)]);
    const end = agentStopText(agent.stop);
    if (end) rows.push(['Run ended', end]);
  } else {
    rows.push(['Mode', req.mode === 'developer' ? 'Developer (Coding tools in your folders)' : 'Chat (no file tools)']);
  }
  const graded = effortLabels[req.rounds?.[0]?.think];
  rows.push(['Thinking', graded ?? (req.think === null || req.think === undefined ? 'Not supported by this model' : req.think ? 'On' : 'Off')]);
  if (req.contextLimit) rows.push(['Memory (context)', `${fmt(req.contextLimit)} tokens`]);
  const rounds = Array.isArray(req.rounds) ? req.rounds.length : 0;
  const requests = rounds === 1 ? '1 (no tools used)' : `${fmt(rounds)} (tools were used in between)`;
  // Each attempt Ollama answered (a "busy" answer that was retried is one more).
  const answered = (Array.isArray(req.rounds) ? req.rounds : []).reduce((n, r) => n + (num(r?.answeredAttempts) ? r.answeredAttempts : 0), 0);
  const counted = Array.isArray(req.rounds) && req.rounds.some((r) => num(r?.answeredAttempts));
  rows.push(['Requests', counted && answered !== rounds ? `${requests} · ${serverOf(req)} answered ${fmt(answered)}` : requests]);
  if (typeof req.totalMs === 'number') rows.push(['Total time', msText(req.totalMs)]);
  if (req.gpuEnergy) {
    const { wattHours, cost } = req.gpuEnergy;
    rows.push(['GPU energy estimate', Number.isFinite(wattHours)
      ? wattHours.toLocaleString(undefined, { maximumSignificantDigits: 3 }) + ' Wh (whole GPU)'
      : 'Not available']);
    if (Number.isFinite(cost)) rows.push(['Estimated electricity cost', cost.toLocaleString(undefined, { maximumSignificantDigits: 3 }) + ' at your saved rate']);
  }
  rows.push(...toolUseRows(req.tools));
  return rows;
}

const STOPPED = {
  budget: 'the lookup limit was reached',
  repeats: 'the same lookup was asked for again',
  corrections: 'too many tool calls could not run',
};
const THINKING = { off: 'off', on: 'every step', plan: 'first step only', recover: 'start and recovery', review: 'start and review' };

/** H1: the tool profile, the corrections sent and why lookups stopped ([label, value] rows). */
export function toolUseRows(tools) {
  if (!tools || typeof tools !== 'object') return [];
  const rows = [];
  const overridden = Array.isArray(tools.overridden) && tools.overridden.length ? ' (changed by you)' : '';
  rows.push(['Tool profile', `${tools.profile ?? '?'}${overridden} · thinking ${THINKING[tools.thinking] ?? tools.thinking ?? '?'}`
    + ` · ${fmt(tools.budget ?? 0)} lookups per reply`]);
  if (typeof tools.lookupsUsed === 'number') rows.push(['Lookups used', `${fmt(tools.lookupsUsed)} of ${fmt(tools.budget ?? 0)}`]);
  // H2: change calls in this reply (made or refused) against the reply's change limit.
  if (typeof tools.commandsUsed === 'number') rows.push(['Command calls', `${fmt(tools.commandsUsed)} of ${fmt(tools.commandsMax ?? 0)}`]);
  if (typeof tools.changesUsed === 'number') rows.push(['Change calls', `${fmt(tools.changesUsed)} of ${fmt(tools.changesMax ?? 0)}`]);
  const fixes = Array.isArray(tools.corrections) ? tools.corrections : [];
  if (fixes.length) {
    rows.push(['Corrections sent', fixes.map((c) => `${c.tool ?? '?'}: ${c.text ?? ''}`).join(' | ')]);
  }
  if (tools.stopped) rows.push(['Lookups stopped', STOPPED[tools.stopped] ?? tools.stopped]);
  return rows;
}

/**
 * One stored message and what the model got for it. `delivery` (deliveryOf) decides whether
 * its line says "Sent" or only "Included"; a message left out always says "Not sent".
 */
export function messageView(m, index, delivery = 'answered') {
  const words = sentWords(delivery);
  const who = m.role === 'user' ? 'You' : m.role === 'assistant' ? 'Model' : m.role || '?';
  const out = { who, index, sent: !m.skipped, line: '', details: [], files: [] };
  if (m.skipped) {
    // Rust's reason for a summarised message already starts "not sent: ".
    out.line = `Not sent: ${String(m.skipped).replace(/^not sent: /, '')}.`;
    return out;
  }
  if (m.same) out.line = `${words.verb} as written · ${charsText(m.chars)}`;
  else {
    out.line = `${words.verb} with changes · ${charsText(m.chars)} (your text: ${charsText(m.ownChars ?? 0)})`;
    if (m.sentHead) out.details.push(`It starts: ${m.sentHead}${(m.chars ?? 0) > m.sentHead.length ? '…' : ''}`);
  }
  if (m.note) out.details.push(m.note.charAt(0).toUpperCase() + m.note.slice(1) + '.');
  if (m.images) out.details.push(`${fmt(m.images)} image${m.images === 1 ? '' : 's'} ${words.past} as pictures.`);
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
      out.files.push({ name: f.name || 'file', line: f.sent ? `${words.verb}: ${f.sent}` : 'Attached', head: null });
    }
  }
  return out;
}

/** One request round: what was offered, what the model asked for, what came back. */
export function roundView(r, i, total, delivery = 'answered', server = 'Ollama') {
  const offered = r.toolsOffered ?? [];
  const lines = [];
  lines.push(offered.length ? `Tools offered: ${offered.join(', ')}` : 'No tools offered: the model had to answer.');
  if (r.extraMessages) lines.push(`Also ${sentWords(delivery).past}: ${fmt(r.extraMessages)} message${r.extraMessages === 1 ? '' : 's'} from earlier lookups in this reply.`);
  if (typeof r.think === 'boolean') lines.push(`Thinking for this request: ${r.think ? 'on' : 'off'}.`);
  if (['low', 'medium', 'high'].includes(r.think)) lines.push(`Thinking for this request: ${r.think}.`);
  const attempts = r.workspaceContextAttempts ?? [];
  if (attempts.some((a) => a.included) && attempts.some((a) => !a.included)) {
    const included = attempts.filter((a) => a.included).map((a) => a.attempt).join(', ');
    lines.push(`Workspace context went with ${included.includes(',') ? 'attempts' : 'attempt'} ${included}. The last attempt omitted it.`);
  }
  const timing = [];
  if (typeof r.ms === 'number') timing.push(`took ${msText(r.ms)}`);
  if (typeof r.firstTokenMs === 'number') timing.push(`first token after ${msText(r.firstTokenMs)}`);
  if (typeof r.loadMs === 'number' && r.loadMs > 0) timing.push(`model load ${msText(r.loadMs)}`);
  if (typeof r.promptTokens === 'number') timing.push(`${fmt(r.promptTokens)} tokens in`);
  if (typeof r.outputTokens === 'number') timing.push(`${fmt(r.outputTokens)} out`);
  const calls = (r.toolCalls ?? []).map((c) => ({
    name: c.name === 'load_skill' ? 'Load skill' : toolName(c.name),
    args: c.args === null || c.args === undefined ? '' : isPluginTool(c.name) ? visible(JSON.stringify(c.args)) : JSON.stringify(c.args),
  }));
  const results = (r.results ?? []).map((x) => {
    const what = x.skill !== undefined ? `Skill ${x.skill}` : x.plugin ? pluginResultText(x.plugin) : toolName(x.tool);
    const status = x.status === 'loaded' || x.status === 'done' ? 'returned'
      : x.status === 'not run' ? 'not run (limit)'
        // H1: the call didn't fit and the model was told how to fix it, or it repeated one.
        : x.status === 'corrected' ? 'not run: corrected'
          : x.status === 'repeat' ? 'not run: same call as before' : 'refused';
    // H2: a change says what it did and where its checkpoint is.
    const c = x.change && typeof x.change === 'object' ? x.change : null;
    const changeText = c
      ? ` · ${c.applied ? 'changed' : 'not changed'} ${c.path ?? ''}${c.diff ? ` (+${c.diff.added ?? 0} −${c.diff.removed ?? 0})` : ''}`
        + (c.applied && Array.isArray(c.steps) && c.steps.length ? ` · checkpoint step ${c.steps.join(', ')}` : '')
      : '';
    return {
      // D20: a plug-in call says how it ended itself.
      line: x.plugin ? `${what} · ${charsText(x.chars ?? 0)} given to the model`
        : `${what}: ${status} · ${charsText(x.chars ?? 0)}${changeText}`,
      head: x.head ?? null,
      change: c,
      lookupId: x.lookupId ?? null,
      skill: x.skill ?? null,
    };
  });
  const timeKeys = new Set(['Reading the prompt', 'Writing the reply', 'Loading the model', totalLabel(server), 'Round trip', 'First word after']);
  return {
    // S5: tokens and done reason here; the timings go in `timeline`, labelled measured or estimated.
    cameBackCounts: cameBackRows(r, server).filter(([k]) => !timeKeys.has(k)),
    timeline: timelineRows(r, server),
    retries: retryLines(r, server),
    tokenBreakdown: tokenBreakdownRows(r.tokenBreakdown),
    title: total > 1 ? `Request ${i + 1} of ${total}` : 'The request',
    finish: r.finish === 'completed' && calls.length ? 'asked for tools' : FINISH[r.finish] || r.finish || '',
    lines,
    timing: timing.join(' · '),
    cameBack: cameBackRows(r, server),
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
export function rebuiltMessages(body, delivery = 'answered') {
  const list = Array.isArray(body?.messages) ? body.messages : [];
  return {
    messages: list.map((m, i) => messageView(m, i, delivery)),
    messagesLeftOut: typeof body?.messagesLeftOut === 'number' ? body.messagesLeftOut : 0,
    exact: body?.exact === true,
  };
}

function verificationRows(records, commands) {
  const byId = new Map((Array.isArray(commands) ? commands : []).map((command) => [command.id, command]));
  return (Array.isArray(records) ? records : []).filter((step) => step && typeof step === 'object').map((step) => {
    const kind = step.kind === 'review' ? 'Diff review' : step.kind === 'codeCheck' ? 'Fast code check' : 'Project test';
    const lookupId = step.lookupId ?? step.result?.lookupId ?? null;
    return {
      title: step.project ? kind + ' · ' + step.project : kind,
      summary: step.summary ?? step.result?.head ?? '',
      lookupId,
      command: lookupId ? byId.get(lookupId) ?? null : null,
    };
  });
}

/** Everything the view shows, in order. `null` when the reply has no record (older replies). */
export function sentView(req) {
  if (!req || typeof req !== 'object') return null;
  const system = req.system ?? null;
  const rounds = Array.isArray(req.rounds) ? req.rounds : [];
  const workspace = req.workspaceContext;
  const delivery = deliveryOf(req);
  const server = serverOf(req);
  const allRemoved = rounds.length > 0 && rounds.every((round) => round.workspaceContextRemoved
    && !round.workspaceContextAttempts?.some((attempt) => attempt.included));
  return {
    server,
    // The one Delivery state every "sent" word below comes from (the view reads it too).
    delivery,
    sentWords: sentWords(delivery),
    summary: summaryRows(req),
    options: optionsLines(req.options),
    system: system && {
      text: system.text ?? '',
      chars: system.chars ?? (system.text ?? '').length,
      parts: (system.parts ?? []).map((p) => `${p.label}: ${charsText(p.chars)}`),
      note: system.note ?? null,
      partial: Boolean(system.textTrimmed),
    },
    messages: (Array.isArray(req.messages) ? req.messages : []).map((m, i) => messageView(m, i, delivery)),
    messagesLeftOut: req.messagesLeftOut ?? 0,
    // Records since S1a keep a fingerprint instead of the list (`history`): the view asks the
    // core to rebuild the list (chat_request_body's `messages`).
    messagesPending: !Array.isArray(req.messages) && Boolean(req.history) && typeof req.history === 'object',
    messageCount: typeof req.history?.count === 'number' ? req.history.count : null,
    // F8: each round by its own state, so a later refused request never says "sent".
    rounds: rounds.map((r, i) => roundView(r, i, rounds.length, roundDeliveryOf(r, delivery, rounds.length), server)),
    verification: verificationRows(req.agent?.verification, req.commands),
    workspaceContext: workspace?.message && allRemoved
      ? { note: 'Workspace context was omitted after Read access was revoked.' }
      : workspace ?? null,
    knowledge: usedView(req.knowledge), // S16
    memory: memoryUsedView(req.memory), // H7
    trimmed: req.trimmed ?? null,
    // S5
    estimate: estimateRows(req.estimate, rounds[0]?.promptTokens ?? null, server),
    truncation: truncationText(req.possibleTruncation, server),
    summaries: summaryLines(req.summaries, delivery),
    compaction: req.compaction ?? null,
  };
}
