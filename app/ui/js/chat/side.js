// Side chat panel, ported from LOCAL (public/js/side.js): a panel beside the main chat for quick
// questions. Messages stay in this page and follow the computer they were sent to. "Can see
// main chat" lets the core send a read-only copy as background (with attachment names).
// Each answer has "Use in message box" and Copy. No tools.
//
// Live-view rule: stream events only change the reply's state; the panel is drawn at most once
// per animation frame, and not at all while it, the Chat page or the window is hidden. It
// catches up when it is shown again. Finished messages are built once; the reply being written
// follows its text with LiveMarkdown (only changed blocks are rebuilt).

import { renderMarkdown, LiveMarkdown } from './render.js';
import { chatIcon } from './view.js';
import { toast } from './dialog.js';
import { errorText, modelDisplayName } from './chatfmt.js';
import { sideMeta, sideHistory, applySideEvent, sideHistoryAsk, sideMachineKey } from './sidefmt.js';
import { chooseHistory } from './historychoice.js';
import { machineName } from './modelpick.js';
import { $ } from '../dom.js';

const SEE_MACHINE_KEY = 'observatory.side.seeMainMachine';
// S12a: whether the panel is open is kept for this window's session only (sessionStorage: a
// reload keeps it, a restart doesn't); it starts closed unless Settings says "Open" (pages/chat.js).
const OPEN_KEY = 'observatory.side.open';
// Routine rechecks (the window shown again, the model list loaded) ask the computer for model
// details at most this often. Settings changes and Retry check at once; Rust rechecks on send.
const RECHECK_MS = 30_000;

function store(key) {
  try { return key === OPEN_KEY ? sessionStorage : localStorage; } catch { return null; }
}
function remember(key, value) {
  try { store(key)?.setItem(key, value); } catch { /* a convenience only */ }
}
function recall(key) {
  try { return store(key)?.getItem(key) ?? null; } catch { return null; }
}

/**
 * Starts the panel. `api` is chat/api.js's; `mainChatId()` the chat on
 * screen (null for a new one); `isVisible()` whether the
 * Chat page is on screen; `onCopy(text, button)`, `onLink(link)` and `onPreview(code)` are the
 * Chat page's own; `onOpen()` runs before the panel opens (S15: another panel makes room).
 * Returns { sync(), toggle(), setOpen(bool), catchUp(), isOpen() }.
 */
export function startSideChat({ api, mainChatId, isVisible, onCopy, onLink, onPreview, onOpen = null }) {
  const page = $('.page[data-page="chat"]'); // .content carries data-page too
  const panel = $('#side-panel');
  const toggleBtn = $('#side-toggle');
  const closeBtn = $('#side-close');
  const clearBtn = $('#side-clear');
  const seeEl = $('#side-see');
  const seeLabel = $('#side-see-label');
  const listEl = $('#side-messages');
  const form = $('#side-composer');
  const destinationEl = $('#side-destination');
  const feedbackEl = $('#side-feedback');
  const errorLabel = $('#side-error');
  const retryBtn = $('#side-retry');
  const noteEl = $('#side-note');
  const input = $('#side-input');
  const sendBtn = $('#side-send');
  const mainInput = $('#chat-input');

  const messages = []; // { role, content, machine, live?, model?, sawMainChat?, stopped?, error?, chosen? }
  const built = new WeakMap(); // finished message → its element
  let live = null; // { reply, el, md, body }
  let running = false;
  let frame = 0;
  let dirty = false;
  let destination = null;
  let destinationError = '';
  let sendError = '';
  let checking = false;
  let checkId = 0;
  let checkedAt = 0;
  let checkTimer = 0;
  let shareMachine = recall(SEE_MACHINE_KEY);

  toggleBtn.append(chatIcon('panel'));
  closeBtn.append(chatIcon('close'));
  clearBtn.append(chatIcon('trash'));

  const shown = () => !panel.hidden && isVisible() && !document.hidden;
  // H7: another computer is its address and its connection, so turning the connection off and
  // on (or a reassigned address) is a different machine for sharing and for earlier messages.
  const machineKey = (target) => sideMachineKey(target);

  function rememberSharing(machine) {
    shareMachine = machine;
    remember(SEE_MACHINE_KEY, machine ?? '');
  }

  /** `force`: check now (the routing changed, Retry, a refused send). */
  function refreshDestination({ force = false } = {}) {
    if (panel.hidden) {
      if (force) checkedAt = 0; // checked when the panel opens
      return;
    }
    if (!force && (checking || Date.now() - checkedAt < RECHECK_MS)) return;
    clearTimeout(checkTimer);
    // A short wait folds the window's "shown" and the model list's reload into one check.
    checkTimer = setTimeout(checkDestination, force ? 0 : 250);
  }

  async function checkDestination() {
    checkTimer = 0;
    if (panel.hidden) return;
    const id = ++checkId;
    checking = true;
    sync();
    try {
      const status = await api.sideDestination();
      if (id !== checkId) return;
      destination = status.destination;
      destinationError = status.error ?? '';
      if (shareMachine && shareMachine !== machineKey(destination)) rememberSharing(null);
    } catch (err) {
      if (id !== checkId) return;
      destination = null;
      destinationError = errorText(err);
    } finally {
      if (id === checkId) {
        checking = false;
        checkedAt = Date.now();
        sync();
      }
    }
  }

  function emptyEl() {
    const box = document.createElement('div');
    box.className = 'side-empty';
    box.append(chatIcon('panel', 'md'));
    const p = document.createElement('p');
    p.textContent = 'Ask something on the side: a definition, a quick check, a rewording. It won’t clutter your main chat or use its memory.';
    box.append(p);
    if (mainChatId() && !seeEl.disabled) {
      const hint = document.createElement('p');
      hint.className = 'side-empty-hint';
      hint.textContent = seeEl.checked
        ? 'It can see a read-only copy of the chat on the left.'
        : 'Turn on “Can see main chat” to ask about the conversation on the left.';
      box.append(hint);
    }
    return box;
  }

  function errorEl(text) {
    const e = document.createElement('div');
    e.className = 'msg-error';
    e.append(chatIcon('alert'), document.createTextNode(text));
    return e;
  }

  function actionsEl(m) {
    const bar = document.createElement('div');
    bar.className = 'side-actions';
    const use = document.createElement('button');
    use.type = 'button';
    use.className = 'btn btn-small side-use';
    use.title = 'Copy this answer into the main message box';
    use.append(chatIcon('arrowDown'), document.createTextNode('Use in message box'));
    use.addEventListener('click', () => {
      const before = mainInput.value;
      mainInput.value = before.trim() ? `${before.trimEnd()}\n\n${m.content}` : m.content;
      mainInput.dispatchEvent(new Event('input', { bubbles: true }));
      mainInput.focus();
      mainInput.setSelectionRange(mainInput.value.length, mainInput.value.length);
      toast('Added to your message box.');
    });
    const copy = document.createElement('button');
    copy.type = 'button';
    copy.className = 'icon-btn small';
    copy.title = 'Copy';
    copy.setAttribute('aria-label', 'Copy this answer');
    copy.append(chatIcon('copy'));
    copy.addEventListener('click', () => onCopy(m.content, copy));
    const meta = document.createElement('span');
    meta.className = 'msg-meta side-meta';
    meta.textContent = sideMeta(m);
    bar.append(use, copy, meta);
    return bar;
  }

  /** A finished message, built once. */
  function messageEl(m) {
    let el = built.get(m);
    if (el) return el;
    el = document.createElement('div');
    el.className = `side-msg side-${m.role}`;
    if (m.role === 'user') {
      el.textContent = m.content;
    } else {
      if (m.content) el.append(renderMarkdown(m.content));
      if (m.error) el.append(errorEl(m.error));
      else if (m.stopped && !m.content) el.append(errorEl('Stopped before it wrote anything.'));
      if (m.content) el.append(actionsEl(m));
      const choice = sideHistoryAsk(m);
      if (choice && !m.chosen) el.append(historyChoiceEl(m, choice));
    }
    built.set(m, el);
    return el;
  }

  /**
   * Review step 1: earlier main-chat messages were for another computer and the main chat has
   * no choice for this one, so they were left out. The same choice the main chat asks for.
   */
  function historyChoiceEl(m, { chatId, model, ask }) {
    const line = document.createElement('p');
    line.className = 'side-history-note';
    line.append(document.createTextNode('Earlier main-chat messages were for another computer, so they were left out. '));
    const choose = document.createElement('button');
    choose.type = 'button';
    choose.className = 'btn btn-small';
    choose.textContent = `Choose what ${ask.host} gets…`;
    choose.addEventListener('click', async () => {
      choose.disabled = true;
      const result = await chooseHistory(api, { chatId, model }, ask);
      choose.disabled = false;
      if (result === 'saved') {
        m.chosen = true;
        built.delete(m);
        schedule();
        toast('Saved for the main chat. Ask again to use it.');
      } else if (result) {
        toast(result, { kind: 'error' });
      }
    });
    line.append(choose);
    return line;
  }

  function liveEl(reply) {
    const el = document.createElement('div');
    el.className = 'side-msg side-assistant is-live';
    const md = new LiveMarkdown();
    const dots = document.createElement('span');
    dots.className = 'typing';
    dots.setAttribute('aria-hidden', 'true');
    for (let i = 0; i < 3; i++) dots.append(document.createElement('i'));
    const status = document.createElement('div');
    status.className = 'side-status';
    status.append(dots);
    el.append(md.el, status);
    return { reply, el, md, status };
  }

  function draw() {
    frame = 0;
    if (!shown()) return; // drawn when it is shown again
    dirty = false;
    const stick = listEl.scrollHeight - listEl.scrollTop - listEl.clientHeight < 80;
    if (!messages.length) {
      listEl.replaceChildren(emptyEl()); // cheap, and its hint follows the switch
    } else {
      const want = messages.map((m) => (live && m === live.reply ? live.el : messageEl(m)));
      const have = [...listEl.children];
      if (want.length !== have.length || want.some((el, i) => el !== have[i])) listEl.replaceChildren(...want);
      if (live) {
        live.md.update(live.reply.content);
        live.status.hidden = Boolean(live.reply.content);
      }
    }
    if (stick) listEl.scrollTop = listEl.scrollHeight;
  }

  function schedule() {
    dirty = true;
    if (!frame) frame = requestAnimationFrame(draw);
  }

  function sync() {
    sendBtn.classList.toggle('is-stop', running);
    sendBtn.replaceChildren(chatIcon(running ? 'stop' : 'send', 'md'));
    sendBtn.setAttribute('aria-label', running ? 'Stop' : 'Send');
    sendBtn.title = running ? 'Stop (Esc)' : 'Send (Enter)';
    const machine = machineKey(destination);
    const label = destination?.remote ? machineName(destination.origin) : 'this PC';
    const where = destination?.remote ? destination.origin : '';
    if (destinationEl.title !== where) destinationEl.title = where;
    const route = checking ? 'Checking destination…' : destination
      ? `→ ${modelDisplayName(destination.model)} · ${label}`
      : 'No Side Chat destination';
    if (destinationEl.textContent !== route) destinationEl.textContent = route;
    const problem = sendError || (!checking && destinationError) || '';
    if (errorLabel.textContent !== problem) errorLabel.textContent = problem;
    feedbackEl.hidden = !problem;
    retryBtn.hidden = checking || !destinationError;
    const available = Boolean(destination && !checking && !destinationError);
    sendBtn.disabled = !running && (!input.value.trim() || !available);
    const hasMain = Boolean(mainChatId());
    seeEl.checked = Boolean(hasMain && machine && shareMachine === machine);
    seeEl.disabled = !hasMain || !available;
    seeLabel.classList.toggle('is-off', seeEl.disabled);
    seeLabel.title = !hasMain ? 'Open or start a main chat first' : available
      ? `Include a read-only copy of the main chat when sending to ${label}`
      : 'Wait for a Side Chat destination';
    const note = machine && messages.some((m) => m.machine !== machine)
      ? 'Only messages for this computer are included.'
      : 'Not saved. Gone when you clear it or close Observatory.';
    if (noteEl.textContent !== note) noteEl.textContent = note;
    clearBtn.disabled = !messages.length;
    if (!messages.length && !panel.hidden) schedule(); // the empty state's hint follows the main chat
  }

  function autosize() {
    input.style.height = 'auto';
    input.style.height = `${Math.min(input.scrollHeight, 160)}px`;
  }

  async function send() {
    const text = input.value.trim();
    if (!text || running || !destination || checking || destinationError) return;
    const target = destination;
    const machine = machineKey(target);
    const mainId = shareMachine === machine ? mainChatId() : null;
    sendError = '';
    input.value = '';
    autosize();
    const question = { role: 'user', content: text, machine };
    messages.push(question);
    // mainChatId and sideModel let the reply offer the main chat's history choice.
    const reply = { role: 'assistant', content: '', live: true, sawMainChat: null, machine, mainChatId: mainId, sideModel: target.model };
    const history = sideHistory(messages.filter((m) => m.machine === machine));
    messages.push(reply);
    live = liveEl(reply);
    running = true;
    sync();
    schedule();
    listEl.scrollTop = listEl.scrollHeight;
    let started = false;
    const finish = () => {
      reply.live = false;
      if (live?.reply === reply) live = null;
      running = false;
      sync();
      schedule();
    };
    try {
      await api.sideSend(history, mainId, target, (ev) => {
        if (ev?.type === 'start') started = true;
        const redraw = applySideEvent(reply, ev);
        if (ev?.type === 'done') finish();
        else if (redraw) schedule();
      });
    } catch (err) {
      if (started) {
        reply.error = errorText(err);
      } else {
        const index = messages.indexOf(question);
        if (index !== -1) {
          messages.splice(index, 2);
          // Keep the refused question. Anything typed since stays below it.
          const typed = input.value.trim();
          input.value = typed && typed !== text ? `${text}\n\n${input.value}` : text;
          autosize();
        }
        sendError = errorText(err);
        refreshDestination({ force: true });
      }
      finish();
    }
  }

  async function stop() {
    if (!running) return;
    try {
      await api.sideStop();
    } catch (err) {
      toast(`Could not stop the side reply. ${errorText(err)}`, { kind: 'error' });
    }
  }

  function setOpen(open) {
    if (panel.hidden === !open) return;
    if (open) onOpen?.();
    panel.hidden = !open;
    page.classList.toggle('side-open', open);
    toggleBtn.classList.toggle('is-on', open);
    toggleBtn.setAttribute('aria-expanded', String(open));
    remember(OPEN_KEY, open ? '1' : '0');
    sync();
    if (open) {
      refreshDestination({ force: !checkedAt });
      schedule();
      input.focus();
    }
  }

  // Code-block buttons and links in side replies (delegated, as in the main chat).
  listEl.addEventListener('click', (e) => {
    const link = e.target.closest('a.md-link');
    if (link) {
      e.preventDefault();
      onLink(link);
      return;
    }
    const code = () => e.target.closest('.md-code')?.querySelector('pre')?.textContent ?? '';
    const copy = e.target.closest('[data-copy="code"]');
    if (copy) onCopy(code(), copy);
    else if (e.target.closest('[data-preview="code"]')) onPreview(code());
  });
  listEl.addEventListener('keydown', (e) => {
    const link = e.target.closest?.('a.md-link');
    if (link && e.key === 'Enter') {
      e.preventDefault();
      onLink(link);
    }
  });

  toggleBtn.addEventListener('click', () => setOpen(panel.hidden));
  closeBtn.addEventListener('click', () => {
    setOpen(false);
    toggleBtn.focus();
  });
  clearBtn.addEventListener('click', () => {
    if (running) stop();
    messages.length = 0;
    live = null;
    listEl.replaceChildren();
    sync();
    schedule();
    input.focus();
  });
  form.addEventListener('submit', (e) => {
    e.preventDefault();
    if (running) stop();
    else send();
  });
  retryBtn.addEventListener('click', () => {
    sendError = '';
    refreshDestination({ force: true });
  });
  input.addEventListener('input', () => {
    autosize();
    sync();
  });
  input.addEventListener('keydown', (e) => {
    if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) {
      e.preventDefault();
      if (!sendBtn.disabled && !running) send();
    } else if (e.key === 'Escape') {
      // Only the side reply: the main chat's Escape handler must not see this key.
      e.stopPropagation();
      if (running) stop();
      else setOpen(false);
    }
  });
  seeEl.addEventListener('change', () => {
    if (!seeEl.disabled) rememberSharing(seeEl.checked ? machineKey(destination) : null);
    sync();
  });

  sync();
  if (recall(OPEN_KEY) === '1') setOpen(true);
  // Forget the old "remembered across restarts" value (S8a kept it in localStorage).
  try {
    localStorage.removeItem(OPEN_KEY);
    localStorage.removeItem('observatory.side.seeMain'); // old choice had no machine
  } catch { /* nothing to forget */ }

  return {
    /** The main chat changed. */
    sync,
    refreshDestination,
    toggle: () => setOpen(panel.hidden),
    setOpen,
    isOpen: () => !panel.hidden,
    /** Whether this window session already chose open or closed (then Settings doesn't). */
    sessionChose: () => recall(OPEN_KEY) !== null,
    /** The Chat page or the window became visible: draw what was missed. */
    catchUp() {
      if (dirty || frame) schedule();
      refreshDestination();
    },
    /** What the panel holds (the self-test reads it). */
    state: () => ({ messages: messages.length, running, seeMain: seeEl.checked }),
  };
}
