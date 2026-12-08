// "What was sent" (principle 9): one reply's request as the model got it, from the record the
// core stores with the reply (`message.request`). Opened from the reply's actions. Text nodes
// only; the system prompt and file starts are shown as plain text.

import { sentView, charsText } from './sentfmt.js';
import { previewShell, el, lookupDialog, skillDialog } from './toolchips.js';

function section(parent, title, sub) {
  const s = el('section', 'sent-section');
  s.append(el('h3', 'sent-title', title));
  if (sub) s.append(el('p', 'sent-sub', sub));
  parent.append(s);
  return s;
}

function facts(parent, rows) {
  const dl = el('dl', 'sent-facts');
  for (const [k, v] of rows) dl.append(el('dt', null, k), el('dd', null, v));
  parent.append(dl);
}

function details(summaryText, content, { open = false } = {}) {
  const d = el('details', 'sent-details');
  d.open = open;
  const s = el('summary', null, summaryText);
  d.append(s, content);
  return d;
}

function pre(text, className = 'preview-text sent-pre') {
  const p = el('pre', className, text);
  p.tabIndex = 0;
  return p;
}

/** Opens the view for the stored reply `msg`. */
export function openSentView(msg) {
  const view = sentView(msg.request);
  const { dlg, body, close } = previewShell('What was sent', 'Exactly what this reply asked the model, as stored with the reply.', { className: 'sent-dialog' });
  if (!view) {
    body.append(el('p', 'preview-note', 'This reply was written before Observatory kept a record of what was sent.'));
    dlg.showModal();
    close.focus();
    return;
  }
  if (view.trimmed) {
    const n = el('p', 'set-note set-note-warn', `${view.trimmed} The reply itself is complete.`);
    body.append(n);
  }

  const overview = section(body, 'Overview');
  facts(overview, view.summary);
  overview.append(el('p', 'sent-sub', view.options.length
    ? `Options: ${view.options.join(' · ')}`
    : 'Options: none sent, so the model used its own settings.'));

  if (view.system) {
    const sys = section(body, 'System prompt', view.system.text
      ? `${charsText(view.system.chars)}, sent first.${view.system.parts.length ? ` Made of: ${view.system.parts.join(' · ')}.` : ''}`
      : 'None: no custom instructions, skills or Developer mode lines.');
    if (view.system.note) sys.append(el('p', 'set-note set-note-warn', view.system.note));
    if (view.system.text) {
      const label = view.system.partial ? 'Show the system prompt (start only; it was too long to keep in full)' : 'Show the system prompt';
      sys.append(details(label, pre(view.system.text)));
    }
  }

  const ms = section(body, 'Messages', view.messagesLeftOut
    ? `${view.messagesLeftOut} older message${view.messagesLeftOut === 1 ? ' is' : 's are'} not listed (the record was too big). Earlier reasoning is never sent again.`
    : 'The chat so far, oldest first. Earlier reasoning is never sent again.');
  const list = el('ol', 'sent-messages');
  for (const m of view.messages) {
    const li = el('li', `sent-msg${m.sent ? '' : ' is-skipped'}`);
    const head = el('div', 'sent-msg-head');
    head.append(el('span', 'sent-who', m.who), el('span', 'sent-line', m.line));
    li.append(head);
    for (const d of m.details) li.append(el('p', 'sent-detail', d));
    for (const f of m.files) {
      const file = el('div', 'sent-file');
      file.append(el('span', 'sent-file-name', f.name), el('span', 'sent-line', f.line));
      li.append(file);
      if (f.head) li.append(details('Show how it starts', pre(f.head)));
    }
    list.append(li);
  }
  ms.append(list);

  const rs = section(body, view.rounds.length > 1 ? 'Requests and tool rounds' : 'Request');
  view.rounds.forEach((r, i) => {
    const box = el('div', 'sent-round');
    const head = el('div', 'sent-round-head');
    head.append(el('span', 'sent-round-title', r.title));
    if (r.finish) head.append(el('span', 'tag', r.finish));
    box.append(head);
    for (const line of r.lines) box.append(el('p', 'sent-detail', line));
    if (r.timing) box.append(el('p', 'sent-detail num', r.timing));
    if (r.calls.length) {
      const ul = el('ul', 'sent-calls');
      for (const c of r.calls) {
        const li = el('li');
        li.append(el('span', 'sent-call-name', `The model asked: ${c.name}`));
        if (c.args) li.append(el('code', 'sent-args', c.args));
        ul.append(li);
      }
      box.append(ul);
    }
    if (r.results.length) {
      const ul = el('ul', 'sent-calls');
      for (const x of r.results) {
        const li = el('li');
        li.append(el('span', 'sent-line', x.line));
        // The whole result is kept on the reply: open it from here.
        const lookup = x.lookupId && (msg.lookups ?? []).find((l) => l.id === x.lookupId);
        const skill = x.skill && (msg.skills ?? []).find((s) => s.name === x.skill);
        if (lookup || skill) {
          const b = el('button', 'btn btn-small btn-link', 'Open');
          b.type = 'button';
          b.addEventListener('click', () => (lookup ? lookupDialog(lookup) : skillDialog(skill, msg.skillCost ?? null)));
          li.append(b);
        } else if (x.head) {
          li.append(details('Show how it starts', pre(x.head)));
        }
        ul.append(li);
      }
      box.append(ul);
    }
    if (i < view.rounds.length - 1 && r.calls.length) box.append(el('p', 'sent-detail', 'The results went back to the model in the next request.'));
    rs.append(box);
  });

  dlg.showModal();
  close.focus();
}
