// The reply being written, reduced from the `onEvent` channel of chat_send / chat_edit /
// chat_regenerate (see docs/architecture/2026-12-09-phase2c-chat-contract.md, "The stream").
// Pure: no DOM, no timers, so it runs under `node --test`.
//
// Phases: 'waiting' (sent, nothing back yet) → 'reasoning' (thinking text only) → 'writing'
// (answer text) → 'finished' (turn_finished seen, waiting for the save) → 'saved' (the stored
// message arrived and is the truth), 'notSaved' (the core said why it could not save it) or
// 'interrupted' (nothing arrived).

import { pausedText } from './askfmt.js';
import { pendingCheckText } from './verifyfmt.js';

/** A fresh turn. `now` is a millisecond clock reading, used only for time to first token. */
export function newTurn(now = 0) {
  return {
    phase: 'waiting',
    chatId: null,
    assistantId: null,
    userMessage: null,
    replacedId: null,
    summary: null,
    content: '',
    thinking: '',
    stats: null,
    reason: null,
    error: null,
    notice: null,
    agentPhase: null,
    startedAt: now,
    firstTokenAt: null,
    saved: null,
    saveError: null,
    unsaved: null,
    skills: [],
    lookups: [],
    retries: [],
    overflow: null,
    versions: null, // S6a: the chat's versions map, from `start` and `saved` (versionfmt.js)
  };
}

/**
 * Applies one channel message to `turn` (mutated and returned as `changed`).
 * Returns the parts the view must update ('retry' only changes 'status'): a Set of 'start' | 'text' | 'thinking' | 'status' |
 * 'finished' | 'saved' | 'saveFailed' | 'tools'. Unknown event types change nothing. 'skill' and 'lookup' (2d-3/4)
 * add a chip record; a lookup arrives twice with the same id (running, then done) and is
 * replaced in place.
 */
export function applyEvent(turn, ev, now = 0) {
  const changed = new Set();
  if (!ev || typeof ev !== 'object') return changed;
  const firstToken = () => {
    if (turn.firstTokenAt === null) turn.firstTokenAt = now;
  };
  switch (ev.type) {
    case 'start':
      turn.chatId = ev.chat?.id ?? turn.chatId;
      turn.summary = ev.chat ?? null;
      turn.userMessage = ev.userMessage ?? null;
      turn.replacedId = ev.replacedId ?? null;
      turn.assistantId = ev.assistantId ?? null;
      if (ev.versions && typeof ev.versions === 'object') turn.versions = ev.versions;
      changed.add('start');
      break;
    case 'turn_started':
      if (turn.startingPlugin) {
        turn.startingPlugin = null;
        changed.add('status');
      }
      break;
    // D20: the plug-ins this chat uses start before the first request.
    case 'plugin_start':
      turn.startingPlugin = ev.name || 'a plug-in';
      changed.add('status');
      break;
    case 'plugin_note':
      turn.pluginNote = ev.note ?? null;
      changed.add('status');
      break;
    case 'compacting':
      turn.compacting = true;
      changed.add('status');
      break;
    case 'compaction':
      turn.compacting = false;
      turn.compactionNote = ev.note ?? null;
      changed.add('compaction');
      changed.add('status');
      break;
    case 'game_pause':
      turn.gamePaused = ev.paused === true;
      changed.add('status');
      break;
    case 'agent_phase':
      turn.agentPhase = ev.phase;
      changed.add('status');
      break;
    case 'reasoning_delta':
      if (!ev.text) break;
      firstToken();
      turn.thinking += ev.text;
      if (turn.phase === 'waiting') {
        turn.phase = 'reasoning';
        changed.add('status');
      }
      if (turn.notice) {
        turn.notice = null;
        changed.add('status');
      }
      changed.add('thinking');
      break;
    case 'text_delta':
      if (!ev.text) break;
      firstToken();
      turn.content += ev.text;
      if (turn.phase === 'waiting' || turn.phase === 'reasoning') {
        turn.phase = 'writing';
        changed.add('status');
      }
      if (turn.notice) {
        turn.notice = null;
        changed.add('status');
      }
      changed.add('text');
      break;
    case 'round_rewind':
      turn.content = turn.content.slice(0, ev.textChars);
      turn.thinking = turn.thinking.slice(0, ev.thinkingChars);
      turn.phase = 'waiting';
      changed.add('text');
      changed.add('thinking');
      changed.add('status');
      break;
    case 'skill':
      if (!ev.skill || typeof ev.skill !== 'object') break;
      // Where in the text this happened, so the reply reads in order (timelinefmt.js).
      turn.skills.push({ ...ev.skill, textAt: turn.content.length });
      changed.add('tools');
      break;
    case 'lookup': {
      const l = ev.lookup;
      if (!l || typeof l !== 'object') break;
      const i = turn.lookups.findIndex((x) => x.id === l.id);
      if (i >= 0) turn.lookups[i] = { ...l, textAt: turn.lookups[i].textAt };
      else turn.lookups.push({ ...l, textAt: turn.content.length });
      changed.add('tools');
      break;
    }
    case 'usage':
      turn.stats = ev.stats ?? turn.stats;
      break;
    case 'retry':
      // S5 (D16): Ollama is busy or not answering yet; the core waits and tries again (at
      // most 3 attempts, only before anything arrived). Shown with Cancel; nothing is lost.
      // The core's event fields are snake_case like every ChatEvent (pinned by a Rust test).
      turn.retries.push({ attempt: ev.attempt ?? null, maxAttempts: ev.max_attempts ?? null, waitMs: ev.wait_ms ?? null });
      turn.notice = ev.message || 'Ollama is busy, retrying…';
      changed.add('status');
      break;
    case 'error':
      // Older cores sent a retryable error as a pause; S5 sends 'retry' instead and every
      // error ends the reply. `overflow` (S5) means Ollama refused a chat too long to fit.
      if (ev.retryable) turn.notice = ev.message || 'Ollama is busy. Trying again…';
      else turn.error = ev.message || 'The model stopped with an error.';
      if (ev.overflow && typeof ev.overflow === 'object') turn.overflow = ev.overflow;
      changed.add('status');
      break;
    case 'turn_finished':
      turn.reason = ev.reason ?? 'completed';
      turn.stats = ev.stats ?? turn.stats;
      turn.notice = null;
      if (turn.reason === 'failed' && !turn.error) turn.error = 'The reply failed.';
      if (turn.phase !== 'saved') turn.phase = 'finished';
      changed.add('status');
      changed.add('finished');
      break;
    case 'saved':
      turn.saved = ev.message ?? null;
      turn.summary = ev.chat ?? turn.summary;
      if (ev.versions && typeof ev.versions === 'object') turn.versions = ev.versions;
      turn.phase = 'saved';
      changed.add('saved');
      break;
    case 'save_failed':
      // S1a: the reply was written but could not be saved (disk full, file refused). The page
      // keeps the reply it has and says why, instead of waiting and showing "interrupted".
      turn.saveError = ev.reason || 'This reply could not be saved.';
      turn.unsaved = ev.message && typeof ev.message === 'object' ? ev.message : null;
      turn.phase = 'notSaved';
      changed.add('saveFailed');
      break;
    default:
      break;
  }
  return changed;
}

/** True while the reply can still change (Stop applies). */
export function isLive(turn) {
  return turn.phase === 'waiting' || turn.phase === 'reasoning' || turn.phase === 'writing';
}

/** Milliseconds from sending to the first text or reasoning, measured in the UI, or null. */
export function measuredFirstToken(turn) {
  return turn.firstTokenAt === null ? null : Math.max(0, turn.firstTokenAt - turn.startedAt);
}

/**
 * The reply as an AssistantMsg-shaped object while there is no stored one: during the stream,
 * and when the save never arrives (`interrupted`).
 */
export function liveMessage(turn, { model = null, interrupted = false } = {}) {
  return {
    id: turn.assistantId,
    role: 'assistant',
    content: turn.content,
    thinking: turn.thinking,
    model,
    stopped: turn.reason === 'cancelled',
    error: turn.error,
    ...(turn.overflow ? { errorKind: 'context_overflow', errorDetail: turn.overflow } : {}),
    stats: turn.stats,
    interrupted,
    ...(turn.pluginNote ? { pluginNote: turn.pluginNote } : {}),
    ...(turn.skills.length ? { skills: turn.skills } : {}),
    ...(turn.lookups.length ? { lookups: turn.lookups.filter((l) => l.status !== 'running' && l.status !== 'asking') } : {}),
  };
}

/**
 * The reply to show when the core could not save it (`save_failed`): the message the core
 * built (or the live one), marked `notSaved` with the reason. It is not stored, so it carries
 * no `createdAt` (the self-test's "stored" mark) and no request record ("What was sent" is
 * rebuilt from the saved chat, which does not have this reply).
 */
export function unsavedMessage(turn, { model = null } = {}) {
  const base = turn.unsaved ? { ...turn.unsaved } : liveMessage(turn, { model });
  delete base.createdAt;
  delete base.request;
  return { ...base, interrupted: false, notSaved: turn.saveError || 'This reply could not be saved.' };
}

/**
 * One-line status under a reply that has no answer text yet. With reasoning hidden (the
 * "Show reasoning" setting, off by default as in LOCAL) the thinking phase says so instead.
 */
export function liveStatusText(turn, { stopping = false, showReasoning = true } = {}) {
  if (stopping) return 'Stopping…';
  if (turn.notice) return turn.notice;
  // The reply is paused on a step waiting for Allow or Deny (its card and the approval bar).
  const asking = turn.lookups?.find((l) => l.status === 'asking');
  if (asking) {
    const unchecked = pendingCheckText(asking);
    return unchecked ? `${pausedText(asking)} · ${unchecked}` : pausedText(asking);
  }
  if (turn.gamePaused) return 'Paused for Game mode';
  if (turn.agentPhase === 'verify') return 'Verifying changes';
  if (turn.agentPhase === 'plan' && turn.phase === 'waiting') return 'Planning';
  if (turn.phase === 'reasoning') {
    // With reasoning shown, the reasoning block above says it already.
    return showReasoning ? '' : 'Thinking (hidden; choose Thinking or Verbose in Settings to see it)';
  }
  if (turn.phase === 'waiting' && turn.startingPlugin) return `Starting the plug-in ${turn.startingPlugin}…`;
  if (turn.phase === 'waiting') return 'Waiting for the model';
  return '';
}
