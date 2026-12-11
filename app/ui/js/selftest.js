// The app's end-to-end chat self-test, page side. Only runs when the core says the chat
// self-test is on (OBSERVATORY_SELFTEST_CHAT, with a fake Ollama and a temporary data folder).
//
// It drives the real UI as a person would: opens Chat, picks the model, types into the
// composer and presses Send, waits for the saved reply to render, then opens Settings. What it
// saw goes to the core in one `selftest_report`, which checks it against the files it wrote.
// Every wait has a limit; a step that fails is reported as `chat_error`, never left hanging.

import { navigate } from './shell.js';
import { caught } from './diag.js';
import { runPreviewSelftest } from './selftest-preview.js';
import { runContextSelftest } from './selftest-context.js';
import { runHistorySelftest } from './selftest-history.js';
import { runSetupSelftest } from './selftest-setup.js';
import { runRichTextSelftest } from './selftest-richtext.js';
import { $ } from './dom.js';

const STEP_MS = 8000;
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

async function waitFor(label, test, ms = STEP_MS) {
  const end = performance.now() + ms;
  for (;;) {
    const value = test();
    if (value) return value;
    if (performance.now() > end) throw new Error(`timed out waiting for ${label}`);
    await sleep(50);
  }
}

/** Opens a page by its route, as the rail does, and waits until it is shown. */
async function open(route) {
  navigate(route);
  try {
    await waitFor(`the ${route} page`, () => $(`.page[data-page="${route}"]`)?.hidden === false);
  } catch (err) {
    const pages = [...document.querySelectorAll('.page[data-page]')].map((p) => `${p.dataset.page}:${p.hidden ? 'hidden' : 'shown'}`);
    throw new Error(`${err.message} (hash ${location.hash}, pages ${pages.join(' ')})`);
  }
}

/**
 * Runs the chat steps and reports. `monitor.selftest` supplies the Monitor part of the report
 * (see pages/monitor.js); `mode` is the core's `selftest_mode` answer.
 */
export async function runChatSelftest({ tauri, mode, monitor }) {
  const out = {};
  // Milliseconds per part, so a slow run shows where its time went.
  const timings = {};
  let mark = performance.now();
  const lap = (name) => {
    const now = performance.now();
    timings[name] = Math.round(now - mark);
    mark = now;
  };
  let fields = null;
  try {
    fields = await waitFor('live Monitor data', () => monitor.selftest.ready() && monitor.selftest.fields(), 15000);

    lap('monitor');

    // 1. Chat, with the model picked from the list.
    await open('chat');
    const modelEl = $('#chat-model');
    await waitFor('the model picker to be ready', () => !modelEl.disabled);
    modelEl.click(); // the anchored list (popover.js), as the owner opens it
    const option = await waitFor(`the model ${mode.model}`,
      () => [...document.querySelectorAll('.model-popover [role="option"]')].find((o) => o.dataset.id === mode.model));
    option.click();

    // 2. Type and send, through the composer's own events.
    const input = $('#chat-input');
    const send = $('#chat-send');
    input.focus();
    input.value = mode.prompt;
    input.dispatchEvent(new Event('input', { bubbles: true }));
    await waitFor('the Send button to be ready', () => !send.disabled);
    send.click();

    // 3. The `saved` event renders the stored reply in place of the live one. Stored messages
    // carry `data-stored`; the live reply and an interrupted one do not.
    const reply = await waitFor('the saved reply', () => {
      const rows = [...document.querySelectorAll('#chat-scroll .msg-assistant[data-stored="true"]')];
      return rows.find((r) => !r.classList.contains('is-live') && r.querySelector('.msg-body')?.textContent);
    });
    out.chat_reply_text = reply.querySelector('.msg-body').textContent;
    out.chat_saved = true;
    await waitFor('the composer to be free', () => !send.classList.contains('is-stop'));
    // The list already holds the seeded chats, so wait for the new one: it is the active item.
    await waitFor('the new chat in the list', () => $('#chat-list .chat-item.active .chat-item-title'));
    out.chat_list_titles = [...document.querySelectorAll('#chat-list .chat-item-title')].map((n) => n.textContent);

    // 3b. "What was sent" › Copy request (JSON): the core rebuilds the exact body it sent.
    const chatId = $('#chat-list .chat-item.active')?.dataset.id;
    try {
      if (!chatId || !reply.dataset.id) throw new Error('the reply or its chat has no id');
      out.request_body = await tauri.core.invoke('chat_request_body', { chatId, messageId: reply.dataset.id });
    } catch (err) {
      out.request_body = { error: String(err?.message ?? err) };
    }

    lap('chat');

    // 4. Settings, with the log folder row that the About card shows.
    await open('settings');
    await waitFor('the Settings page to render', () => {
      const page = $('.page[data-page="settings"]');
      return page.querySelector('.settings-panel:not([hidden]) .set-card') && page.querySelector('[data-log-dir]')?.dataset.logDir;
    });
    out.settings_rendered = true;
    lap('settings');

    // 5. Side chat and the HTML preview's isolation (2d-5, js/selftest-preview.js).
    Object.assign(out, await runPreviewSelftest({ tauri, mode, waitFor, open }));
    lap('side_chat_and_preview');

    // 6. S5: a visible retry, a compaction round trip and a refused oversized chat
    // (js/selftest-context.js).
    out.context = await runContextSelftest({ mode, waitFor, open });
    lap('context');

    // 7. S6a: the virtualised list, a windowed long chat and versions of a message
    // (js/selftest-history.js).
    out.history = await runHistorySelftest({ mode, waitFor, open });
    lap('history');

    // 8. S8a: the Local AI control, the setup's system check and a download through the fake
    // Ollama (js/selftest-setup.js).
    out.setup = await runSetupSelftest({ waitFor });
    lap('setup');

    // 9. S11: maths drawn by KaTeX and code coloured by Prism's worker, under the real CSP
    // (js/selftest-richtext.js).
    out.richtext = await runRichTextSelftest();
    lap('richtext');
  } catch (err) {
    out.chat_error = String(err?.message ?? err);
  }
  out.chat_saved ??= false;
  out.settings_rendered ??= false;
  await sleep(300); // let a late error surface
  out.js_errors = caught.slice();
  out.timings_ms = timings;
  const base = fields ?? { samples_received: 0, cpu_text: '', ram_text: '', gpu_text: '', vram_text: '', chart_points: 0 };
  await tauri.core.invoke('selftest_report', { report: { ...base, ...out } }).catch(() => {});
}
