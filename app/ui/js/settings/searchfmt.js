// Settings search (S6b, review 05 T3): which sections, cards and rows match a query. Pure: runs
// under `node --test`; settings/search.js reads the page into this shape and shows the result.
//
// Rules: the query is split into words; letter case and accents do not matter. Everything in
// a section whose name holds every word is shown (typing "developer" shows the whole tab). A
// card whose title and description hold every word is shown whole. Otherwise a row is shown
// when its label and description, together with its card's title, hold every word ("trash
// restore" finds Restore in the Trash card).

const MAX_WORDS = 8;

/** Lower case without accents, so "résumé" matches "resume". */
export function fold(text) {
  return String(text ?? '').normalize('NFD').replace(/[̀-ͯ]/g, '').toLowerCase();
}

/** The words of a query (at most 8, duplicates dropped). */
export function queryWords(query) {
  const words = fold(query).split(/[\s,;]+/).map((w) => w.trim()).filter(Boolean);
  return [...new Set(words)].slice(0, MAX_WORDS);
}

/** Do the texts together hold every word? */
export function holdsAll(texts, words) {
  const hay = texts.map(fold).join('\n');
  return words.every((w) => hay.includes(w));
}

/**
 * Where the words occur in `text`: [[start, end], …], sorted, overlaps merged. Offsets are in
 * the original text (folding never changes the length of the letters searched for here, so
 * accented letters are matched one to one; other text is searched as it is).
 */
export function matchRanges(text, words) {
  const raw = String(text ?? '');
  const folded = fold(raw);
  // Folding removes combining marks; map folded offsets back only when lengths agree.
  const hay = folded.length === raw.length ? folded : raw.toLowerCase();
  const found = [];
  for (const w of words) {
    if (!w) continue;
    let at = hay.indexOf(w);
    while (at >= 0) {
      found.push([at, at + w.length]);
      at = hay.indexOf(w, at + w.length);
    }
  }
  found.sort((a, b) => a[0] - b[0] || a[1] - b[1]);
  const merged = [];
  for (const r of found) {
    const last = merged[merged.length - 1];
    if (last && r[0] <= last[1]) last[1] = Math.max(last[1], r[1]);
    else merged.push([...r]);
  }
  return merged;
}

/**
 * `sections`: [{ id, label, cards: [{ id, title, desc, rows: [{ id, label, help }] }] }].
 * Returns { words, total, sections: [{ id, whole, cards: [{ id, whole, rows: [rowId] }] }] }
 * with only what matches; `total` counts whole cards plus single rows. An empty query matches
 * nothing (the page then shows its tabs as usual).
 */
export function filterSettings(sections, query) {
  const words = queryWords(query);
  const out = { words, total: 0, sections: [] };
  if (!words.length) return out;
  for (const s of sections ?? []) {
    if (holdsAll([s.label], words)) {
      const cards = (s.cards ?? []).map((c) => ({ id: c.id, whole: true, rows: [] }));
      out.sections.push({ id: s.id, whole: true, cards });
      out.total += Math.max(1, cards.length);
      continue;
    }
    const cards = [];
    for (const c of s.cards ?? []) {
      if (holdsAll([c.title, c.desc], words)) {
        cards.push({ id: c.id, whole: true, rows: [] });
        out.total += 1;
        continue;
      }
      const rows = (c.rows ?? []).filter((r) => holdsAll([c.title, r.label, r.help], words)).map((r) => r.id);
      if (rows.length) {
        cards.push({ id: c.id, whole: false, rows });
        out.total += rows.length;
      }
    }
    if (cards.length) out.sections.push({ id: s.id, whole: false, cards });
  }
  return out;
}

/**
 * Is `node` hidden by itself or by an ancestor below `stop` (the tab's panel, which is hidden
 * whenever its tab is not chosen and is shown anyway while searching)? `displayOf(el)` is the
 * element's computed display. A hidden card or row is not a match: it would count, and Enter
 * would go to it, while nothing is on screen.
 */
export function hiddenWithin(node, stop, displayOf) {
  for (let n = node; n && n !== stop; n = n.parentElement) {
    if (n.hidden || displayOf(n) === 'none') return true;
  }
  return false;
}

/**
 * The page as searchable data: `tabs` [{ id, label }], `panelOf(id)` the tab's panel element,
 * `displayOf(el)` as above. Skips hidden cards and rows. Returns { sections, els } where `els`
 * maps each id in `sections` back to its element.
 */
export function readSettings(tabs, panelOf, displayOf) {
  const els = new Map();
  let n = 0;
  const id = (node) => {
    const key = `s${n++}`;
    els.set(key, node);
    return key;
  };
  const sections = tabs.map((t) => {
    const panel = panelOf(t.id);
    const shown = (node) => !hiddenWithin(node, panel, displayOf);
    return {
      id: t.id,
      label: t.label,
      cards: [...panel.querySelectorAll('.set-card')].filter(shown).map((card) => ({
        id: id(card),
        title: card.querySelector('.set-card-title')?.textContent ?? '',
        desc: card.querySelector('.set-desc')?.textContent ?? '',
        rows: [...card.querySelectorAll('.set-row')]
          .filter((r) => r.querySelector('.set-label') && shown(r))
          .map((r) => ({
            id: id(r),
            label: r.querySelector('.set-label')?.textContent ?? '',
            help: r.querySelector('.set-help')?.textContent ?? '',
          })),
      })),
    };
  });
  return { sections, els };
}

// Keys that choose a tab in the tab strip (arrows, Home, End, Enter, Space): only these end the
// search. Tab, Shift, Ctrl, Ctrl+F and the like just move focus or do nothing there.
const TAB_KEYS = new Set(['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown', 'Home', 'End', 'Enter', ' ', 'Spacebar']);

/** Does this keydown in the tab strip change the tab? */
export function changesTab(e) {
  return TAB_KEYS.has(e?.key) && !e.ctrlKey && !e.metaKey && !e.altKey;
}

/** The line under the search box: "3 settings match", or what to do when nothing does. */
export function resultText(result, query) {
  const q = String(query ?? '').trim();
  if (!q) return '';
  if (!result.total) return `No settings match “${q}”. Try a shorter or different word, or press Esc to clear the search.`;
  const n = result.total;
  const where = result.sections.length === 1 ? 'in 1 section' : `in ${result.sections.length} sections`;
  return `${n} ${n === 1 ? 'match' : 'matches'} ${where}. Press Enter to go to the first, Esc to clear.`;
}
