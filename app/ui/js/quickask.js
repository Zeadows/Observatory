// S18a: the quick ask box (quick.html), a small window that a global shortcut opens. The core
// owns the window, the shortcut and what may be sent (src/quick_ask/, src/chat/service/quick.rs);
// this page takes the question, streams the answer and tells the core how tall it needs to be.
//
// Its capability (capabilities/quick-ask.json) allows only listening to events, its own six
// commands, opening a checked web link and log_ui_error, so nothing here may call anything else.
//
// The window is hidden, not closed, so the page lives on: a running answer is there when the box
// opens again. Drawing uses timers, not animation frames, which stop in a hidden window.

import { sendKeyNow } from './settings/interface.js';
import { announce } from './announce.js';
import { renderMarkdown, LiveMarkdown, wireReplyControls } from './chat/render.js';
import { startMathCopy } from './chat/richtext.js';
import { newTurn, applyEvent, isLive } from './chat/stream.js';
import { errorText, linkForBrowser, outboundLinkDialog } from './chat/chatfmt.js';
import { confirmDialog } from './chat/dialog.js';
import { $, el, setText, setHidden } from './dom.js';
import {
  localDay, pickModel, gameNote, waitText, keyHints, keyAction, startsAfresh, endText,
} from './quickaskfmt.js';

/** The core's event each time it shows the box (quick_ask/window.rs SHOWN). */
export const SHOWN_EVENT = 'quick-ask-shown';
const DRAW_MS = 40;
const INPUT_MAX = 160;
/** Room for a question about a link, which is a dialog over the box. */
const DIALOG_HEIGHT = 300;

export function startQuickAsk(tauri) {
  const invoke = (cmd, args) => tauri.core.invoke(cmd, args);
  const input = $('#quick-input');
  const sendBtn = $('#quick-send');
  const stopBtn = $('#quick-stop');
  const noteEl = $('#quick-note');
  const retryBtn = $('#quick-retry');
  const threadEl = $('#quick-thread');
  const exchangesEl = $('#quick-exchanges');
  const modelEl = $('#quick-model');
  const keysEl = $('#quick-keys');
  const actionsEl = $('#quick-actions');
  const copyBtn = $('#quick-copy');

  let offer = null; // the core's quick_ask_state
  let chosen = null; // a model picked in the box
  let loading = null; // the state being asked for
  let exchanges = []; // { turn, md, body, status, end, answer }
  let chatId = null; // the chat a follow-up belongs to
  let live = null; // the exchange being written
  let sending = false;
  let stopping = false;
  let problem = ''; // why the last question was not sent, or something else that failed
  let finishedAt = 0;
  let leftAt = 0;
  let timer = 0;
  let height = 0;
  let asking = false; // a dialog is open

  const running = () => sending || live !== null;

  // ---- drawing ------------------------------------------------------------------------------

  function fit() {
    const box = $('#quick');
    const thread = exchanges.length ? exchangesEl.offsetHeight + 24 : 0;
    let need = 2 + thread; // the border
    for (const part of box.children) if (part !== threadEl && !part.hidden) need += part.offsetHeight;
    if (asking) need = Math.max(need, DIALOG_HEIGHT);
    if (need === height) return;
    height = need;
    invoke('quick_ask_fit', { height: need }).catch(() => {});
  }

  function draw() {
    timer = 0;
    const stick = threadEl.scrollHeight - threadEl.scrollTop - threadEl.clientHeight < 60;
    if (live) {
      live.md.update(live.turn.content);
      const status = live.turn.content ? '' : waitText(live.turn, { stopping });
      setText(live.status, status);
      setHidden(live.status, !status);
    }
    const note = problem || offer?.error || (exchanges.length ? '' : gameNote(offer?.gameMode));
    setText(noteEl.firstElementChild, note);
    noteEl.classList.toggle('is-error', Boolean(problem || offer?.error));
    setHidden(retryBtn, Boolean(problem) || !offer?.error);
    setHidden(noteEl, !note);
    setHidden(threadEl, !exchanges.length);
    setHidden(sendBtn, running());
    setHidden(stopBtn, !running());
    stopBtn.disabled = stopping || !chatId;
    sendBtn.disabled = !input.value.trim() || (offer !== null && !modelEl.value);
    setHidden(actionsEl, !exchanges.length || running());
    setHidden(copyBtn, !exchanges.at(-1)?.answer);
    const hints = keyHints({ running: running(), thread: exchanges.length > 0, sendKey: sendKeyNow() });
    const key = JSON.stringify(hints);
    if (keysEl.dataset.key !== key) {
      keysEl.dataset.key = key;
      keysEl.replaceChildren(...hints.flatMap(([k, words], i) => [
        ...(i ? [document.createTextNode(' · ')] : []), el('kbd', '', k), document.createTextNode(` ${words}`),
      ]));
    }
    fit();
    if (stick) threadEl.scrollTop = threadEl.scrollHeight;
  }

  function schedule() {
    if (!timer) timer = setTimeout(draw, DRAW_MS);
  }

  function autosize() {
    input.style.height = 'auto';
    input.style.height = `${Math.min(input.scrollHeight, INPUT_MAX)}px`;
  }

  function drawModels() {
    const models = offer?.models ?? [];
    const key = JSON.stringify(models);
    if (modelEl.dataset.key !== key) {
      modelEl.dataset.key = key;
      modelEl.replaceChildren(...(models.length
        ? models.map((m) => new Option(m.label, m.name))
        : [new Option('No model on this PC', '')]));
    }
    modelEl.disabled = !models.length;
    modelEl.value = pickModel(offer, chosen);
  }

  /** Asks the core for the models on this PC and Game mode; one request at a time. */
  function refresh() {
    loading ??= invoke('quick_ask_state').then((state) => {
      offer = state;
      drawModels();
    }, (err) => {
      offer = { models: [], model: null, error: errorText(err), gameMode: null };
      drawModels();
    }).finally(() => {
      loading = null;
      schedule();
    });
    return loading;
  }

  // ---- asking -------------------------------------------------------------------------------

  function addExchange(question) {
    const root = el('div', 'quick-exchange');
    const body = el('div', 'quick-answer');
    const md = new LiveMarkdown();
    const status = el('p', 'quick-status');
    const end = el('p', 'quick-end');
    end.hidden = true;
    body.append(md.el);
    root.append(el('p', 'quick-question', question), body, status, end);
    exchangesEl.append(root);
    const exchange = { root, turn: newTurn(Date.now()), md, body, status, end, answer: '' };
    exchanges.push(exchange);
    return exchange;
  }

  function finish(exchange) {
    if (live !== exchange) return;
    const { turn } = exchange;
    live = null;
    stopping = false;
    finishedAt = Date.now();
    exchange.answer = turn.saved?.content ?? turn.unsaved?.content ?? turn.content;
    exchange.body.replaceChildren(renderMarkdown(exchange.answer));
    exchange.status.hidden = true;
    const text = endText(turn);
    setText(exchange.end, text);
    setHidden(exchange.end, !text);
    announce(text || 'Answer finished.');
    schedule();
  }

  async function send() {
    const content = input.value.trim();
    if (!content || running()) return;
    sending = true;
    problem = '';
    draw();
    if (!offer || loading) await refresh(); // Enter pressed before the models were known
    const model = modelEl.value;
    if (!model) {
      sending = false;
      draw();
      return;
    }
    const exchange = addExchange(content);
    live = exchange;
    input.value = '';
    autosize();
    const onEvent = (event) => {
      const changed = applyEvent(exchange.turn, event, Date.now());
      if (changed.has('start')) chatId = exchange.turn.chatId ?? chatId;
      if (changed.has('saved') || changed.has('saveFailed')) finish(exchange);
      else schedule();
    };
    const channel = new tauri.core.Channel();
    channel.onmessage = onEvent;
    schedule();
    threadEl.scrollTop = threadEl.scrollHeight;
    try {
      const start = await invoke('quick_ask_send', {
        content, model, day: localDay(), followUp: exchanges.length > 1 ? chatId : null, onEvent: channel,
      });
      chatId = start?.chat?.id ?? chatId;
    } catch (err) {
      // Not sent: the question goes back into the box (before anything typed meanwhile).
      exchange.root.remove();
      exchanges = exchanges.filter((x) => x !== exchange);
      if (live === exchange) live = null;
      input.value = input.value.trim() ? `${content}\n${input.value}` : content;
      autosize();
      problem = errorText(err);
      announce(problem, { priority: 'assertive' });
    } finally {
      sending = false;
      schedule();
    }
  }

  function stop() {
    if (!live || !chatId || stopping) return;
    stopping = true;
    draw();
    invoke('quick_ask_stop', { chatId }).then((was) => {
      if (!was) stopping = false; // it had just finished; its end is on the way
    }, (err) => {
      stopping = false;
      problem = `The answer could not be stopped. ${errorText(err)}`;
    }).finally(schedule);
  }

  /** Empties the box for a new question; what is typed stays. */
  function fresh() {
    if (running()) return;
    exchanges = [];
    exchangesEl.replaceChildren();
    chatId = null;
    problem = '';
    finishedAt = 0;
    draw();
    input.focus();
  }

  const hide = () => invoke('quick_ask_hide').catch(() => {});

  // ---- copy and links -----------------------------------------------------------------------

  async function copy(text, button) {
    try {
      await navigator.clipboard.writeText(text);
      const label = button.textContent;
      if (label === 'Copied') return;
      setText(button, 'Copied');
      announce('Copied.');
      setTimeout(() => setText(button, label), 1400);
    } catch {
      problem = 'Could not copy. Select the text and press Ctrl+C instead.';
      schedule();
    }
  }

  async function openLink(link) {
    const href = link.dataset.href;
    if (!href || asking) return;
    // The same question as in a chat; no file is ever read here.
    const question = outboundLinkDialog(link.textContent, href, { deceptive: Boolean(link.dataset.deceptive), readFiles: false });
    if (question) {
      asking = true;
      fit();
      const yes = await confirmDialog(question);
      asking = false;
      schedule();
      if (!yes) return;
    }
    invoke('open_external', { url: linkForBrowser(href) }).catch((err) => {
      problem = `Could not open the link. ${errorText(err)}`;
      schedule();
    });
  }

  // ---- wiring -------------------------------------------------------------------------------

  $('#quick-form').addEventListener('submit', (e) => {
    e.preventDefault();
    send();
  });
  input.addEventListener('input', () => {
    autosize();
    problem = '';
    schedule();
  });
  document.addEventListener('keydown', (e) => {
    if (asking || e.defaultPrevented) return; // the dialog's own keys
    const action = keyAction(e, { sendKey: sendKeyNow(), inInput: e.target === input });
    if (!action) return;
    e.preventDefault();
    if (action === 'hide') hide();
    else if (action === 'new') fresh();
    else send();
  });
  stopBtn.addEventListener('click', stop);
  retryBtn.addEventListener('click', refresh);
  modelEl.addEventListener('change', () => {
    chosen = modelEl.value;
    input.focus();
    schedule();
  });
  $('#quick-new').addEventListener('click', fresh);
  copyBtn.addEventListener('click', () => copy(exchanges.at(-1)?.answer ?? '', copyBtn));
  $('#quick-open').addEventListener('click', () => {
    invoke('quick_ask_open_chat', { chatId }).catch((err) => {
      problem = errorText(err);
      schedule();
    });
  });
  wireReplyControls(threadEl, { onLink: openLink, onCopy: copy, onPreview: () => {} });
  startMathCopy(document);
  window.addEventListener('blur', () => { leftAt = Date.now(); });
  // Maths, coloured code and a new text size change the height by themselves.
  if (typeof ResizeObserver === 'function') new ResizeObserver(schedule).observe(exchangesEl);

  function shown() {
    if (startsAfresh({ running: running(), finishedAt, leftAt, now: Date.now() })) fresh();
    height = 0; // the core may have placed it on another screen
    refresh();
    draw();
    input.focus();
  }
  Promise.resolve(tauri.event?.listen?.(SHOWN_EVENT, shown)).catch(() => {});
  autosize();
  shown();
  return { send, stop, fresh, isLive: () => Boolean(live && isLive(live.turn)) };
}
