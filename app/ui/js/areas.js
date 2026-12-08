// The app's areas and routing rules. Pure data and functions, tested with `node --test`.
//
// Design rule (architecture review §6): planned areas are NOT shown as navigation. Only
// working areas get a rail button; everything planned is listed once, on the Roadmap page.

/** Badge text for each status word. */
export const STATUS_LABEL = {
  implemented: 'Implemented', experimental: 'Experimental', planned: 'Planned', unavailable: 'Unavailable',
};

/** Status words match the badges: implemented | experimental | planned | unavailable. */
export const AREAS = [
  {
    id: 'chat', title: 'Chat', status: 'experimental', phase: 2,
    summary: 'Talk to local models through Ollama: chats, Markdown, reasoning, stop, edit and retry, with a context meter and per-model thinking. Attachments come next.',
    icon: ['M4 5h16v11H9l-5 4z'],
  },
  {
    id: 'models', title: 'Models', status: 'planned', phase: 3,
    summary: 'Installed and loaded models, their capabilities and memory, and measured speed per turn.',
    icon: ['M12 3l8 4.5v9L12 21l-8-4.5v-9z', 'M12 12l8-4.5M12 12v9M12 12L4 7.5'],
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
    id: 'library', title: 'Library', status: 'planned', phase: 4,
    summary: 'Skills, prompts and tools in one place, with permissions that fail closed.',
    icon: ['M5 4h4v16H5zM10 4h4v16h-4zM15 5l3.5-1 3 15.5-3.5 1z'],
  },
  {
    id: 'lab', title: 'Lab', status: 'planned', phase: 7,
    summary: 'Benchmarks and experiments seeded from LOCAL’s test manifests; model introspection later.',
    icon: ['M9 3h6M10 3v6l-5 10a1 1 0 0 0 1 1.5h12A1 1 0 0 0 19 19l-5-10V3'],
  },
  {
    id: 'create', title: 'Create', status: 'planned', phase: 8,
    summary: 'Image and media generation queues (ComfyUI) and a gallery.',
    icon: ['M5 4h14a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2z', 'M9 8a2 2 0 1 1 0 4a2 2 0 1 1 0-4z', 'M21 16l-5-5-9 9'],
  },
  {
    id: 'settings', title: 'Settings', status: 'experimental', phase: 2,
    summary: 'Custom instructions, reasoning, the default model, thinking and generation per model, loaded models and the theme.',
    icon: ['M12 9a3 3 0 1 1 0 6a3 3 0 1 1 0-6z', 'M12 2v3M12 19v3M2 12h3M19 12h3M4.9 4.9l2.1 2.1M17 17l2.1 2.1M4.9 19.1L7 17M17 7l2.1-2.1'],
  },
];

/** The Roadmap page: always reachable, lists everything not built yet. */
export const ROADMAP = {
  id: 'roadmap', title: 'Roadmap', status: 'implemented',
  summary: 'What is built, what comes next, and in which phase.',
  icon: ['M4 6h11M4 12h16M4 18h7', 'M18 4l2 2-2 2'],
};

export const DEFAULT_ROUTE = 'monitor';

const navigable = (a) => a.status === 'implemented' || a.status === 'experimental';

/** Areas that get a rail button, in rail order. */
export function railAreas() {
  return AREAS.filter(navigable);
}

/** Areas not built yet, in the order they are planned. */
export function plannedAreas() {
  return AREAS.filter((a) => !navigable(a)).sort((a, b) => a.phase - b.phase);
}

/** Every page the router can show. */
export function pages() {
  return [...railAreas(), ROADMAP];
}

/** "#/monitor" → "monitor". Unknown or planned routes fall back to the default. */
export function parseRoute(hash) {
  const id = String(hash ?? '').replace(/^#\/?/, '').split(/[/?]/)[0].toLowerCase();
  return pages().some((p) => p.id === id) ? id : DEFAULT_ROUTE;
}

export function pageById(id) {
  return pages().find((p) => p.id === id) ?? pages().find((p) => p.id === DEFAULT_ROUTE);
}

/**
 * Subsequence match score: every query character must appear in order. Lower is better.
 * Gaps between matched letters and matches inside words cost points; where the match starts
 * only breaks ties. Returns null for no match.
 */
export function matchScore(query, text) {
  const q = query.trim().toLowerCase();
  const t = text.toLowerCase();
  if (!q) return 0;
  let score = 0;
  let from = -1;
  for (const ch of q) {
    if (ch === ' ') continue;
    const at = t.indexOf(ch, from + 1);
    if (at < 0) return null;
    const wordStart = at === 0 || /[\s:·(-]/.test(t[at - 1]);
    score += (from < 0 ? at * 0.01 : at - from - 1) + (wordStart ? 0 : 1);
    from = at;
  }
  return score;
}

/**
 * Command palette entries for `query`, best first. Each entry is
 * { id, label, match?, hint, kind: 'go' | 'action' | 'planned', route?, run? }.
 * `actions` are extra { id, label, hint } entries supplied by pages.
 */
export function paletteItems(query, actions = []) {
  const entries = [
    ...pages().map((p) => ({
      id: `go:${p.id}`, label: `Go to ${p.title}`, match: p.title, hint: p.summary, kind: 'go', route: p.id,
    })),
    ...actions.map((a) => ({ ...a, kind: 'action' })),
    ...plannedAreas().map((a) => ({
      id: `planned:${a.id}`, label: `${a.title} (planned, phase ${a.phase})`, match: a.title, hint: a.summary,
      kind: 'planned', route: 'roadmap',
    })),
  ];
  return entries
    // Pages and planned areas match on their name, so "Go to" never costs them points.
    .map((e, order) => ({ e, order, score: matchScore(query, e.match ?? e.label) }))
    .filter((x) => x.score !== null)
    .sort((a, b) => a.score - b.score || a.order - b.order)
    .map((x) => x.e);
}
