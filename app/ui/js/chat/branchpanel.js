// S15: the panel for a chat's branches and for replaying an agent reply (the page side of
// docs/architecture/2026-12-24-branching-and-replay.md), and the notice above the conversation
// when files on disk come from a branch that isn't shown.
//
// The panel sits where Side chat does, one at a time: opening one closes the other, and closing
// this one brings Side chat back if it was open. It only reads, except "Undo" in the notice,
// which goes the same way as every other Undo (`observatory:undo`). Text nodes only.

import { chatIcon, iconButton } from './view.js';
import { errorText } from './chatfmt.js';
import { renderMarkdown, wireReplyControls } from './render.js';
import { commandStep } from './commandsteps.js';
import { diffView } from './diffview.js';
import { argsText } from './toolfmt.js';
import { visible, pluginArgsLine } from './pluginfmt.js';
import {
  branchTreeRows, branchTreeHasChoice, branchTreeMove, branchFilesNotice, readSeenCommands, saveSeenCommands,
} from './branchfmt.js';
import { replaySteps, replayMove, replayStepName } from './replayfmt.js';
import { $, el, setHidden, setText } from '../dom.js';

/**
 * Starts the panel. `ctx` is the Chat page's (api, state, side, showBranch, scrollToMessage, and
 * linkAction, copyText and preview for the replies replay shows).
 * Returns { sync(), refresh(), close(), openBranches(), openReplay(view, msg), isOpen() }.
 */
export function startBranchPanel(ctx) {
  const { api, state } = ctx;
  const page = $('.page[data-page="chat"]');
  const panel = $('#branch-panel');
  const title = $('#branch-title');
  const body = $('#branch-body');
  const closeBtn = $('#branch-close');
  const openBtn = $('#chat-branches');
  const notice = $('#chat-files-notice');

  let mode = null; // 'branches' | 'replay' while the panel is open
  let shownChat = null; // the chat id the panel is about
  let opener = null; // () => the element that gets the focus back
  let sideWasOpen = false;
  let rows = []; // the tree's rows
  let tabAt = 0; // the row Tab reaches
  let treeAsk = 0; // only the newest answer is drawn
  let filesAsk = 0;
  const closed = new Map(); // chat id → the notice closed there (this session)

  // Which commands of other versions were already mentioned; kept across restarts.
  const storage = () => { try { return window.localStorage; } catch { return null; } };
  let raised = null; // { id, replies }: the commands the notice on screen is about

  wireReplyControls(body, { onLink: ctx.linkAction, onCopy: ctx.copyText, onPreview: ctx.preview });
  closeBtn.append(chatIcon('close'));
  openBtn.prepend(chatIcon('branch'));

  const chatId = () => state.current?.chat.id ?? null;
  const hasVersions = (view) => Boolean(view?.chat.id) && Object.keys(view.versions ?? {}).length > 0;

  function open(next, heading, from) {
    if (!mode) {
      sideWasOpen = Boolean(ctx.side?.isOpen());
      if (sideWasOpen) ctx.side.setOpen(false);
    }
    mode = next;
    shownChat = chatId();
    opener = from;
    setText(title, heading);
    panel.setAttribute('aria-label', heading);
    panel.dataset.mode = next;
    setHidden(panel, false);
    page.classList.add('side-open');
    openBtn.classList.toggle('is-on', next === 'branches');
    openBtn.setAttribute('aria-expanded', String(next === 'branches'));
  }

  /** `restore`: Side chat comes back if it was open. `focus`: back to what opened the panel. */
  function close({ restore = true, focus = false } = {}) {
    if (!mode) return;
    mode = null;
    treeAsk++;
    setHidden(panel, true);
    page.classList.remove('side-open');
    openBtn.classList.remove('is-on');
    openBtn.setAttribute('aria-expanded', 'false');
    body.replaceChildren();
    if (restore && sideWasOpen) {
      const typing = document.activeElement;
      ctx.side?.setOpen(true); // takes the focus, as when it is opened
      if (!focus && typing?.isConnected) typing.focus();
    }
    sideWasOpen = false;
    const back = focus ? opener?.() : null;
    opener = null;
    if (focus) (back?.isConnected && !back.hidden ? back : ctx.dom.inputEl).focus();
  }

  const note = (text, className = '') => el('p', `branch-note ${className}`.trim(), text);

  function emptyBox(icon, text, hint) {
    const box = el('div', 'side-empty');
    box.append(chatIcon(icon, 'md'), el('p', null, text));
    if (hint) box.append(el('p', 'side-empty-hint', hint));
    return box;
  }

  // ---- the branch tree --------------------------------------------------------------------

  function openBranches() {
    if (mode === 'branches') return close({ focus: true });
    open('branches', 'Branches', () => openBtn);
    body.replaceChildren(note('Loading branches…'));
    return drawTree({ focus: true });
  }

  async function drawTree({ focus = false } = {}) {
    const id = chatId();
    const ask = ++treeAsk;
    let got = { rows: [] };
    let problem = '';
    if (id) {
      try {
        got = await api.branches(id);
      } catch (err) {
        problem = errorText(err);
      }
    }
    if (ask !== treeAsk || mode !== 'branches') return;
    const hadFocus = focus || body.contains(document.activeElement);
    const focused = body.contains(document.activeElement) ? rows[tabAt]?.id : null;
    if (problem) {
      const again = el('button', 'btn btn-small', 'Try again');
      again.type = 'button';
      again.addEventListener('click', () => drawTree({ focus: true }));
      body.replaceChildren(note(`Could not read the branches. ${problem}`, 'is-error'), again);
      if (hadFocus) again.focus();
      return;
    }
    rows = branchTreeRows(got?.rows);
    if (!branchTreeHasChoice(rows)) {
      body.replaceChildren(emptyBox('branch', 'This chat has one version.',
        'Edit one of your messages or press Try again on a reply to start a branch. The old version is kept here.'));
      if (hadFocus) closeBtn.focus();
      return;
    }
    const tree = el('div', 'branch-tree');
    tree.setAttribute('role', 'tree');
    tree.setAttribute('aria-label', 'Branches of this chat');
    const kept = rows.findIndex((r) => r.id === focused);
    tabAt = kept >= 0 ? kept : Math.max(0, rows.findLastIndex((r) => r.shown));
    rows.forEach((r, i) => tree.append(treeRow(r, i)));
    tree.addEventListener('keydown', (e) => {
      if (e.ctrlKey || e.altKey || e.metaKey) return;
      if (e.key === 'Enter' || e.key === ' ') {
        e.preventDefault();
        choose(rows[tabAt]);
        return;
      }
      const to = branchTreeMove(rows, tabAt, e.key);
      if (to === null) return;
      e.preventDefault();
      tree.children[tabAt].tabIndex = -1;
      tabAt = to;
      tree.children[to].tabIndex = 0;
      tree.children[to].focus();
    });
    const top = body.scrollTop;
    body.replaceChildren(note('Choose a branch to show it. Nothing is deleted, and files on disk stay as they are.'), tree);
    body.scrollTop = top;
    if (hadFocus) tree.children[tabAt].focus();
  }

  function treeRow(r, i) {
    const row = el('div', `branch-row${r.shown ? ' is-shown' : ''}`);
    row.setAttribute('role', 'treeitem');
    row.setAttribute('aria-level', String(r.level));
    row.setAttribute('aria-posinset', String(r.pos));
    row.setAttribute('aria-setsize', String(r.size));
    row.setAttribute('aria-selected', String(r.shown));
    row.setAttribute('aria-label', r.name);
    row.tabIndex = i === tabAt ? 0 : -1;
    row.style.setProperty('--branch-level', String(Math.min(r.level - 1, 6)));
    const text = el('span', 'branch-row-text', r.title);
    text.title = r.title;
    row.append(text, el('span', 'branch-row-meta num', r.meta));
    if (r.shown) row.append(el('span', 'branch-row-now', 'Shown'));
    row.addEventListener('click', () => {
      const tree = row.parentElement;
      tree.children[tabAt].tabIndex = -1;
      tabAt = i;
      row.tabIndex = 0;
      row.focus();
      choose(r);
    });
    return row;
  }

  /** A row was chosen: shown already → go to it; hidden → show that branch. */
  function choose(r) {
    if (!r || !state.current) return;
    if (r.shown) ctx.scrollToMessage(state.current, r.id);
    else ctx.showBranch(state.current, r.id);
  }

  // ---- replay -----------------------------------------------------------------------------

  async function openReplay(view, msg) {
    const id = view.chat.id;
    if (!id || !msg?.id) return;
    open('replay', 'Replay', () => view.ensure(msg.id)?.querySelector('.msg-replay'));
    const ask = ++treeAsk;
    body.replaceChildren(note('Loading the timeline…'));
    closeBtn.focus();
    let got = null;
    let problem = '';
    try {
      got = await api.replay(id, msg.id);
    } catch (err) {
      problem = errorText(err);
    }
    if (ask !== treeAsk || mode !== 'replay') return;
    if (problem) {
      body.replaceChildren(note(`Could not read this reply. ${problem}`, 'is-error'));
      return;
    }
    const message = got?.message ?? msg;
    drawReplay(replaySteps(message, got?.undo), Boolean(message.lookups?.length));
  }

  function drawReplay({ steps, notes }, readFiles) {
    let at = 0;
    const box = el('div', 'replay');
    if (readFiles) box.dataset.readFiles = '1'; // its links ask first, as in the conversation (03 F15)
    const controls = el('div', 'replay-controls');
    const back = iconButton('chevronLeft', 'Step back', () => go(at - 1));
    const next = iconButton('chevron', 'Step forward', () => go(at + 1));
    const slider = el('input', 'replay-scrubber');
    slider.type = 'range';
    slider.min = '1';
    slider.max = String(steps.length);
    slider.step = '1';
    slider.setAttribute('aria-label', 'Timeline');
    const count = el('span', 'replay-count num');
    controls.append(back, slider, next, count);
    const list = el('ol', 'replay-steps');
    list.setAttribute('aria-label', 'Steps of this reply');
    const items = steps.map((s, i) => {
      const li = el('li');
      const b = el('button', `replay-step replay-${s.kind}${s.refused ? ' is-refused' : ''}`, s.title);
      b.type = 'button';
      b.title = s.title;
      b.tabIndex = -1;
      b.addEventListener('click', () => go(i));
      li.append(b);
      list.append(li);
      return b;
    });
    const detail = el('div', 'replay-detail');
    detail.tabIndex = 0;
    detail.setAttribute('role', 'region');
    function go(to, focus = false) {
      if (to < 0 || to >= steps.length) return;
      items[at].removeAttribute('aria-current');
      at = to;
      items[at].setAttribute('aria-current', 'step');
      items.forEach((b, i) => { if ((b.tabIndex === 0) !== (i === at)) b.tabIndex = i === at ? 0 : -1; });
      items[at].scrollIntoView({ block: 'nearest' });
      if (focus) items[at].focus();
      slider.value = String(at + 1);
      slider.setAttribute('aria-valuetext', replayStepName(steps, at));
      setText(count, `${at + 1} / ${steps.length}`);
      back.disabled = at === 0;
      next.disabled = at === steps.length - 1;
      detail.setAttribute('aria-label', replayStepName(steps, at));
      detail.replaceChildren(...stepDetail(steps[at]));
      detail.scrollTop = 0;
    }
    slider.addEventListener('input', () => go(Number(slider.value) - 1));
    // The arrow keys work on the controls and the list; the slider has them already, and the
    // detail keeps them for scrolling.
    list.addEventListener('keydown', (e) => stepKey(e, true));
    controls.addEventListener('keydown', (e) => { if (e.target !== slider) stepKey(e, false); });
    function stepKey(e, focus) {
      if (e.ctrlKey || e.altKey || e.metaKey) return;
      const to = replayMove(at, steps.length, e.key);
      if (to === null) return;
      e.preventDefault();
      go(to, focus);
    }
    box.append(note('What this reply did, from its saved record. Looking at it runs nothing and changes nothing.'));
    if (notes.length) {
      const missing = el('div', 'replay-notes');
      missing.append(chatIcon('alert'));
      const lines = el('div');
      for (const n of notes) lines.append(el('p', null, n));
      missing.append(lines);
      box.append(missing);
    }
    box.append(controls, list, detail);
    body.replaceChildren(box);
    go(0);
    slider.focus();
  }

  /** One step's own content. */
  function stepDetail(s) {
    const out = [el('h3', 'replay-detail-title', s.title)];
    if (s.kind === 'text') out.push(renderMarkdown(s.text));
    else if (s.kind === 'checks') out.push(...s.lines.map((line) => el('p', null, line)));
    else if (s.text) out.push(el('p', s.kind === 'thinking' ? 'replay-plain' : null, s.text));
    if (s.reason) out.push(el('p', 'set-help', s.reason));
    if (s.note) out.push(el('p', 'set-help', s.note));
    if (s.skill?.reason) out.push(el('p', 'set-help', String(s.skill.reason)));
    const l = s.lookup;
    if (!l) return out;
    if (s.kind === 'command') {
      const step = commandStep(l.command, l.summary, l);
      step.open = true;
      out.push(step);
      return out;
    }
    if (l.change?.path) out.push(el('p', 'replay-path', l.change.to ? `${l.change.path} → ${l.change.to}` : l.change.path));
    if (s.kind === 'change') out.push(diffView(l.change));
    // A plug-in's arguments and result are shown with nothing hidden, as on its card.
    const args = l.plugin ? pluginArgsLine(l.args) : argsText(l.args);
    if (args && s.kind !== 'change') out.push(el('h4', null, 'Asked for'), el('pre', 'replay-plain mono', args));
    if (l.output) out.push(el('h4', null, 'What the model was told'), el('pre', 'replay-plain mono', l.plugin ? visible(l.output, { lines: true }) : String(l.output)));
    else if (s.kind === 'tool') out.push(el('p', 'set-help', 'Its result was not saved.'));
    return out;
  }

  // ---- files from another branch -------------------------------------------------------------

  async function syncFiles() {
    const view = state.current;
    const id = chatId();
    const ask = ++filesAsk;
    if (!hasVersions(view)) {
      raised = null;
      setHidden(notice, true);
      notice.replaceChildren();
      return;
    }
    let report = null;
    let problem = '';
    try {
      report = await api.branchFiles(id);
    } catch (err) {
      problem = errorText(err);
    }
    if (ask !== filesAsk || chatId() !== id) return;
    if (problem) {
      // Not knowing is said, never hidden: the files may be another branch's.
      drawNotice(id, { title: 'Could not check which version the files on disk are from', text: problem, replies: [], more: 0, key: `problem ${problem}` });
      return;
    }
    // What the notice on screen already says stays until it is closed or the chat is left.
    const here = raised?.id === id ? raised.replies : [];
    const seen = readSeenCommands(storage()).filter((r) => !here.includes(r));
    const n = branchFilesNotice(report, seen);
    raised = n ? { id, replies: n.commandReplies } : null;
    drawNotice(id, n);
    if (n && !notice.hidden) saveSeenCommands(storage(), n.commandReplies);
  }

  function drawNotice(id, n) {
    if (!n || closed.get(id) === n.key) {
      setHidden(notice, true);
      notice.replaceChildren();
      return;
    }
    if (!notice.hidden && notice.dataset.key === `${id} ${n.key}`) return; // as drawn
    const wasOpen = notice.dataset.chat === id && Boolean(notice.querySelector('details')?.open);
    const hadFocus = notice.contains(document.activeElement);
    notice.dataset.key = `${id} ${n.key}`;
    notice.dataset.chat = id;
    const words = el('div', 'files-notice-text');
    words.append(el('strong', null, n.title), el('p', null, n.text));
    if (n.replies.length) {
      const list = el('details', 'files-notice-list');
      list.open = wasOpen;
      list.append(el('summary', null, 'Show the files'));
      for (const r of n.replies) list.append(noticeReply(r));
      if (n.more) list.append(el('p', 'set-help', `And ${n.more} more ${n.more === 1 ? 'reply' : 'replies'}.`));
      words.append(list);
    }
    const hide = iconButton('close', 'Close this notice', () => {
      closed.set(id, n.key);
      setHidden(notice, true);
      ctx.dom.inputEl.focus();
    });
    notice.replaceChildren(chatIcon('alert'), words, hide);
    setHidden(notice, false);
    if (hadFocus) (notice.querySelector('summary') ?? hide).focus();
  }

  function noticeReply(r) {
    const box = el('div', 'files-notice-reply');
    const head = el('div', 'files-notice-head');
    const q = el('span', 'files-notice-question', r.question);
    q.title = r.question;
    head.append(q);
    const status = el('p', 'set-help');
    status.setAttribute('role', 'status');
    if (r.canUndo) {
      const b = el('button', 'btn btn-small', 'Undo');
      b.type = 'button';
      b.title = 'Puts the files this reply changed back as they were. A file changed since is left alone, and you are told which.';
      b.setAttribute('aria-label', `Undo the file changes of: ${r.question}`);
      b.addEventListener('click', () => {
        b.disabled = true;
        status.textContent = 'Undoing…';
        document.dispatchEvent(new CustomEvent('observatory:undo', {
          detail: {
            messageId: r.messageId,
            step: null,
            done: (text) => { status.textContent = text; },
            failed: (text) => { status.textContent = text; b.disabled = false; },
          },
        }));
      });
      head.append(b);
    } else {
      status.textContent = `Can’t be undone now: ${r.reason}`;
    }
    const files = el('ul', 'files-notice-files');
    for (const f of r.files) {
      const li = el('li', null, `${f.name} (${f.words})`);
      li.title = f.path;
      files.append(li);
    }
    box.append(head, files, status);
    return box;
  }

  // ---- wiring -----------------------------------------------------------------------------

  /** The chat on screen, or its branches, changed. */
  function sync() {
    const view = state.current;
    setHidden(openBtn, !hasVersions(view));
    if (mode && shownChat !== chatId()) {
      if (mode === 'replay' || !chatId()) close();
      else shownChat = chatId();
    }
    if (mode === 'branches') drawTree();
    syncFiles();
  }

  openBtn.addEventListener('click', openBranches);
  closeBtn.addEventListener('click', () => close({ focus: true }));
  panel.addEventListener('keydown', (e) => {
    if (e.key !== 'Escape') return;
    e.preventDefault();
    e.stopPropagation(); // the page's Escape stops a reply
    close({ focus: true });
  });

  return { sync, close, openBranches, openReplay, isOpen: () => mode !== null };
}
