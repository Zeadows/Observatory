// A workflow as the page holds it: the document of app/src-tauri/src/workflows/model.rs, and what
// a box looks like now (its settings with defaults, its sockets). Pure: no DOM and no canvas, so
// it runs under `node --test`.
//
// The socket rules are the same as `catalogue::sockets` in Rust. Both are tested with
// tests/fixtures/workflow-sockets.json; change them together.

export const WF_FORMAT = 'observatory-workflow';
export const WF_VERSION = 1;

const MAX_CASES = 20;
const MAX_FIELDS = 40;
const MAX_SLOTS = 40;
const MAX_CHOSEN = 20;

/** The catalogue from the core with its boxes by id. */
export function indexCatalogue(raw) {
  return { ...raw, byId: new Map(raw.boxes.map((b) => [b.id, b])) };
}

// ---- settings ------------------------------------------------------------------------------

const isNumber = (v) => typeof v === 'number' && Number.isFinite(v);

/** What a setting is until it is changed. */
export function defaultOf(setting) {
  switch (setting.field) {
    case 'optional': case 'file': case 'folder': case 'save': return null;
    case 'model': case 'chat': return '';
    case 'collections': return [];
    default: return setting.default;
  }
}

/** `value` when this setting can have it (a number is brought into its limits), else undefined. */
export function acceptSetting(setting, value) {
  switch (setting.field) {
    case 'line': case 'text': case 'model': case 'chat':
      return typeof value === 'string' ? value : undefined;
    case 'number': case 'slider': case 'optional':
      return isNumber(value) ? Math.min(setting.max, Math.max(setting.min, value)) : undefined;
    case 'choice':
      return setting.options.some(([id]) => id === value) ? value : undefined;
    case 'toggle':
      return typeof value === 'boolean' ? value : undefined;
    case 'file': case 'folder': case 'save':
      return typeof value?.pick === 'string' ? { pick: value.pick } : undefined;
    case 'collections':
      return Array.isArray(value) ? value.filter((v) => typeof v === 'string').slice(0, MAX_CHOSEN) : undefined;
    default: return undefined;
  }
}

/** One setting of a box as it counts: its own value, or the default. */
export function settingValue(setting, settings) {
  return acceptSetting(setting, settings?.[setting.id]) ?? defaultOf(setting);
}

/** Whether a setting is still what it starts as. */
export function isDefault(setting, value) {
  return value === undefined || JSON.stringify(value) === JSON.stringify(defaultOf(setting));
}

// ---- what a text names -----------------------------------------------------------------------

const NAME_CHAR = /^[\p{Alphabetic}\p{N}_\- ]*$/u;
const STARTS_WITH_LETTER = /^\p{Alphabetic}/u;
/** The longest inside of a slot, in characters: a name, a dot, a path and some spaces. */
const MAX_SLOT = 130;
const lengthOf = (s) => [...s].length;
const plainName = (s, max) => lengthOf(s) <= max && NAME_CHAR.test(s);

/** Every `{{name}}` and `{{name.part}}` of a text, in order: { start, end, name, path }. */
export function slotsOf(text) {
  const out = [];
  let at = 0;
  for (;;) {
    const open = text.indexOf('{{', at);
    if (open < 0) break;
    // Looks no further than a slot can be long (a character is one or two units), so a text full
    // of `{{` takes time in proportion to its length.
    const near = text.slice(open + 2, open + 4 + 2 * MAX_SLOT);
    const length = near.indexOf('}}');
    if (length < 0 || lengthOf(near.slice(0, length)) > MAX_SLOT) {
      at = open + 1;
      continue;
    }
    const close = open + 2 + length;
    const inside = near.slice(0, length).trim();
    const dot = inside.indexOf('.');
    const name = dot < 0 ? inside : inside.slice(0, dot);
    const path = dot < 0 ? '' : inside.slice(dot + 1);
    const good = STARTS_WITH_LETTER.test(name) && name.trim() === name && plainName(name, 40)
      && !inside.endsWith('.') && lengthOf(path) <= 80 && path.split('.').every((part) => plainName(part, 80));
    if (good) {
      out.push({ start: open, end: close + 2, name, path });
      at = close + 2;
    } else {
      at = open + 1; // "{{{name}}" still holds one, a character on
    }
  }
  return out;
}

const linesOf = (text) => text.split(/\r?\n/).map((l) => l.trim()).filter(Boolean);

/** The lines of a setting with one thing on each line. */
export const casesOf = (text) => linesOf(text).slice(0, MAX_CASES);

const KIND_WORDS = {
  text: 'text', string: 'text', number: 'number', integer: 'number', toggle: 'toggle', boolean: 'toggle',
  list: 'list', array: 'list', data: 'data', object: 'data', any: 'any',
};
const kindOf = (word) => (Object.hasOwn(KIND_WORDS, word) ? KIND_WORDS[word] : null);

function byCodePoint(a, b) {
  const x = [...a];
  const y = [...b];
  for (let i = 0; i < Math.min(x.length, y.length); i++) {
    const d = x[i].codePointAt(0) - y[i].codePointAt(0);
    if (d) return d;
  }
  return x.length - y.length;
}

/** The fields a "Fill in fields" box asks for: [name, kind][], or null while they can't be read. */
export function fieldsOf(text) {
  const out = [];
  const add = (name, kind) => {
    if (!name || !plainName(name, 60) || out.some(([n]) => n === name) || out.length === MAX_FIELDS) return false;
    out.push([name, kind]);
    return true;
  };
  if (text.trimStart().startsWith('{')) {
    let schema;
    try { schema = JSON.parse(text); } catch { return null; }
    const props = schema?.properties;
    if (schema?.type !== 'object' || typeof props !== 'object' || props === null || Array.isArray(props)) return null;
    for (const name of Object.keys(props).sort(byCodePoint)) {
      const type = props[name]?.type;
      if (!add(name, (typeof type === 'string' && kindOf(type)) || 'any')) return null;
    }
  } else {
    for (const line of linesOf(text)) {
      const colon = line.indexOf(':');
      const name = (colon < 0 ? line : line.slice(0, colon)).trim();
      const kind = kindOf(colon < 0 ? 'text' : line.slice(colon + 1).trim().toLowerCase());
      if (!kind || kind === 'any' || !add(name, kind)) return null;
    }
  }
  return out.length ? out : null;
}

// ---- sockets -------------------------------------------------------------------------------

/** Whether an output of kind `from` may go into an input of kind `to`. */
export function kindFits(from, to) {
  return from === to || from === 'any' || to === 'any' || to === 'text' || (from === 'list' && to === 'data');
}

const socket = (id, label, kind, required = false) => (required ? { id, label, kind, required } : { id, label, kind });

/** The sockets a box has now: { inputs, outputs }, or null for a type that is not known here. */
export function socketsOf(catalogue, box) {
  const type = catalogue.byId.get(box.type);
  if (!type) return null;
  const inputs = type.inputs.map((s) => ({ ...s }));
  const outputs = type.outputs.map((s) => ({ ...s }));
  const { rule, setting } = type.dynamic;
  const value = () => settingValue(type.settings.find((s) => s.id === setting), box.settings);
  if (rule === 'slots') {
    const names = [...new Set(slotsOf(value()).map((s) => s.name))].slice(0, MAX_SLOTS);
    inputs.unshift(...names.map((name) => socket(`slot.${name}`, name, 'any', true)));
  } else if (rule === 'cases') {
    casesOf(value()).forEach((label, i) => outputs.push(socket(`case.${i}`, label, 'any')));
    outputs.push(socket('other', 'Other', 'any'));
  } else if (rule === 'fields') {
    for (const [name, kind] of fieldsOf(value()) ?? []) outputs.push(socket(`field.${name}`, name, kind));
  } else if (rule === 'count') {
    for (let n = 1; n <= Math.floor(Math.max(0, value())); n++) inputs.push(socket(`in.${n}`, String(n), 'any'));
  } else if (rule === 'value') {
    outputs.push(socket('value', 'Value', kindOf(value()) ?? 'text'));
  }
  return { inputs, outputs };
}

/**
 * How the wires of a box follow when its sockets change from `before` to `after` (one side of
 * it): old id → new id, or null for a wire that has nowhere to go. A socket that was renamed in
 * place (one gone, one new, at the same position) keeps its wire.
 */
export function followSockets(before, after) {
  const now = new Set(after.map((s) => s.id));
  const was = new Set(before.map((s) => s.id));
  const gone = before.filter((s) => !now.has(s.id));
  const fresh = after.filter((s) => !was.has(s.id));
  const map = new Map(before.map((s) => [s.id, now.has(s.id) ? s.id : null]));
  if (gone.length === 1 && fresh.length === 1 && before.indexOf(gone[0]) === after.indexOf(fresh[0])) {
    map.set(gone[0].id, fresh[0].id);
  }
  return map;
}

/** Whether a wire from box `from` into `to` would go round in a circle. Back into a Loop's
 *  Result is the one way that may. */
export function makesCircle(doc, from, to, toSocket) {
  const types = new Map(doc.boxes.map((b) => [b.id, b.type]));
  const back = (box, id) => types.get(box) === 'loop' && id === 'result';
  if (from === to) return true;
  if (back(to, toSocket)) return false;
  const next = new Map();
  for (const w of doc.wires) {
    if (back(...w.to)) continue;
    if (!next.has(w.from[0])) next.set(w.from[0], []);
    next.get(w.from[0]).push(w.to[0]);
  }
  const seen = new Set();
  const todo = [to];
  while (todo.length) {
    const at = todo.pop();
    if (at === from) return true;
    if (seen.has(at)) continue;
    seen.add(at);
    todo.push(...(next.get(at) ?? []));
  }
  return false;
}

// ---- the document ----------------------------------------------------------------------------

export const DEFAULT_VIEW = { x: 0, y: 0, zoom: 1, snap: false, minimap: true };

/** An id like "b7" that `taken` (a Set) does not have; it is added. */
export function freshId(prefix, taken) {
  let n = taken.size + 1;
  while (taken.has(`${prefix}${n}`)) n += 1;
  const id = `${prefix}${n}`;
  taken.add(id);
  return id;
}

/** The document as text without how it is looked at and in which order boxes lie, to tell a
 *  change from none. */
export function contentKey(doc) {
  const sorted = (list) => [...list].sort((a, b) => (a.id < b.id ? -1 : 1));
  return JSON.stringify([sorted(doc.boxes), doc.wires, doc.points, doc.groups, doc.description]);
}

/** The bends of a wire, from its output on. */
export function bendsOf(doc, wire) {
  const byId = new Map(doc.points.map((p) => [p.id, p]));
  const out = [];
  for (let p = byId.get(wire.point); p && !out.includes(p); p = byId.get(p.parent)) out.unshift(p);
  return out;
}

/**
 * A copy of some boxes and groups, with the wires between them. `into`: the wires that came into
 * them from other boxes, for "paste with wires"; `of` is the workflow those boxes are in.
 */
export function copyPart(doc, boxIds, groupIds = new Set()) {
  const wires = doc.wires.filter((w) => boxIds.has(w.from[0]) && boxIds.has(w.to[0]));
  const used = new Set(wires.flatMap((w) => bendsOf(doc, w).map((p) => p.id)));
  return structuredClone({
    of: doc.id,
    boxes: doc.boxes.filter((b) => boxIds.has(b.id)),
    wires,
    points: doc.points.filter((p) => used.has(p.id)),
    groups: doc.groups.filter((g) => groupIds.has(g.id)),
    into: doc.wires.filter((w) => !boxIds.has(w.from[0]) && boxIds.has(w.to[0])).map(({ from, to }) => ({ from, to })),
  });
}

export const partIsEmpty = (part) => !part || (!part.boxes.length && !part.groups.length);

/** The rectangle around boxes and groups { x, y, w, h }, or null. Titles are above a box's y. */
export function boundsOf({ boxes = [], groups = [] }, title = 30) {
  let [x0, y0, x1, y1] = [Infinity, Infinity, -Infinity, -Infinity];
  const take = (x, y, w, h) => {
    x0 = Math.min(x0, x); y0 = Math.min(y0, y); x1 = Math.max(x1, x + w); y1 = Math.max(y1, y + h);
  };
  for (const b of boxes) take(b.x, b.y - title, b.w || 240, (b.h || 120) + title);
  for (const g of groups) take(g.x, g.y, g.w, g.h);
  return x0 === Infinity ? null : { x: x0, y: y0, w: x1 - x0, h: y1 - y0 };
}

/**
 * `doc` with a copied part added, moved by dx, dy. Everything gets a new id. `keepInto` also
 * wires it to the boxes its originals got their inputs from, where those are still there. In
 * another workflow a box with the same id is a different box, so there it never does.
 * Returns { doc, boxes, groups }: the new document and the new ids.
 */
export function pastePart(doc, part, dx, dy, keepInto = false) {
  const out = structuredClone(doc);
  const ids = (list) => new Set(list.map((x) => x.id));
  const taken = { b: ids(out.boxes), w: ids(out.wires), p: ids(out.points), g: ids(out.groups) };
  const there = new Set(taken.b);
  const boxes = new Map(part.boxes.map((b) => [b.id, freshId('b', taken.b)]));
  const points = new Map(part.points.map((p) => [p.id, freshId('p', taken.p)]));
  const groups = part.groups.map((g) => ({ ...g, id: freshId('g', taken.g), x: g.x + dx, y: g.y + dy }));
  out.boxes.push(...part.boxes.map((b) => ({ ...structuredClone(b), id: boxes.get(b.id), x: b.x + dx, y: b.y + dy })));
  out.points.push(...part.points.map((p) => {
    const next = { id: points.get(p.id), x: p.x + dx, y: p.y + dy };
    if (points.has(p.parent)) next.parent = points.get(p.parent);
    return next;
  }));
  out.groups.push(...groups);
  for (const w of part.wires) {
    const next = { id: freshId('w', taken.w), from: [boxes.get(w.from[0]), w.from[1]], to: [boxes.get(w.to[0]), w.to[1]] };
    if (points.has(w.point)) next.point = points.get(w.point);
    out.wires.push(next);
  }
  if (keepInto && part.of === doc.id) {
    for (const w of part.into) {
      if (there.has(w.from[0])) out.wires.push({ id: freshId('w', taken.w), from: [...w.from], to: [boxes.get(w.to[0]), w.to[1]] });
    }
  }
  return { doc: out, boxes: [...boxes.values()], groups: groups.map((g) => g.id) };
}

const PICKED = new Set(['file', 'folder', 'save']);

/**
 * A copied part for the workflow `id`. A file or folder is chosen for one workflow, so in another
 * one it has to be chosen again: { part, again }, where `again` are the places in `part.boxes` of
 * the boxes that lost their choice.
 */
export function partFor(catalogue, part, id) {
  if (part.of === id) return { part, again: [] };
  const again = [];
  const boxes = part.boxes.map((b, i) => {
    const picks = (catalogue.byId.get(b.type)?.settings ?? []).filter((s) => PICKED.has(s.field) && b.settings?.[s.id]);
    if (!picks.length) return b;
    again.push(i);
    const settings = { ...b.settings };
    for (const s of picks) delete settings[s.id];
    return { ...b, settings };
  });
  return { part: { ...part, boxes }, again };
}

/** The boxes an edit touched: another setting or another wire, not only another place. */
export function touchedBoxes(before, after) {
  const facts = (doc) => {
    const out = new Map(doc.boxes.map((b) => [b.id, [b.type, b.settings, []]]));
    for (const w of doc.wires) {
      out.get(w.from[0])?.[2].push(`${w.from.join('\n')}\n${w.to.join('\n')}`);
      out.get(w.to[0])?.[2].push(`${w.from.join('\n')}\n${w.to.join('\n')}`);
    }
    return new Map([...out].map(([id, fact]) => [id, JSON.stringify([fact[0], fact[1], fact[2].sort()])]));
  };
  const now = facts(after);
  return new Set([...facts(before)].filter(([id, fact]) => now.get(id) !== fact).map(([id]) => id));
}

/** Below this the words in the boxes are hard to read. */
export const READABLE_ZOOM = 0.6;

/**
 * How a workflow that was never looked at opens: { x, y, zoom }, the corner of the view and its
 * zoom. All of it (`all`) when that is still readable; else as much as is readable around where
 * one starts (`start`), and no empty room beyond the edges of the workflow. `w`, `h`: the size
 * of the canvas at 100%.
 */
export function firstView(all, start, w, h, edge = 24) {
  const fit = (b) => Math.min(w / (b.w + 2 * edge), h / (b.h + 2 * edge));
  const whole = fit(all);
  if (whole >= READABLE_ZOOM) {
    const zoom = Math.min(1, whole);
    return { x: all.x + all.w / 2 - w / zoom / 2, y: all.y + all.h / 2 - h / zoom / 2, zoom };
  }
  const zoom = Math.min(1, Math.max(READABLE_ZOOM, fit(start)));
  const place = (from, size, at, of, room) => {
    const middle = at + of / 2 - room / 2;
    return Math.max(from - edge, Math.min(from + size + edge - room, middle));
  };
  return { x: place(all.x, all.w, start.x, start.w, w / zoom), y: place(all.y, all.h, start.y, start.h, h / zoom), zoom };
}

const SAVE_AFTER_MS = 800;
const SAVE_WITHIN_MS = 5000;
/** How long a save waits: until nothing changed for a moment, but not longer than a few seconds
 *  after the first change that is not saved (`since`). */
export const saveDelay = (since, now) => Math.max(0, Math.min(SAVE_AFTER_MS, since + SAVE_WITHIN_MS - now));

/** Boxes in reading order: by column from the left, and from the top in each. */
export function readingOrder(boxes) {
  const rest = [...boxes].sort((a, b) => a.x - b.x || a.y - b.y);
  const out = [];
  while (rest.length) {
    const edge = rest[0].x + 80;
    const column = rest.splice(0, rest.findIndex((b) => b.x > edge) < 0 ? rest.length : rest.findIndex((b) => b.x > edge));
    out.push(...column.sort((a, b) => a.y - b.y || a.x - b.x));
  }
  return out;
}

/** What a box is called: its own title, or its type's. */
export function boxTitle(catalogue, box) {
  return box.title || catalogue.byId.get(box.type)?.title || box.type;
}
