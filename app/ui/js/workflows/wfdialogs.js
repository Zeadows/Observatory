// The workflow page's dialogs: what a workflow can do before it runs, the values a run starts
// with, what was sent to models, a long text in full, and the keyboard shortcuts. Text only ever
// goes in as text; formatted text goes through the chat's own renderer.

import { el } from '../dom.js';
import { svgIcon } from '../icons.js';
import { button, toggle } from '../settings/ui.js';
import { buildDialog } from '../chat/dialog.js';
import { previewShell } from '../chat/toolchips.js';
import { renderMarkdown } from '../chat/render.js';
import { modelDisplayName } from '../chat/chatfmt.js';
import { shortTime } from '../chat/historynote.js';
import { settingValue } from './wfdoc.js';
import { charsWord, tookText } from './wfrun.js';
import { wfShortcutList } from './wfkeys.js';

const ABILITY_ICONS = {
  model: ['M12 3l8 4.5v9L12 21l-8-4.5v-9z', 'M12 12l8-4.5M12 12v9M12 12L4 7.5'],
  read: ['M6 3h8l4 4v14H6z', 'M14 3v4h4M9 12h6M9 16h6'],
  search: ['M10.5 4a6.5 6.5 0 1 1 0 13a6.5 6.5 0 1 1 0-13z', 'M15.5 15.5L20 20'],
  write: ['M12 20h9', 'M16.5 3.5a2.1 2.1 0 0 1 3 3L7 19l-4 1 1-4Z'],
  chat: ['M4 5h16v11H9l-5 4z'],
  loop: ['M17 3l3 3-3 3', 'M4 11V9a3 3 0 0 1 3-3h13', 'M7 21l-3-3 3-3', 'M20 13v2a3 3 0 0 1-3 3H4'],
};

/**
 * What the workflow can do, before it first may. Resolves the keys agreed to (all of them), or
 * null. Nothing has run yet. With `look` there is nothing to agree to: it only shows the list.
 */
export function reviewDialog({ name, abilities, imported, look = false }) {
  return new Promise((resolve) => {
    const { dlg, form, actions, cancel, ok } = buildDialog({
      title: look ? `What “${name}” can do` : `Let “${name}” run?`,
      message: look ? 'Everything its boxes can do when it runs:' : imported
        ? 'It came from a file. Nothing in it has run yet. This is everything it can do:'
        : 'It can do something it could not do before. This is everything it can do:',
    });
    dlg.classList.add('wf-review');
    const list = el('ul', 'wf-abilities');
    for (const a of abilities) {
      const li = el('li', a.care ? 'is-care' : '');
      li.append(svgIcon(ABILITY_ICONS[a.kind] ?? []), el('span', null, a.text));
      list.append(li);
    }
    if (!abilities.length) list.append(el('li', null, 'Only work with text, inside Observatory.'));
    form.append(list, el('p', 'dialog-message wf-small', 'It can’t run programs or the coding agent. You are asked again when it can do something new.'), actions);
    ok.textContent = 'Allow and run';
    if (look) {
      cancel.textContent = 'Close';
      ok.remove();
    }
    let result = null;
    cancel.addEventListener('click', () => dlg.close());
    form.addEventListener('submit', () => { result = abilities.map((a) => a.key); });
    dlg.addEventListener('close', () => {
      dlg.remove();
      resolve(result);
    });
    dlg.showModal();
    cancel.focus();
  });
}

const VALUE_ON = /^\s*(true|yes|on|1)\s*$/i;

/**
 * The values of the workflow's Variable boxes for one run. `boxes`: the boxes ({ id, type,
 * settings }), `type`: their catalogue entry, `before`: what was given last time. Resolves
 * { id: value } or null.
 */
export function variablesDialog({ boxes, type, before }) {
  const of = (box, id) => settingValue(type.settings.find((s) => s.id === id), box.settings);
  return new Promise((resolve) => {
    const { dlg, form, actions, cancel, ok } = buildDialog({ title: 'Run with' });
    dlg.classList.add('form-dialog');
    const fields = el('div', 'form-fields');
    const readers = boxes.map((box, i) => {
      const kind = of(box, 'kind');
      const start = before?.[box.id] ?? of(box, 'value');
      const name = of(box, 'name') || 'Value';
      const id = `wf-var-${i}`;
      const field = el('div', 'dialog-field');
      const label = el('label', null, name);
      label.htmlFor = id;
      let input;
      if (kind === 'toggle') {
        const t = toggle(name, () => {});
        input = t.input;
        input.checked = VALUE_ON.test(String(start));
        field.append(label, t.el);
      } else {
        input = el(kind === 'number' ? 'input' : 'textarea', kind === 'number' ? '' : 'set-textarea wf-text');
        if (kind === 'number') {
          input.type = 'number';
          input.step = 'any';
          input.required = true;
        } else {
          input.rows = 3;
        }
        input.value = String(start);
        field.append(label, input);
      }
      input.id = id;
      fields.append(field);
      return () => [box.id, kind === 'toggle' ? input.checked : kind === 'number' ? Number(input.value) : input.value];
    });
    form.append(fields, actions);
    ok.textContent = 'Run';
    form.addEventListener('keydown', (e) => {
      if (e.key !== 'Enter' || !(e.ctrlKey || e.metaKey)) return;
      e.preventDefault();
      form.requestSubmit(ok);
    });
    let result = null;
    cancel.addEventListener('click', () => dlg.close());
    form.addEventListener('submit', () => { result = Object.fromEntries(readers.map((read) => read())); });
    dlg.addEventListener('close', () => {
      dlg.remove();
      resolve(result);
    });
    dlg.showModal();
    const first = fields.querySelector('input, textarea');
    first?.focus();
    first?.select?.();
  });
}

function pre(text, label) {
  const p = el('pre', 'preview-text sent-pre', text);
  p.tabIndex = 0;
  if (label) p.setAttribute('aria-label', label);
  return p;
}

function facts(parent, rows) {
  const dl = el('dl', 'sent-facts');
  for (const [k, v] of rows) if (v) dl.append(el('dt', null, k), el('dd', null, v));
  parent.append(dl);
}

function details(label, node) {
  const d = el('details', 'sent-details');
  d.append(el('summary', null, label), node);
  return d;
}

const ROLES = { system: 'System text', user: 'Message', assistant: 'Reply before' };
// A server of my own takes its options beside the messages, not in a list of their own.
const NOT_OPTIONS = new Set(['model', 'messages', 'stream', 'stream_options', 'truncate', 'options', 'think', 'format', 'response_format', 'chat_template_kwargs']);
/** The options of a request in words, in Ollama's form or the OpenAI chat API's. */
export function optionWords(body) {
  const think = body.think ?? body.chat_template_kwargs?.enable_thinking;
  return [
    ...Object.entries(body.options ?? {}),
    ...Object.entries(body).filter(([k, v]) => !NOT_OPTIONS.has(k) && typeof v !== 'object'),
    ...(think === undefined ? [] : [['think', think]]),
  ].map(([k, v]) => `${k} ${v}`).concat(body.format || body.response_format ? ['answer in the fields’ form'] : []).join(' · ');
}

function requestSection(parent, r, n, of) {
  const s = el('section', 'sent-section');
  parent.append(s);
  const search = r.kind === 'search';
  s.append(el('h3', 'sent-title', `${of > 1 ? `${n} of ${of} · ` : ''}${search ? 'A search in your collections' : modelDisplayName(r.model ?? '')}`));
  if (r.cut) s.append(el('p', 'set-note set-note-warn', 'This run sent so much that this request is kept shortened. The model got all of it.'));
  if (search) {
    facts(s, [['When', shortTime(r.at)], ['Where', 'On this PC'], ['Looked for', r.question]]);
    const found = r.passages ?? [];
    s.append(el('p', 'sent-sub', found.length ? `${found.length} passage${found.length === 1 ? '' : 's'} found:` : 'Nothing was found.'));
    for (const p of found) s.append(details([p.file, p.heading, p.place].filter(Boolean).join(', ') || 'Passage', pre(p.text ?? '')));
    return;
  }
  const body = r.body ?? {};
  const how = { notSent: 'Not sent', unconfirmed: 'Sent, no answer came' }[r.delivery];
  facts(s, [
    ['When', shortTime(r.at)],
    ['Sent to', `${r.destination} (${r.server ? 'your server, ' : ''}${r.remote ? 'another computer' : 'this PC'})`],
    ['Outcome', r.error || how || (r.stopped ? 'Stopped' : '')],
    ['Tokens', typeof r.promptTokens === 'number' ? `${r.promptTokens.toLocaleString('en')} read, ${(r.outputTokens ?? 0).toLocaleString('en')} written` : ''],
    ['Took', tookText(r.totalMs)],
    ['Options', optionWords(body) || 'None sent, so the model used its own'],
  ]);
  for (const m of body.messages ?? []) {
    s.append(el('p', 'sent-sub', `${ROLES[m.role] ?? m.role} · ${charsWord((m.content ?? '').length)}`), pre(m.content ?? '', ROLES[m.role]));
  }
  if (r.thinking) s.append(details('Its thinking', pre(r.thinking)));
  if (typeof r.reply === 'string') s.append(el('p', 'sent-sub', `What came back · ${charsWord(r.reply.length)}`), pre(r.reply, 'What came back'));
  s.append(details('The whole request as JSON', pre(JSON.stringify(body, null, 2))));
}

/** "What was sent": every request a box made in a run. */
export function sentDialog(title, requests) {
  const { dlg, body, close } = previewShell('What was sent', `By “${title}” in this run, exactly as it went.`, { className: 'sent-dialog' });
  if (!requests.length) body.append(el('p', 'preview-note', 'This box sent nothing in this run.'));
  requests.forEach((r, i) => requestSection(body, r, i + 1, requests.length));
  dlg.showModal();
  close.focus();
}

/** A text in full, formatted or plain, with a button to copy it. */
export function wfTextDialog(title, { text, as, cut = false }) {
  const { dlg, body, close } = previewShell(title, charsWord(text.length), { className: 'sent-dialog' });
  if (cut) body.append(el('p', 'set-note set-note-warn', 'Only the start is shown: it is very long. Save it to a file to have all of it.'));
  if (as === 'markdown') {
    const md = renderMarkdown(text);
    md.classList.add('wf-read');
    md.tabIndex = 0;
    body.append(md);
  } else {
    body.append(pre(text, title));
  }
  const bar = el('div', 'wf-bar');
  const copy = button('Copy', 'btn btn-small');
  const said = el('span', 'wf-small');
  said.setAttribute('role', 'status');
  copy.addEventListener('click', async () => {
    try {
      await navigator.clipboard.writeText(text);
      said.textContent = 'Copied';
    } catch {
      said.textContent = 'Could not copy';
    }
  });
  bar.append(copy, said);
  body.append(bar);
  dlg.showModal();
  close.focus();
}

export function wfShortcutsDialog(onClose) {
  const { dlg, body, close } = previewShell('Shortcuts', 'The keys work while the canvas has the focus.', { className: 'sent-dialog' });
  const columns = el('div', 'wf-keys');
  for (const [group, rows] of wfShortcutList()) {
    const s = el('section');
    s.append(el('h3', 'sent-title', group));
    const dl = el('dl');
    for (const [keys, what] of rows) {
      const dt = el('dt');
      for (const [i, one] of keys.split(' / ').entries()) {
        if (i) dt.append(' or ');
        dt.append(el('kbd', null, one));
      }
      dl.append(dt, el('dd', null, what));
    }
    s.append(dl);
    columns.append(s);
  }
  body.append(columns);
  dlg.addEventListener('close', onClose);
  dlg.showModal();
  close.focus();
}
