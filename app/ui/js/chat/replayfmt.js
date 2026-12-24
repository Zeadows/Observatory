// S15: a saved agent reply as a timeline of steps, for replay. Built only from what was saved:
// the reply (its text, thinking, steps, checks), its request record (each request, the tools it
// called, the permission decisions) and its Undo records. Nothing here can run anything.
// Pure: runs under `node --test`.
//
// Each request in the record says how long the reply's text and thinking were when it ended
// (`textTo`, `thinkingTo`). Replies saved before that have no such marks: their steps still know
// their place in the text (`textAt`), and the thinking is shown once, at the start.

import { toolName, lookupChipText, lookupRefused } from './toolfmt.js';
import { changeChipText, changeState } from './difffmt.js';
import { pluginResultText } from './pluginfmt.js';
import { replyTimeline } from './timelinefmt.js';
import { answerWithSeparateCheckLine } from './verifyfmt.js';
import { agentStopText, msText } from './sentfmt.js';
import { answerWords } from './permfmt.js';

const replayList = (v) => (Array.isArray(v) ? v : []);

/** The approval before a step: { kind: 'approval', … }, or null when it wasn't asked. */
function replayApproval(lookup, decision) {
  const asked = decision?.decision ?? lookup?.permission?.decision;
  const answer = decision?.answer ?? null;
  if (asked !== 'ask' && !answer) return null;
  const said = answerWords(answer)
    ?? (lookupRefused(lookup) ? 'it was not allowed (the answer itself was not recorded)' : 'it was allowed (the answer itself was not recorded)');
  return {
    kind: 'approval',
    title: `Asked before: ${lookup?.command ? 'Run command' : lookup?.tool ? toolName(lookup.tool, lookup.plugin) : 'a tool'}`,
    text: `${said[0].toUpperCase()}${said.slice(1)}.`,
    reason: String(decision?.reason ?? lookup?.permission?.reason ?? ''),
  };
}

function replayTool(lookup, undo) {
  if (lookup?.command) {
    return { kind: 'command', title: lookupChipText(lookup), lookup, refused: lookupRefused(lookup) };
  }
  if (lookup?.change) {
    const state = changeState(lookup);
    const title = changeChipText(lookup, lookupChipText(lookup));
    let note = '';
    if (state === 'undone') note = 'This change was undone later.';
    else if (state === 'partly') note = 'Part of this change was undone later.';
    else if (state === 'applied' && undo?.state === 'gone') note = 'Its Undo record was cleaned up, so it can’t be undone here.';
    return { kind: 'change', title, lookup, refused: state === 'refused', note };
  }
  // A plug-in's step (D20) says how its call ended.
  return { kind: 'tool', title: lookupChipText(lookup), lookup, refused: lookupRefused(lookup), ...(lookup?.plugin ? { note: `${pluginResultText(lookup.plugin)}.` } : {}) };
}

function replaySkill(skill) {
  return { kind: 'skill', title: `Skill: ${skill?.name ?? '?'}${skill?.status === 'loaded' ? '' : ' (not loaded)'}`, skill };
}

/** A check's words: its own summary, or how its command ended. */
function replayCheck(check, lookups) {
  const ran = check?.lookupId ? lookups.find((l) => l?.id === check.lookupId) : null;
  const what = { codeCheck: 'Fast code check', test: 'Project test', review: 'Review of the changes' }[check?.kind] ?? 'Check';
  return `${what}: ${check?.summary ?? (ran ? lookupChipText(ran) : check?.result?.status ?? 'recorded')}`;
}

/**
 * The reply as { steps, notes }. A step is { kind, title, … }: `start`, `thinking` and `text`
 * (`text`), `approval` (`text`, `reason`), `tool` / `change` / `command` (`lookup`, `refused`,
 * `note`), `skill` (`skill`), `note` (`text`), `checks` (`lines`) and `end` (`text`).
 * `notes` says, in plain words, what the saved record leaves out.
 * `undo` is chat_replay's: { state: 'none' | 'ok' | 'gone' | 'damaged', steps, error? }.
 */
export function replaySteps(message, undo = null) {
  const msg = message && typeof message === 'object' ? message : {};
  const request = msg.request && typeof msg.request === 'object' ? msg.request : null;
  const rounds = replayList(request?.rounds);
  const lookups = replayList(msg.lookups).filter((l) => l && typeof l === 'object');
  const skills = replayList(msg.skills).filter((s) => s && typeof s === 'object');
  const content = answerWithSeparateCheckLine(msg);
  const thinking = typeof msg.thinking === 'string' ? msg.thinking : '';
  const steps = [];
  const notes = [];
  const decisions = new Map();
  for (const round of rounds) {
    for (const p of replayList(round?.permissions)) if (p?.lookupId) decisions.set(p.lookupId, p);
  }

  const push = (kind, text, title) => { if (text.trim()) steps.push({ kind, title, text: text.trim() }); };
  const pushLookup = (l) => {
    const asked = replayApproval(l, decisions.get(l.id));
    if (asked) steps.push(asked);
    steps.push(replayTool(l, undo));
  };

  steps.push({
    kind: 'start',
    title: 'Question sent',
    text: [msg.model ? `Model: ${msg.model}` : '', rounds.length ? `${rounds.length} request${rounds.length === 1 ? '' : 's'} in all` : '']
      .filter(Boolean).join(' · '),
  });

  const marked = rounds.length > 0
    && (rounds.every((r) => Number.isInteger(r?.textTo) && Number.isInteger(r?.thinkingTo))
      || (rounds.length === 1 && !lookups.length && !skills.length));
  if (marked) {
    const leftLookups = new Set(lookups);
    const leftSkills = new Set(skills);
    let textAt = 0;
    let thinkingAt = 0;
    rounds.forEach((round, i) => {
      const last = i === rounds.length - 1;
      const textTo = last ? content.length : Math.max(textAt, Math.min(content.length, round.textTo));
      const thinkingTo = last ? thinking.length : Math.max(thinkingAt, Math.min(thinking.length, round.thinkingTo));
      const retries = replayList(round?.retries).length;
      if (retries) {
        steps.push({ kind: 'note', title: 'Sent again', text: `Request ${i + 1} was sent again ${retries === 1 ? 'once' : `${retries} times`} before it started.` });
      }
      push('thinking', thinking.slice(thinkingAt, thinkingTo), 'Thinking');
      push('text', content.slice(textAt, textTo), 'Wrote text');
      textAt = textTo;
      thinkingAt = thinkingTo;
      for (const result of replayList(round?.results)) {
        const lookup = result?.lookupId ? lookups.find((l) => l.id === result.lookupId) : null;
        const skill = result?.skill ? [...leftSkills].find((s) => s.name === result.skill) : null;
        if (lookup && leftLookups.delete(lookup)) pushLookup(lookup);
        else if (skill && leftSkills.delete(skill)) steps.push(replaySkill(skill));
        else if (result?.limit) steps.push({ kind: 'note', title: `Not run: ${result.tool ? toolName(result.tool, result.plugin) : 'a tool call'}`, text: String(result.head ?? result.limit) });
      }
      // Steps Observatory ran itself (a scheduled test, a code check) aren't in a request's
      // results; their place in the text says which request they followed.
      const until = last ? Infinity : textTo;
      for (const l of [...leftLookups]) {
        const at = Number.isInteger(l.textAt) ? l.textAt : Infinity;
        const later = rounds.slice(i + 1).some((r) => replayList(r?.results).some((x) => x?.lookupId === l.id));
        if (!later && at <= until && leftLookups.delete(l)) pushLookup(l);
      }
    });
    for (const s of leftSkills) steps.splice(1, 0, replaySkill(s)); // a /name, before the first request
  } else {
    push('thinking', thinking, 'Thinking');
    for (const block of replyTimeline(content, skills, lookups)) {
      if (block.type === 'text') {
        push('text', block.text, 'Wrote text');
        continue;
      }
      for (const s of block.skills) steps.push(replaySkill(s));
      for (const l of block.lookups) pushLookup(l);
    }
    if (thinking.trim() && (lookups.length || skills.length)) {
      notes.push('This reply was saved without where each request ended, so all of its thinking is shown once, at the start.');
    }
  }

  const checks = replayList(msg.agent?.verification).map((c) => replayCheck(c, lookups));
  if (typeof msg.agent?.statusLine === 'string' && msg.agent.statusLine.trim()) checks.push(msg.agent.statusLine.trim());
  if (checks.length) steps.push({ kind: 'checks', title: 'What was checked', lines: checks });
  const took = Number.isFinite(request?.totalMs) ? `Took ${msText(request.totalMs)}` : '';
  const how = msg.error ? `Failed: ${msg.error}` : msg.stopped ? 'Stopped' : agentStopText(msg.agent?.stop) ?? 'Finished';
  steps.push({ kind: 'end', title: 'End of the reply', text: [how, took].filter(Boolean).join(' · ') });

  if (!request) notes.unshift('This reply has no request record, so its requests and permission decisions aren’t shown.');
  else if (!rounds.length) notes.unshift('Only a summary of this reply’s request record was kept, so its requests and permission decisions aren’t shown.');
  else if (typeof request.trimmed === 'string' && request.trimmed) notes.push(`The request record was shortened: ${request.trimmed}`);
  if (undo?.state === 'gone') notes.push('The Undo records of this reply were cleaned up. Its changes are shown as the reply saved them.');
  if (undo?.state === 'damaged') notes.push('The Undo records of this reply can’t be read. Its changes are shown as the reply saved them.');
  return { steps, notes };
}

/** Which step a key goes to from step `i` of `count`, or null when it does nothing there. */
export function replayMove(i, count, key) {
  const to = {
    ArrowLeft: i - 1, ArrowUp: i - 1, ArrowRight: i + 1, ArrowDown: i + 1, Home: 0, End: count - 1,
  }[key];
  return Number.isInteger(to) && to >= 0 && to < count && to !== i ? to : null;
}

/** "Step 3 of 12: Thinking" (the scrubber's value for screen readers). */
export function replayStepName(steps, i) {
  return `Step ${i + 1} of ${steps.length}: ${steps[i]?.title ?? ''}`;
}

/** Whether a stored reply did anything worth a timeline. */
export function canReplay(msg) {
  return msg?.role === 'assistant' && Boolean(msg.agent || replayList(msg.lookups).length || replayList(msg.skills).length);
}
