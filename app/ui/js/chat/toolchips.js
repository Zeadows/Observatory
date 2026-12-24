// Skill and lookup chips on replies, ported from LOCAL's public/js/skills.js and the lookup part
// of developer.js. Click one to see exactly what the model got. Text nodes only: skill text and
// file text are shown as plain text, never as HTML.
//
// H2: a change (write_file, edit_file, create_folder, move, delete) is a chip too. Its dialog
// shows the diff, where it was made and its checkpoint, with Undo; the reply's Changes row
// undoes all of them. Undo is an `observatory:undo` event on the document (the Chat page sends
// `chat_undo`); Rust refuses it wherever a file changed since, and says why.

import { svgIcon } from '../icons.js';
import {
  lookupChipText, lookupChipDetail, lookupRefused, lookupTitle, argsText, skillChipText, skillChipTitle, skillHow, costText,
} from './toolfmt.js';
import { isPluginTool, pluginResultText, PLUGIN_ACCESS, UNVERIFIED } from './pluginfmt.js';
import { askCard } from './askcard.js';
import { proposalBody } from './memorycard.js';
import { commandLine, commandStep } from './commandsteps.js';
import {
  changeKindText, changeCountsText, diffCutText, changeState, changeChipText, undoableSteps, replyChanges,
  changeFileRows,
} from './difffmt.js';
import { diffView } from './diffview.js';
import { el } from '../dom.js';

/** Outline icons (24 × 24) for skills and Developer mode. */
export const TOOL_ICONS = {
  plug: ['M9 3v5', 'M15 3v5', 'M6 8h12v3a6 6 0 0 1-12 0Z', 'M12 17v4'],
  chat: ['M4 5h16v11H9l-5 4z'],
  folder: ['M3 6.5A1.5 1.5 0 0 1 4.5 5h4l2 2h9A1.5 1.5 0 0 1 21 8.5v9a1.5 1.5 0 0 1-1.5 1.5h-15A1.5 1.5 0 0 1 3 17.5Z'],
  file: ['M14 3H6v18h12V7Z', 'M14 3v4h4'],
  search: ['M11 18a7 7 0 1 0 0-14 7 7 0 0 0 0 14Z', 'M20 20l-4-4'],
  book: ['M4 5.5A2.5 2.5 0 0 1 6.5 3H20v15H6.5A2.5 2.5 0 0 0 4 20.5Z', 'M4 20.5A2.5 2.5 0 0 1 6.5 18H20v3H6.5A2.5 2.5 0 0 1 4 20.5Z'],
  code: ['M8 8l-4 4 4 4', 'M16 8l4 4-4 4', 'M13.5 5l-3 14'],
  plus: ['M12 5v14', 'M5 12h14'],
  eye: ['M2 12s3.6-7 10-7 10 7 10 7-3.6 7-10 7S2 12 2 12Z', 'M12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6Z'],
  close: ['M6 6l12 12', 'M18 6 6 18'],
  up: ['M12 19V5', 'M6 11l6-6 6 6'],
  alert: ['M12 8v5', 'M12 16.5v.5', 'M10.3 3.9 2.6 17a2 2 0 0 0 1.7 3h15.4a2 2 0 0 0 1.7-3L13.7 3.9a2 2 0 0 0-3.4 0Z'],
  pencil: ['M4 20h4L19 9l-4-4L4 16Z', 'M13.5 6.5l4 4'],
  undo: ['M9 14 4 9l5-5', 'M4 9h10.5a5.5 5.5 0 0 1 0 11H11'],
  trash: ['M4 7h16', 'M10 11v6', 'M14 11v6', 'M6 7l1 13h10l1-13', 'M9 7V4h6v3'],
};

const LOOKUP_ICON = {
  list_folder: 'folder', read_file: 'file', search_text: 'search', find_files: 'search',
  write_file: 'pencil', edit_file: 'pencil', create_folder: 'folder', move: 'pencil', delete: 'trash', remember: 'book',
};

export function toolIcon(name, size = 'sm') {
  const svg = svgIcon(TOOL_ICONS[name] ?? []);
  svg.classList.add(`icon-${size}`);
  return svg;
}

/**
 * A preview-style dialog (the attachment preview's look): title, a line under it, a close
 * button and a scrolling body. Removed from the page when closed.
 */
export function previewShell(title, subtitle, { className = '' } = {}) {
  const dlg = el('dialog', `dialog preview-dialog ${className}`.trim());
  const box = el('div', 'dialog-box');
  const head = el('div', 'preview-head');
  const titles = el('div', 'preview-titles');
  titles.append(el('h2', null, title));
  const sub = el('p', 'preview-sub', subtitle ?? '');
  sub.hidden = !subtitle;
  titles.append(sub);
  const close = el('button', 'icon-btn small');
  close.type = 'button';
  close.title = 'Close';
  close.setAttribute('aria-label', 'Close');
  close.append(toolIcon('close'));
  close.addEventListener('click', () => dlg.close());
  head.append(titles, close);
  const body = el('div', 'preview-body');
  box.append(head, body);
  dlg.append(box);
  dlg.addEventListener('click', (e) => { if (e.target === dlg) dlg.close(); });
  dlg.addEventListener('close', () => dlg.remove());
  document.body.append(dlg);
  return { dlg, body, sub, close };
}

function textBlock(text) {
  const pre = el('pre', 'preview-text', text ?? '');
  pre.tabIndex = 0;
  return pre;
}

/** Asks the Chat page to undo one change (`step`) or all of a reply's (`step` null). */
function requestUndo(messageId, step, button, status, next = null) {
  button.disabled = true;
  status.textContent = 'Undoing…';
  document.dispatchEvent(new CustomEvent('observatory:undo', {
    detail: {
      messageId,
      step,
      done: (text, ok) => {
        status.textContent = text;
        if (ok && next) next();
      },
      failed: (text) => {
        status.textContent = text;
        button.disabled = false;
      },
    },
  }));
}

/** The undo controls for one change in its dialog (nothing when it can't be undone). */
function changeUndo(l) {
  const box = el('div', 'change-undo');
  const status = el('p', 'preview-note');
  status.setAttribute('role', 'status');
  const steps = undoableSteps(l);
  const state = changeState(l);
  if (state === 'undone') status.textContent = 'This change was undone.';
  if (steps.length && l.change?.task) {
    const b = el('button', 'btn');
    b.type = 'button';
    b.append(toolIcon('undo'), el('span', null, 'Undo this change'));
    b.title = 'Puts back what was there before this change. Refused, with the reason, if the file was changed since.';
    // A change of several steps (a file and its new folders) is undone newest first.
    b.addEventListener('click', () => {
      const undoNext = (left) => {
        if (!left.length) return;
        requestUndo(l.change.task, left[0], b, status, () => undoNext(left.slice(1)));
      };
      undoNext([...steps].sort((x, y) => y - x));
    });
    box.append(b);
  }
  box.append(status);
  return box;
}

/** What a change did, with its diff and checkpoint, and Undo. */
export function changeDialog(l) {
  const c = l.change ?? {};
  const label = TOOL_LABEL_SAFE(l.tool);
  const state = changeState(l);
  const { dlg, body, close } = previewShell(
    `${label}${state === 'refused' ? ' (not made)' : ''}`,
    [changeKindText(c), changeCountsText(c), c.path].filter(Boolean).join(' · '),
  );
  const facts = el('dl', 'ask-args');
  const add = (k, v) => facts.append(el('dt', null, k), el('dd', 'mono', v));
  if (c.path) add(c.kind === 'move' ? 'From' : 'File', String(c.path));
  if (c.to) add('To', String(c.to));
  if (Array.isArray(c.newFolders) && c.newFolders.length) add('New folders', c.newFolders.join('; '));
  if (state !== 'refused' && Array.isArray(c.steps) && c.steps.length) {
    add('Checkpoint', `step ${c.steps.join(', ')} of this reply, kept in Observatory’s own checkpoint store`);
  }
  body.append(facts);
  body.append(el('p', 'preview-note', state === 'refused'
    ? 'Nothing was changed. This is the change the model asked for:' : 'The change, as made:'));
  body.append(diffView(c));
  const cut = diffCutText(c);
  if (cut) body.append(el('p', 'preview-note', cut));
  body.append(el('p', 'preview-note', 'The model was told:'), textBlock(l.output || ''));
  if (state !== 'refused') body.append(changeUndo(l));
  dlg.showModal();
  close.focus();
}

const TOOL_LABEL_SAFE = (tool) => lookupTitle({ tool, ok: true });

/** D20: which plug-in a call went to, and how it ended. */
function pluginFacts(plugin) {
  const facts = el('dl', 'ask-args');
  const add = (k, v) => facts.append(el('dt', null, k), el('dd', 'mono', v));
  add('Plug-in', plugin.unverified ? `${plugin.server} (${UNVERIFIED.toLowerCase()})` : String(plugin.server ?? ''));
  if (plugin.program) add('Program', plugin.program);
  add('Call', pluginResultText(plugin));
  return [facts, el('p', 'preview-note', PLUGIN_ACCESS)];
}

export function lookupDialog(l) {
  if (l?.change) {
    changeDialog(l);
    return;
  }
  if (l?.tool === 'remember') {
    // H7: the note with what was read before it, then the answer the model got.
    const { dlg, body, close } = previewShell(lookupTitle(l), l.summary);
    if (l.memory) body.append(...proposalBody(l.memory, { asked: false }));
    body.append(el('p', 'preview-note', 'The model was told:'), textBlock(l.output || ''));
    if (l.ok) body.append(el('p', 'preview-note', 'Edit or delete it in Library › Memory.'));
    dlg.showModal();
    close.focus();
    return;
  }
  const { dlg, body, close } = previewShell(lookupTitle(l), `Asked for: ${argsText(l.args)}`);
  if (l.command) {
    const command = commandStep(l.command, l.summary);
    command.open = true;
    body.append(command, el('p', 'preview-note', 'The model was told:'), textBlock(l.output || ''));
    dlg.showModal();
    close.focus();
    return;
  }
  body.append(
    ...(l.plugin ? pluginFacts(l.plugin) : []),
    el('p', 'preview-note', l.plugin ? 'The model was told this, marked as data from outside Observatory:'
      : l.ok ? 'This is exactly what the model was given (read-only):' : 'Nothing was read. The model was told:'),
    textBlock(l.output || ''),
  );
  if (typeof l.output === 'string' && l.output.length >= 20000) {
    body.append(el('p', 'preview-note', 'Only the first 20,000 characters are kept with the reply.'));
  }
  dlg.showModal();
  close.focus();
}

export function skillDialog(s, cost) {
  const { dlg, body, close } = previewShell(`Skill: ${s.name}${s.status === 'refused' ? ' (not loaded)' : ''}`, skillHow(s));
  if (s.status === 'loaded') {
    body.append(
      el('p', 'preview-note', 'This is exactly the skill text the model got for this reply. It is guidance only: it gives the model no tools, files or permissions.'),
      textBlock(s.text || ''),
    );
  } else {
    body.append(el('p', 'preview-note', `Nothing was loaded. Reason: ${s.reason || 'refused'}.`));
  }
  if (cost) body.append(el('p', 'preview-note tool-cost', `Skills in this reply: ${costText(cost)}`));
  dlg.showModal();
  close.focus();
}

/** A lookup chip; `running` ones can't be opened yet. */
export function lookupChip(l) {
  if (l.status === 'asking') return askCard(l); // "Ask before each lookup": Allow / Deny
  const b = el('button', 'tool-chip');
  b.type = 'button';
  const running = l.status === 'running';
  const reason = [l.permission?.reason, l.suggestedBy ? 'Suggested by text in ' + l.suggestedBy : null].filter(Boolean).join(' · ');
  b.classList.toggle('is-running', running);
  b.classList.toggle('is-refused', !running && (l.command || l.tool === 'run_command' ? lookupRefused(l) : !l.ok));
  if (l.change) {
    const state = changeState(l);
    b.classList.add('change-chip');
    b.classList.toggle('is-undone', state === 'undone');
    b.append(toolIcon(LOOKUP_ICON[l.tool] || 'pencil'), el('span', 'tool-chip-text', changeChipText(l, lookupChipText(l))));
    b.title = [state === 'refused' ? lookupChipDetail(l) : 'See the change and undo it', reason].filter(Boolean).join(' · ');
    b.addEventListener('click', () => changeDialog(l));
    return b;
  }
  b.append(toolIcon(LOOKUP_ICON[l.tool] || (isPluginTool(l.tool) ? 'plug' : 'alert')), el('span', 'tool-chip-text', lookupChipText(l)));
  if (running && l.tool === 'run_command') {
    b.lastChild.textContent = `Running ${commandLine(l.command)}`;
  }
  if (running) b.disabled = true;
  else {
    b.title = [lookupChipDetail(l), reason].filter(Boolean).join(' · ');
    b.addEventListener('click', () => lookupDialog(l));
  }
  return b;
}

/**
 * H2: the reply's Changes block, next to the reply that made them: how many changes with Undo
 * all (newest first), then one collapsed row per file. Null when the reply changed nothing.
 */
export function changesBar(msg) {
  const info = replyChanges(msg);
  if (!info || !msg?.id) return null;
  const box = el('div', 'changes');
  const bar = el('div', 'changes-bar');
  bar.setAttribute('role', 'group');
  bar.setAttribute('aria-label', 'Changes this reply made');
  bar.append(toolIcon('pencil'), el('span', 'changes-text', info.text));
  const status = el('span', 'changes-status');
  status.setAttribute('role', 'status');
  if (info.undoable > 0) {
    const b = el('button', 'btn btn-small');
    b.type = 'button';
    b.append(toolIcon('undo'), el('span', null, info.count === 1 ? 'Undo' : 'Undo all'));
    b.title = 'Puts every file this reply changed back as it was, newest change first. '
      + 'A file changed since (by you or another program) is left alone, and you are told which.';
    b.addEventListener('click', () => requestUndo(msg.id, null, b, status));
    bar.append(b);
  }
  bar.append(status);
  box.append(bar, changesList(msg));
  return box;
}

/**
 * One collapsed row per change: a letter (A added, M changed, D deleted, R moved), the name,
 * its folder, the line counts and "Large diff" when it is long. Opening a row shows the diff;
 * "Details and undo" opens the change's dialog (checkpoint, what the model was told, Undo).
 */
function changesList(msg) {
  const list = el('ul', 'changes-files');
  list.setAttribute('aria-label', 'Files this reply changed');
  for (const row of changeFileRows(msg)) {
    const d = el('details', 'change-file');
    d.classList.toggle('is-undone', row.state === 'undone');
    const sum = el('summary', 'change-file-row');
    const letter = el('span', 'change-letter', row.letter);
    letter.dataset.letter = row.letter;
    letter.title = row.letterTitle;
    sum.append(letter, el('span', 'change-name mono', row.name || '(no name)'));
    if (row.folder) sum.append(el('span', 'change-folder mono', row.folder));
    sum.append(el('span', 'change-spacer'));
    if (row.state === 'undone') sum.append(el('span', 'change-tag', 'undone'));
    else if (row.state === 'partly') sum.append(el('span', 'change-tag', 'partly undone'));
    if (row.large) sum.append(el('span', 'change-tag change-large', 'Large diff'));
    if (row.counts) sum.append(el('span', 'change-counts mono', row.counts));
    sum.title = `${row.letterTitle}: ${row.lookup.change?.path ?? row.name}`;
    d.append(sum);
    // The diff is drawn when the row is first opened, so a long one costs nothing until then.
    d.addEventListener('toggle', () => {
      if (!d.open || d.dataset.drawn) return;
      d.dataset.drawn = '1';
      const body = el('div', 'change-file-body');
      body.append(diffView(row.lookup.change));
      const cut = diffCutText(row.lookup.change);
      if (cut) body.append(el('p', 'preview-note', cut));
      const more = el('button', 'btn btn-small');
      more.type = 'button';
      more.textContent = 'Details and undo';
      more.addEventListener('click', () => changeDialog(row.lookup));
      body.append(more);
      d.append(body);
    });
    const item = el('li');
    item.append(d);
    list.append(item);
  }
  return list;
}

export function skillChip(s, cost) {
  const b = el('button', 'tool-chip skill-chip');
  b.type = 'button';
  b.classList.toggle('is-refused', s.status !== 'loaded');
  b.append(toolIcon('book'), el('span', 'tool-chip-text', skillChipText(s)));
  b.title = skillChipTitle(s);
  b.addEventListener('click', () => skillDialog(s, cost));
  return b;
}

/** The chips row for a stored reply, or null when it used no skills or lookups. */
export function chipsRow(msg) {
  const skills = Array.isArray(msg.skills) ? msg.skills : [];
  const lookups = Array.isArray(msg.lookups) ? msg.lookups.filter((l) => l.tool !== 'run_command') : [];
  if (!skills.length && !lookups.length) return null;
  const row = el('div', 'tool-chips');
  for (const s of skills) row.append(skillChip(s, msg.skillCost ?? null));
  for (const l of lookups) row.append(lookupChip(l));
  return row;
}

/**
 * The chips of the reply being written. `update(turn)` rebuilds only a chip whose record
 * changed (a lookup goes from running to done); new ones are appended.
 */
export class LiveChips {
  constructor() {
    // A waiting step's card sits under the row, not in it: a card is not a chip.
    this.el = el('div', 'live-steps');
    this.row = el('div', 'tool-chips');
    this.el.append(this.row);
    this.el.hidden = true;
    this.skillEls = [];
    this.lookupEls = new Map(); // id → { status, el }
  }

  update(turn) {
    const skills = turn.skills ?? [];
    const lookups = turn.lookups ?? [];
    for (let i = this.skillEls.length; i < skills.length; i++) {
      const chip = skillChip(skills[i], null);
      this.skillEls.push(chip);
      const firstLookup = this.lookupEls.values().next().value?.el ?? null;
      this.row.insertBefore(chip, firstLookup?.parentNode === this.row ? firstLookup : null);
    }
    for (const l of lookups) {
      const known = this.lookupEls.get(l.id);
      if (known && known.status === l.status) continue;
      const chip = lookupChip(l);
      const home = l.status === 'asking' ? this.el : this.row;
      if (known?.el.parentNode === home) known.el.replaceWith(chip);
      else {
        known?.el.remove();
        home.append(chip);
      }
      this.lookupEls.set(l.id, { status: l.status, el: chip });
    }
    const empty = !skills.length && !lookups.length;
    if (this.el.hidden !== empty) this.el.hidden = empty;
  }
}
