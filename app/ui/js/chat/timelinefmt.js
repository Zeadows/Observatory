// The order a reply happened in: text, then the steps it led to, then the next text. The core
// stores the reply's text as one string and its steps beside it; each step says where in that
// text it happened (`textAt`, in UTF-16 units, as `content.slice` counts). Pure: runs under
// `node --test`.

/**
 * [{ type: 'text', text } | { type: 'steps', skills, lookups }] in the order they happened.
 * Steps with no text between them share one block. A reply saved before steps recorded their
 * place is shown as it always was: its steps, then its text.
 */
export function replyTimeline(content, skills = [], lookups = []) {
  const text = typeof content === 'string' ? content : '';
  const steps = [
    ...skills.map((record) => ({ record, kind: 'skills' })),
    ...lookups.map((record) => ({ record, kind: 'lookups' })),
  ];
  if (!steps.length) return [{ type: 'text', text }];
  if (!steps.every((s) => Number.isInteger(s.record?.textAt))) {
    const old = [{ type: 'steps', skills, lookups }];
    if (text) old.push({ type: 'text', text });
    return old;
  }
  const at = (s) => Math.max(0, Math.min(text.length, s.record.textAt));
  const blocks = [];
  let from = 0;
  // A stable sort: steps at the same place keep their own order.
  for (const step of [...steps].sort((a, b) => at(a) - at(b))) {
    const between = text.slice(from, at(step));
    if (between.trim()) {
      blocks.push({ type: 'text', text: between });
      from = at(step);
    }
    if (blocks.at(-1)?.type !== 'steps') blocks.push({ type: 'steps', skills: [], lookups: [] });
    blocks.at(-1)[step.kind].push(step.record);
  }
  const rest = text.slice(from);
  if (rest.trim()) blocks.push({ type: 'text', text: rest });
  return blocks;
}
