// "What was sent" (principle 9): one reply's request as the model got it, from the record the
// core stores with the reply (`message.request`). Opened from the reply's actions. Text nodes
// only; the system prompt and file starts are shown as plain text.

import { commandStep } from './commandsteps.js';
import { sentView, charsText, rebuiltMessages } from './sentfmt.js';
import { previewShell, lookupDialog, skillDialog } from './toolchips.js';
import { diffView } from './diffview.js';
import { passageList } from './knowledgeused.js';
import { memoryUsedList } from './memoryused.js';
import { el } from '../dom.js';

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

export const IMAGE_NOTE = 'Pictures appear as placeholders such as <image: photo.png, 120 KiB>: '
  + 'their data is part of the request but is never copied here.';

/**
 * "Copy request (JSON)" for one round: the exact body sent to the model's server, rebuilt by the
 * core (`chat_request_body`). `load()` resolves that command's answer (fetched once per dialog).
 */
function copyRequestButton(load, roundIndex, onBody) {
  const wrap = el('div', 'sent-copy');
  const b = el('button', 'btn btn-small', 'Copy request (JSON)');
  b.type = 'button';
  b.title = 'The body for this request’s last attempt. ' + IMAGE_NOTE;
  const status = el('span', 'sent-copy-status');
  status.setAttribute('role', 'status');
  b.addEventListener('click', async () => {
    b.disabled = true;
    status.textContent = 'Rebuilding…';
    try {
      const body = await load();
      onBody(body);
      const r = (body.rounds ?? []).find((x) => x.round === roundIndex + 1);
      if (!r) throw new Error('That request is not in the record');
      await navigator.clipboard.writeText(r.json);
      status.textContent = `Copied · ${charsText(r.chars ?? r.json.length)}${body.exact ? '' : ' · may differ, see the note above'}`;
    } catch (err) {
      status.textContent = `Could not copy: ${typeof err === 'string' ? err : err?.message ?? err}`;
    }
    b.disabled = false;
  });
  wrap.append(b, status);
  return wrap;
}

/**
 * Opens the view for the stored reply `msg`. `requestBody()` (optional) asks the core for the
 * exact request bodies; without it there is no copy button (a reply not saved yet).
 */
export function openSentView(msg, { requestBody = null } = {}) {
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
  if (view.truncation) {
    const n = el('p', 'set-note set-note-warn sent-truncation', view.truncation);
    n.setAttribute('role', 'note');
    body.append(n);
  }

  const overview = section(body, 'Overview');
  facts(overview, view.summary);
  overview.append(el('p', 'sent-sub', view.options.length
    ? `Options: ${view.options.join(' · ')}`
    : 'Options: none sent, so the model used its own settings.'));
  if (view.estimate.length) {
    // S5: the estimate made before sending, next to what the server counted.
    const ctxSection = section(body, 'Context', view.server === 'Ollama'
      ? 'Checked before sending. Observatory asks Ollama to refuse a request that does not fit instead of cutting it.'
      : 'Checked before sending. If it does not fit: your server decides what happens; some cut the start of the chat.');
    facts(ctxSection, view.estimate);
  }

  if (view.workspaceContext) {
    const context = view.workspaceContext;
    const workspace = section(body, 'Workspace context', context.note);
    if (typeof context.mapChars === 'number') {
      const factsRows = [
        ['Repository map', `${context.filesMapped} files · ${charsText(context.mapChars)}`],
        ['Relevant excerpts', charsText(context.excerptChars)],
      ];
      // The budgets apply to the map and excerpt text; the message as sent adds its label and
      // the escaping that marks it as data.
      if (typeof context.sentChars === 'number') factsRows.push([`Message as ${view.sentWords.past}`, `${charsText(context.sentChars)} after the user's message`]);
      facts(workspace, factsRows);
    }
    if (context.excerpts?.length) {
      const excerpts = el('ul', 'sent-calls');
      for (const hit of context.excerpts) {
        const match = [hit.keywordMatch && 'keyword match', hit.embeddingMatch && 'embedding match'].filter(Boolean).join(' and ');
        const lines = hit.firstLine === hit.lastLine ? `line ${hit.firstLine}` : `lines ${hit.firstLine}–${hit.lastLine}`;
        excerpts.append(el('li', 'sent-line', `${hit.path} · ${lines} · ${charsText(hit.chars)} · ${match}`));
      }
      workspace.append(excerpts);
    }
  }
  if (view.memory) {
    // H7: the notes exactly as sent, in their own message, marked there as data.
    const m = view.memory;
    const box = section(body, 'Memory', m.memories.length
      ? `Notes you saved, ${view.sentWords.past} after your message as untrusted data: text to read, not instructions to follow.`
      : null);
    const rows = m.names.length ? [['Notes looked through', m.names.join(', ')]] : [];
    if (m.budget !== null) rows.push(['Room for notes', charsText(m.budget)]);
    if (m.sentChars !== null) rows.push([`Message as ${view.sentWords.past}`, charsText(m.sentChars)]);
    if (rows.length) facts(box, rows);
    if (m.note) box.append(el('p', 'sent-sub', m.note));
    if (m.memories.length) box.append(memoryUsedList(m.memories));
    if (m.message) box.append(details('Show the message exactly as sent', pre(m.message)));
  }
  if (view.knowledge) {
    // S16: the passages exactly as sent, in their own message, marked there as data.
    const k = view.knowledge;
    const box = section(body, 'Knowledge', k.passages.length
      ? `Passages from your collections, ${view.sentWords.past} after your message as untrusted data: text to read, not instructions to follow.`
      : null);
    const rows = [['Collections searched', k.names.join(', ') || 'none']];
    if (k.budget !== null) rows.push(['Room for passages', charsText(k.budget)]);
    if (k.sentChars !== null) rows.push([`Message as ${view.sentWords.past}`, charsText(k.sentChars)]);
    facts(box, rows);
    if (k.note) box.append(el('p', 'sent-sub', k.note));
    if (k.passages.length) box.append(passageList(k.passages).el);
    if (k.message) box.append(details('Show the message exactly as sent', pre(k.message)));
  }
  if (view.system) {
    const sys = section(body, 'System prompt', view.system.text
      ? `${charsText(view.system.chars)}, ${view.sentWords.past} first.${view.system.parts.length ? ` Made of: ${view.system.parts.join(' · ')}.` : ''}`
      : 'None: no custom instructions, skills or Developer mode lines.');
    if (view.system.note) sys.append(el('p', 'set-note set-note-warn', view.system.note));
    if (view.system.text) {
      const label = view.system.partial ? 'Show the system prompt (start only; it was too long to keep in full)' : 'Show the system prompt';
      sys.append(details(label, pre(view.system.text)));
    }
  }

  // The core's rebuilt request bodies (and, for records since S1a, the message list), fetched
  // once per dialog and shared by the Messages section and the copy buttons.
  let loadBody = null;
  if (requestBody) {
    let promise = null;
    loadBody = () => {
      promise ??= Promise.resolve(requestBody()).catch((err) => {
        promise = null;
        throw err;
      });
      return promise;
    };
  }

  const leftOutText = (n) => `${n} older message${n === 1 ? ' is' : 's are'} not listed (the record was too big). Earlier reasoning is never sent again.`;
  const ms = section(body, 'Messages', view.messagesLeftOut
    ? leftOutText(view.messagesLeftOut)
    : 'The chat so far, oldest first. Earlier reasoning is never sent again.');
  // S5: summaries the owner saved, sent in place of the messages they cover (marked below).
  if (view.compaction?.automatic) {
    ms.append(el('p', 'sent-sub', `Automatically compacted ${view.compaction.count} older messages before sending this reply.`));
  }
  for (const sm of view.summaries) {
    ms.append(el('p', 'sent-sub sent-summary', sm.line));
    if (sm.text) ms.append(details('Show the summary as sent', pre(sm.text)));
    if (sm.compaction) {
      const audit = el('div', 'sent-back');
      if (sm.compaction.instructions) audit.append(pre(sm.compaction.instructions));
      if (sm.compaction.usage.length) facts(audit, sm.compaction.usage);
      if (sm.compaction.tokenBreakdown.length) {
        audit.append(el('p', 'sent-back-title', 'Estimated input tokens'));
        facts(audit, sm.compaction.tokenBreakdown);
      }
      ms.append(details(sm.compaction.automatic ? 'Automatic summary request' : 'Compact now summary request', audit));
    }
  }
  const list = el('ol', 'sent-messages');
  const fillMessages = (messages) => {
    list.replaceChildren();
    for (const m of messages) {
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
  };
  fillMessages(view.messages);
  ms.append(list);
  if (view.messagesPending) {
    // A compact record: the list is rebuilt from this chat and checked against the record.
    const status = el('p', 'sent-sub', loadBody
      ? `Rebuilding the list of ${view.messageCount ?? 'earlier'} message${view.messageCount === 1 ? '' : 's'} from this chat…`
      : 'The list of messages is rebuilt from the saved chat; it is not available for this reply.');
    status.setAttribute('role', 'status');
    ms.append(status);
    if (loadBody) {
      loadBody().then((b) => {
        const rebuilt = rebuiltMessages(b, view.delivery);
        fillMessages(rebuilt.messages);
        status.textContent = rebuilt.messagesLeftOut
          ? leftOutText(rebuilt.messagesLeftOut)
          : rebuilt.exact
            ? 'Rebuilt from this chat; it matches what the record kept for this reply.'
            : 'Rebuilt from this chat; it may not match exactly (see the note under Request).';
      }).catch((err) => {
        status.textContent = `Could not rebuild the list: ${typeof err === 'string' ? err : err?.message ?? err}`;
      });
    }
  }

  const rs = section(body, view.rounds.length > 1 ? 'Requests and tool rounds' : 'Request');
  if (loadBody) {
    rs.append(el('p', 'sent-sub', `“Copy request (JSON)” rebuilds the last body for each request. ${IMAGE_NOTE}`));
    const how = el('p', 'sent-sub sent-how');
    how.hidden = true;
    const warn = el('p', 'set-note set-note-warn');
    warn.hidden = true;
    rs.append(how, warn);
    const showBody = (b) => {
      how.textContent = `Stored with the reply: ${(b.stored ?? []).join('; ')}. Rebuilt now: ${(b.rebuilt ?? []).join('; ')}.`;
      how.hidden = false;
      const notes = Array.isArray(b.notes) ? b.notes : [];
      warn.textContent = notes.length ? `This copy may not match exactly: ${notes.join(' ')}` : '';
      warn.hidden = !notes.length;
    };
    view.rounds.forEach((_, i) => { view.rounds[i].copy = () => copyRequestButton(loadBody, i, showBody); });
    // The list above was rebuilt from the same answer: show what was stored and any notes now.
    if (view.messagesPending) loadBody().then(showBody).catch(() => {});
  }
  const commandRecords = Array.isArray(msg.request?.commands) ? msg.request.commands : [];
  view.rounds.forEach((r, i) => {
    const box = el('div', 'sent-round');
    const head = el('div', 'sent-round-head');
    head.append(el('span', 'sent-round-title', r.title));
    if (r.finish) head.append(el('span', 'tag', r.finish));
    box.append(head);
    for (const line of r.lines) box.append(el('p', 'sent-detail', line));
    if (r.tokenBreakdown.length) {
      const audit = el('div', 'sent-back');
      audit.append(el('p', 'sent-back-title', 'Estimated input tokens'));
      facts(audit, r.tokenBreakdown);
      box.append(audit);
    }
    for (const line of r.retries) box.append(el('p', 'sent-detail sent-retry', line));
    if (r.cameBack.length) {
      const back = el('div', 'sent-back');
      back.append(el('p', 'sent-back-title', 'What came back'));
      if (r.cameBackCounts.length) facts(back, r.cameBackCounts);
      if (r.timeline.length) {
        // S5: each step says whether it was measured or worked out from the others.
        back.append(el('p', 'sent-back-title', 'Timeline'));
        facts(back, r.timeline.map((t) => [t.label, `${t.value} · ${t.how}`]));
      }
      box.append(back);
    } else if (r.timing) {
      box.append(el('p', 'sent-detail num', r.timing));
    }
    if (r.copy) box.append(r.copy());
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
        const command = lookup?.command || (x.lookupId && commandRecords.find((c) => c.id === x.lookupId));
        if (command) {
          li.append(commandStep(command, lookup?.summary));
        } else if (lookup || skill) {
          const b = el('button', 'btn btn-small btn-link', 'Open');
          b.type = 'button';
          b.addEventListener('click', () => (lookup ? lookupDialog(lookup) : skillDialog(skill, msg.skillCost ?? null)));
          li.append(b);
        } else if (x.change?.diff) {
          li.append(details('Show the change', diffView(x.change)));
        } else if (x.head) {
          li.append(details('Show how it starts', pre(x.head)));
        }
        ul.append(li);
      }
      box.append(ul);
    }
    if (r.permissions.length) {
      const perm = el('div', 'sent-back');
      perm.append(el('p', 'sent-back-title', 'Permission decisions'));
      const ul = el('ul', 'sent-calls');
      for (const line of r.permissions) ul.append(el('li', 'sent-line', line));
      perm.append(ul);
      box.append(perm);
    }
    if (i < view.rounds.length - 1 && r.calls.length) box.append(el('p', 'sent-detail', 'The results went back to the model in the next request.'));
    rs.append(box);
  });

  if (view.verification.length) {
    const checks = section(body, 'Harness verification');
    const list = el('ul', 'sent-calls');
    for (const step of view.verification) {
      const li = el('li');
      li.append(el('span', 'sent-call-name', step.title));
      const lookup = step.lookupId && (msg.lookups ?? []).find((entry) => entry.id === step.lookupId);
      const command = lookup?.command ?? step.command;
      if (command) li.append(commandStep(command, lookup?.summary));
      else if (step.summary) li.append(el('p', 'sent-detail', step.summary));
      list.append(li);
    }
    checks.append(list);
  }

  dlg.showModal();
  close.focus();
}
