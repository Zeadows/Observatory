// The app's areas and routing rules. Pure data and functions, tested with `node --test`.
//
// Design rule (architecture review §6): planned areas are NOT shown as navigation. Only
// working areas get a sidebar link (S12a; it was a rail button); everything planned is listed once, on the Roadmap page.

/** Badge text for each status word. */
export const STATUS_LABEL = {
  implemented: 'Implemented', experimental: 'Experimental', planned: 'Planned', unavailable: 'Unavailable',
};

/** Status words match the badges: implemented | experimental | planned | unavailable. */
export const AREAS = [
  {
    id: 'chat', title: 'Chat', status: 'experimental', phase: 2,
    summary: 'Talk to models through Ollama on this PC or another computer you add: chats, Markdown, reasoning, stop, edit and retry, a context meter, per-model thinking, attached files, a side chat, and Coding, which can read and change files and run commands in folders you allow.',
    icon: ['M4 5h16v11H9l-5 4z'],
  },
  {
    id: 'models', title: 'Models', status: 'implemented', phase: 3,
    summary: 'Manage installed models, test speed and tool calls on this PC, and find and download new models.',
    icon: ['M12 3l8 4.5v9L12 21l-8-4.5v-9z', 'M12 12l8-4.5M12 12v9M12 12L4 7.5'],
  },
  {
    id: 'library', title: 'Library', status: 'implemented', phase: 4,
    summary: 'Manage reusable skills, plug-ins, knowledge and memory, with space for characters.',
    icon: ['M5 4h4v16H5zM10 4h4v16h-4zM15 5l3.5-1 3 15.5-3.5 1z'],
  },
  {
    id: 'labs', title: 'Labs', status: 'experimental', phase: 7,
    summary: 'Experimental features. Workflows builds a job from boxes and wires; Arena and Bench come later.',
    icon: ['M9 3h6M10 3v6l-5 10a1 1 0 0 0 1 1.5h12A1 1 0 0 0 19 19l-5-10V3'],
  },
  {
    id: 'monitor', title: 'Monitor', status: 'implemented', phase: 1,
    summary: 'Live CPU, memory, GPU and VRAM with this session’s history.',
    icon: ['M3 12h4l3-7 4 14 3-7h4'],
  },
  {
    id: 'agents', title: 'Agents', status: 'planned', phase: 5,
    summary: 'Run OpenCode and other agent tools under Observatory, with approvals you control and a visible process.',
    icon: ['M12 4.5a3.5 3.5 0 1 1 0 7a3.5 3.5 0 1 1 0-7z', 'M5 20c1-4 4-6 7-6s6 2 7 6'],
  },
  {
    id: 'create', title: 'Create', status: 'planned', phase: 8,
    summary: 'Image and media generation queues (ComfyUI) and a gallery.',
    icon: ['M5 4h14a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2z', 'M9 8a2 2 0 1 1 0 4a2 2 0 1 1 0-4z', 'M21 16l-5-5-9 9'],
  },
  {
    id: 'settings', title: 'Settings', status: 'experimental', phase: 2,
    summary: 'Custom instructions, reasoning, the default model, thinking and generation per model, loaded models, the theme, skills, Developer mode, usage, and backups of your data.',
    icon: ['M12 9a3 3 0 1 1 0 6a3 3 0 1 1 0-6z', 'M12 2v3M12 19v3M2 12h3M19 12h3M4.9 4.9l2.1 2.1M17 17l2.1 2.1M4.9 19.1L7 17M17 7l2.1-2.1'],
  },
];

/** The Roadmap page: always reachable, lists everything not built yet. */
export const ROADMAP = {
  id: 'roadmap', title: 'Roadmap', status: 'implemented',
  summary: 'What is built, what comes next, and in which phase.',
  // A folded map: it shows where the app is going (the old lines-and-arrow read as a menu).
  icon: ['M9 4 3 6v14l6-2 6 2 6-2V4l-6 2-6-2Z', 'M9 4v14', 'M15 6v14'],
};

/** Labs › Workflows: a page of its own, opened from Labs. Labs stays marked in the sidebar. */
export const WORKFLOWS_PAGE = {
  id: 'workflows', title: 'Workflows', status: 'experimental', parent: 'labs',
  summary: 'Build a job from boxes and wires, and run it on this PC.',
  icon: ['M3 5h7v5H3z', 'M14 14h7v5h-7z', 'M10 7.5h2a2 2 0 0 1 2 2v5a2 2 0 0 0 0 2'],
};

export const DEFAULT_ROUTE = 'monitor';

const navigable = (a) => a.status === 'implemented' || a.status === 'experimental';

/** Areas that get a sidebar link, in sidebar order (the name is from the old icon rail). */
export function railAreas(showLabs = true) {
  return AREAS.filter((area) => navigable(area) && (showLabs || area.id !== 'labs'));
}

/**
 * S12a: whether the top bar shows a page's status badge. Only a page still marked experimental
 * carries one (an "Implemented" badge says nothing), and not Chat, whose badge the owner dropped
 * in the quieter redesign; the Roadmap still lists every area's status.
 */
export function badgeShown(page) {
  return page?.status === 'experimental' && page.id !== 'chat';
}

/** Areas not built yet, in the order they are planned. */
export function plannedAreas() {
  return AREAS.filter((a) => !navigable(a)).sort((a, b) => a.phase - b.phase);
}

/** Every page the router can show. Workflows is there while Labs is and shows it. */
export function pages(showLabs = true, showWorkflows = true) {
  return [...railAreas(showLabs), ...(showLabs && showWorkflows ? [WORKFLOWS_PAGE] : []), ROADMAP];
}

/** "#/monitor" → "monitor". Unknown or planned routes fall back to the default. */
export function parseRoute(hash, showLabs = true, showWorkflows = true) {
  const id = String(hash ?? '').replace(/^#\/?/, '').split(/[/?]/)[0].toLowerCase();
  return pages(showLabs, showWorkflows).some((p) => p.id === id) ? id : DEFAULT_ROUTE;
}

export function pageById(id) {
  return pages().find((p) => p.id === id) ?? pages().find((p) => p.id === DEFAULT_ROUTE);
}

// Where a word starts: the first character, or one after a character that is not a letter or digit.
function wordStarts(t) {
  const starts = [];
  for (let i = 0; i < t.length; i++) {
    if (/[\p{L}\p{N}]/u.test(t[i]) && (i === 0 || !/[\p{L}\p{N}]/u.test(t[i - 1]))) starts.push(i);
  }
  return starts;
}

/**
 * How well `query` matches `text`, lower is better; null for no match. Three tiers, and a
 * better tier always wins over a worse one:
 *   0.x  the query starts the text or one of its words ("mon" → "Go to Monitor",
 *        "last minute" → "Monitor: show last minute");
 *   1.x  each query word starts a word of the text, in order ("show min" → "show last minute");
 *   2.x  word-anchored letters: the first letter starts a word, and every later letter either
 *        follows within the same word or starts a later word ("rdm" → "Roadmap", "gtm" →
 *        "Go to Monitor"). Letters scattered inside other words do not match, so "mon" does
 *        not find "Lemonade" and "chat" does not find "Clear the attachments".
 * Within a tier, an earlier word and fewer skipped letters rank first.
 */
export function matchScore(query, text) {
  const q = String(query ?? '').trim().toLowerCase().replace(/\s+/g, ' ');
  const t = String(text ?? '').toLowerCase();
  if (!q) return 0;
  const starts = wordStarts(t);
  // Tier 0: a word (or the text) begins with the whole query.
  for (let w = 0; w < starts.length; w++) {
    if (t.startsWith(q, starts[w])) return w * 0.01;
  }
  // Tier 1: every query word is the start of a text word, in order.
  const words = starts.map((at) => t.slice(at).match(/^[\p{L}\p{N}]+/u)[0]);
  const parts = q.split(' ').filter((x) => /[\p{L}\p{N}]/u.test(x));
  if (parts.length > 1) {
    let w = 0;
    let first = -1;
    let ok = true;
    for (const part of parts) {
      while (w < words.length && !words[w].startsWith(part.replace(/[^\p{L}\p{N}]/gu, ''))) w++;
      if (w === words.length) { ok = false; break; }
      if (first < 0) first = w;
      w++;
    }
    if (ok) return 1 + Math.min(0.9, first * 0.01);
  }
  // Tier 2: word-anchored letters.
  const letters = [...q].filter((ch) => /[\p{L}\p{N}]/u.test(ch));
  if (!letters.length) return null;
  for (let s0 = 0; s0 < starts.length; s0++) {
    if (t[starts[s0]] !== letters[0]) continue;
    let at = starts[s0];
    let skipped = 0;
    let ok = true;
    for (const ch of letters.slice(1)) {
      // Prefer the next letter in the same word; otherwise the start of a later word.
      const inWord = t.indexOf(ch, at + 1);
      if (inWord > 0 && !/[^\p{L}\p{N}]/u.test(t.slice(at + 1, inWord))) {
        skipped += inWord - at - 1;
        at = inWord;
        continue;
      }
      const next = starts.find((x) => x > at && t[x] === ch);
      if (next === undefined) { ok = false; break; }
      skipped += 1;
      at = next;
    }
    if (ok) return 2 + Math.min(0.9, skipped * 0.05 + s0 * 0.01);
  }
  return null;
}

/** Palette icons for entries that bring none of their own. */
export const PALETTE_ICONS = {
  command: ['M9 6l6 6-6 6'],
  theme: ['M12 3a9 9 0 1 1 0 18a9 9 0 1 1 0-18z', 'M12 3v18'],
  chat: ['M4 5h16v11H9l-5 4z'],
};
/** At most this many chats are listed for one query; the search box finds the rest. */
export const PALETTE_MAX_CHATS = 6;
// A chat ranks just behind a page or command that matches equally well ("chat" → Go to Chat).
const CHAT_PENALTY = 0.5;

function actionIcon(a) {
  if (a.icon) return a.icon;
  if (a.route) return pages().find((p) => p.id === a.route)?.icon ?? PALETTE_ICONS.command;
  return String(a.id).startsWith('theme:') ? PALETTE_ICONS.theme : PALETTE_ICONS.command;
}

/**
 * Command palette entries for `query`, best first. Each entry is
 * { id, label, match?, hint, icon, keys?, kind: 'go' | 'action' | 'chat' | 'planned', route?, run? }.
 * `actions` are extra { id, label, hint, keys?, icon?, route?, run } entries supplied by pages
 * (`keys`: a shortcut such as "Ctrl+Shift+O", shown right-aligned). `chats` are the newest
 * chats ({ id, title, open }); they are listed only once something is typed, by title.
 */
export function paletteItems(query, actions = [], chats = [], showLabs = true, showWorkflows = true) {
  const typed = String(query ?? '').trim() !== '';
  const entries = [
    ...pages(showLabs, showWorkflows).map((p) => ({
      id: `go:${p.id}`, label: `Go to ${p.title}`, match: p.title, hint: p.summary, kind: 'go', route: p.id, icon: p.icon,
    })),
    ...actions.filter((a) => a.route !== WORKFLOWS_PAGE.id || (showLabs && showWorkflows)).map((a) => ({ ...a, kind: 'action', icon: actionIcon(a) })),
    ...plannedAreas().map((a) => ({
      id: `planned:${a.id}`, label: `${a.title} (planned, phase ${a.phase})`, match: a.title, hint: a.summary,
      kind: 'planned', route: 'roadmap', icon: a.icon,
    })),
  ];
  const chatEntries = typed ? chats.map((c) => ({
    id: `chat:open:${c.id}`, label: c.title || 'New chat', match: c.title || 'New chat', hint: 'Open this chat',
    kind: 'chat', route: 'chat', run: c.open, icon: PALETTE_ICONS.chat,
  })) : [];
  const ranked = (list, penalty, offset) => list
    // Pages and planned areas match on their name, so "Go to" never costs them points.
    .map((e, i) => ({ e, order: offset + i, score: matchScore(query, e.match ?? e.label) }))
    .filter((x) => x.score !== null)
    .map((x) => ({ ...x, score: x.score + penalty }));
  const chatHits = ranked(chatEntries, CHAT_PENALTY, entries.length)
    .sort((a, b) => a.score - b.score || a.order - b.order)
    .slice(0, PALETTE_MAX_CHATS);
  return [...ranked(entries, 0, 0), ...chatHits]
    .sort((a, b) => a.score - b.score || a.order - b.order)
    .map((x) => x.e);
}
