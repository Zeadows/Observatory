// Side chat panel, ported from LOCAL (public/js/side.js): a panel beside the main chat for quick
// questions. Kept in this page only: never saved, never added to the main chat. "Can see main
// chat" lets the core send a read-only copy of the main chat as background (attached files are
// named, never included). Each answer has "Use in message box" and Copy. No tools.
//
// Live-view rule: stream events only change the reply's state; the panel is drawn at most once
// per animation frame, and not at all while it, the Chat page or the window is hidden. It
// catches up when it is shown again. Finished messages are built once; the reply being written
// follows its text with LiveMarkdown (only changed blocks are rebuilt).

import { renderMarkdown, LiveMarkdown } from './render.js';
import { chatIcon } from './view.js';
import { toast } from './dialog.js';
import { errorText } from './chatfmt.js';
import { sideMeta, sideHistory, applySideEvent } from './sidefmt.js';
import { $ } from '../dom.js';

const SEE_KEY = 'observatory.side.seeMain';
// S12a: whether the panel is open is kept for this window's session only (sessionStorage: a
// reload keeps it, a restart doesn't); it starts closed unless Settings says "Open" (pages/chat.js).
const OPEN_KEY = 'observatory.side.open';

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
 * Starts the panel. `api` is chat/api.js's (sideSend, sideStop); `mainChatId()` the chat on
 * screen (null for a new one); `reachable()` whether Ollama answered; `isVisible()` whether the
 * Chat page is on screen; `onCopy(text, button)`, `onLink(link)` and `onPreview(code)` are the
 * Chat page's own. Returns { sync(), toggle(), setOpen(bool), catchUp(), isOpen() }.
 */
export function startSideChat({ api, mainChatId, reachable, isVisible, onCopy, onLink, onPreview }) {
  const page = $('.page[data-page="chat"]'); // .content carries data-page too
  const panel = $('#side-panel');
  const toggleBtn = $('#side-toggle');
  const closeBtn = $('#side-close');
  const clearBtn = $('#side-clear');
  const seeEl = $('#side-see');
  const seeLabel = $('#side-see-label');
  const listEl = $('#side-messages');
  const form = $('#side-composer');
  const input = $('#side-input');
  const sendBtn = $('#side-send');
  const mainInput = $('#chat-input');

  const messages = []; // { role, content, live?, model?, sawMainChat?, stopped?, error? }
  const built = new WeakMap(); // finished message → its element
  let live = null; // { reply, el, md, body }
  let running = false;
  let frame = 0;
  let dirty = false;

  toggleBtn.append(chatIcon('panel'));
  closeBtn.append(chatIcon('close'));
  clearBtn.append(chatIcon('trash'));

  const shown = () => !panel.hidden && isVisible() && !document.hidden;

  function emptyEl() {
    const box = document.createElement('div');
    box.className = 'side-empty';
    box.append(chatIcon('panel', 'md'));
    const p = document.createElement('p');
    p.textContent = 'Ask something on the side: a definition, a quick check, a rewording. It won’t clutter your main chat or use its memory.';
    const hint = document.createElement('p');
    hint.className = 'side-empty-hint';
    hint.textContent = seeEl.checked && mainChatId()
      ? 'It can see a read-only copy of the chat on the left.'
      : 'Turn on “Can see main chat” to ask about the conversation on the left.';
    box.append(p, hint);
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
    }
    built.set(m, el);
    return el;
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
    const ok = reachable() !== false;
    sendBtn.disabled = !running && (!input.value.trim() || !ok);
    const hasMain = Boolean(mainChatId());
    seeEl.disabled = !hasMain;
    seeLabel.classList.toggle('is-off', !hasMain);
    seeLabel.title = hasMain
      ? 'Give the side chat a read-only copy of the main chat as background'
      : 'Open or start a main chat first';
    clearBtn.disabled = !messages.length;
    if (!messages.length && !panel.hidden) schedule(); // the empty state's hint follows the main chat
  }

  function autosize() {
    input.style.height = 'auto';
    input.style.height = `${Math.min(input.scrollHeight, 160)}px`;
  }

  async function send() {
    const text = input.value.trim();
    if (!text || running) return;
    input.value = '';
    autosize();
    const question = { role: 'user', content: text };
    messages.push(question);
    const reply = { role: 'assistant', content: '', live: true, sawMainChat: null };
    const history = sideHistory(messages);
    messages.push(reply);
    live = liveEl(reply);
    running = true;
    sync();
    schedule();
    listEl.scrollTop = listEl.scrollHeight;
    const mainId = seeEl.checked ? mainChatId() : null;
    const finish = () => {
      reply.live = false;
      if (live?.reply === reply) live = null;
      running = false;
      sync();
      schedule();
    };
    try {
      await api.sideSend(history, mainId, (ev) => {
        const redraw = applySideEvent(reply, ev);
        if (ev?.type === 'done') finish();
        else if (redraw) schedule();
      });
    } catch (err) {
      reply.error = errorText(err);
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
    panel.hidden = !open;
    page.classList.toggle('side-open', open);
    toggleBtn.classList.toggle('is-on', open);
    toggleBtn.setAttribute('aria-expanded', String(open));
    remember(OPEN_KEY, open ? '1' : '0');
    sync();
    if (open) {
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
  input.addEventListener('input', () => {
    autosize();
    sync();
  });
  input.addEventListener('keydown', (e) => {
    if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) {
      e.preventDefault();
      if (!running) send();
    } else if (e.key === 'Escape') {
      // Only the side reply: the main chat's Escape handler must not see this key.
      e.stopPropagation();
      if (running) stop();
      else setOpen(false);
    }
  });
  seeEl.checked = recall(SEE_KEY) === '1';
  seeEl.addEventListener('change', () => {
    remember(SEE_KEY, seeEl.checked ? '1' : '0');
    if (!messages.length) schedule();
  });

  sync();
  if (recall(OPEN_KEY) === '1') setOpen(true);
  // Forget the old "remembered across restarts" value (S8a kept it in localStorage).
  try { localStorage.removeItem(OPEN_KEY); } catch { /* nothing to forget */ }

  return {
    /** The main chat or Ollama's state changed. */
    sync,
    toggle: () => setOpen(panel.hidden),
    setOpen,
    isOpen: () => !panel.hidden,
    /** Whether this window session already chose open or closed (then Settings doesn't). */
    sessionChose: () => recall(OPEN_KEY) !== null,
    /** The Chat page or the window became visible: draw what was missed. */
    catchUp() {
      if (dirty || frame) schedule();
    },
    /** What the panel holds (the self-test reads it). */
    state: () => ({ messages: messages.length, running, seeMain: seeEl.checked }),
  };
}
