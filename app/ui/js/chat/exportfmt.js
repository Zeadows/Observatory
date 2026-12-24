// "Export chat…" as Markdown: the chat file turned into a readable document. (The JSON export
// is the chat file itself, written by Rust.) Pure: no DOM, so it runs under `node --test`.
// Dates are written in UTC so the same chat always exports the same text.

import { workflowOrigin } from './msgwindow.js';

const pad = (n) => String(n).padStart(2, '0');

/** "2026-12-09 14:05 UTC", or '' for a missing or bad date. */
export function utcText(iso) {
  if (typeof iso !== 'string' || !iso) return '';
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return '';
  return `${d.getUTCFullYear()}-${pad(d.getUTCMonth() + 1)}-${pad(d.getUTCDate())} ${pad(d.getUTCHours())}:${pad(d.getUTCMinutes())} UTC`;
}

/** A line of text safe to use as a Markdown heading (no line breaks, no leading #). */
export function headingText(s) {
  return String(s ?? '').replace(/\s+/g, ' ').trim().replace(/^#+\s*/, '') || 'Untitled chat';
}

/** Quote every line (for the reasoning), so it reads as an aside. */
function quoted(text) {
  return text.split('\n').map((l) => (l ? `> ${l}` : '>')).join('\n');
}

function attachmentLine(a) {
  const name = a?.name || 'attachment';
  const kind = a?.kind === 'image' ? 'image' : a?.kind === 'pdf' ? 'PDF' : 'file';
  return `- ${name} (${kind})`;
}

/**
 * The whole chat as Markdown. `chat` is the chat file (LOCAL v1): { title, model, createdAt,
 * updatedAt, messages: [{ role, content, thinking?, attachments?, createdAt?, model?, stopped?,
 * error? }] }. `branches` (S15): the rows of chat_branches with their messages; those not shown
 * follow the conversation under "Other versions", each once.
 */
export function chatMarkdown(chat, { exportedAt = null, branches = null } = {}) {
  const out = [];
  out.push(`# ${headingText(chat?.title)}`);
  out.push('');
  const facts = [];
  if (chat?.model) facts.push(`Model: ${chat.model}`);
  const started = utcText(chat?.createdAt);
  if (started) facts.push(`Started: ${started}`);
  const updated = utcText(chat?.updatedAt);
  if (updated) facts.push(`Last changed: ${updated}`);
  const exported = utcText(exportedAt);
  if (exported) facts.push(`Exported from Observatory: ${exported}`);
  if (facts.length) {
    for (const f of facts) out.push(`- ${f}`);
    out.push('');
  }
  const messages = Array.isArray(chat?.messages) ? chat.messages : [];
  if (!messages.length) {
    out.push('_This chat has no messages._');
    out.push('');
  }
  const write = (m) => {
    if (!m || typeof m !== 'object') return;
    const when = utcText(m.createdAt);
    const who = m.fromWorkflow && m.role === 'assistant' ? workflowOrigin(m) : m.role === 'user' ? 'You' : m.role === 'assistant' ? (m.model || chat?.model || 'Model') : String(m.role || 'Message');
    out.push(`## ${headingText(who)}${when ? ` · ${when}` : ''}`);
    out.push('');
    if (Array.isArray(m.attachments) && m.attachments.length) {
      out.push('Attached:');
      for (const a of m.attachments) out.push(attachmentLine(a));
      out.push('');
    }
    if (typeof m.thinking === 'string' && m.thinking.trim()) {
      out.push('> **Reasoning**');
      out.push('>');
      out.push(quoted(m.thinking.trim()));
      out.push('');
    }
    const content = typeof m.content === 'string' ? m.content.trim() : '';
    if (content) {
      out.push(content);
      out.push('');
    }
    if (m.stopped) {
      out.push(content ? '_Stopped before the reply was finished._' : '_Stopped before it answered._');
      out.push('');
    }
    if (typeof m.error === 'string' && m.error) {
      out.push(`_Error: ${m.error.replace(/\s+/g, ' ').trim()}_`);
      out.push('');
    }
  };
  messages.forEach(write);
  const rows = Array.isArray(branches) ? branches : [];
  const other = rows.filter((r) => r && !r.shown && Array.isArray(r.content) && r.content.length);
  if (other.length) {
    out.push('---', '', '# Other versions', '');
    for (const r of other) {
      const version = r.count > 1 ? `Version ${r.index} of ${r.count}` : 'Another version';
      const before = rows[r.parent]?.content?.at(-1);
      const after = headingText(String(before?.content ?? '')).slice(0, 60);
      out.push(`# ${version}${before?.content ? `, after “${after}”` : ', from the start of the chat'}`, '');
      r.content.forEach(write);
    }
  }
  // Trailing line breaks dropped by hand: `/\n+$/` was quadratic on a reply with a long run of
  // blank lines in the middle.
  const text = out.join('\n');
  let e = text.length;
  while (e > 0 && text[e - 1] === '\n') e--;
  return `${text.slice(0, e)}\n`;
}
