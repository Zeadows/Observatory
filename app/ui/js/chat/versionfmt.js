// S6a: versions of a message (edits and regenerations keep the old one). The core sends
// `versions`: { <message id>: { index, count, ids } } for every shown message that has others
// (index is 1-based; ids are every version's id, oldest first). Pure: runs under `node --test`.

/** The version info for message `id`, or null when it has no other versions (or is malformed). */
export function versionOf(versions, id) {
  const v = versions && typeof versions === 'object' ? versions[id] : null;
  if (!v || !Array.isArray(v.ids) || v.ids.length < 2) return null;
  const count = v.ids.length;
  const index = Number.isInteger(v.index) && v.index >= 1 && v.index <= count ? v.index : v.ids.indexOf(id) + 1;
  if (index < 1) return null;
  return { index, count, ids: v.ids };
}

/** "2 / 3". */
export function versionLabel(v) {
  return `${v.index} / ${v.count}`;
}

/** "Version 2 of 3" (the control's accessible name). */
export function versionName(v) {
  return `Version ${v.index} of ${v.count}`;
}

/** The id of the version before (-1) or after (+1) the one shown, or null at either end. */
export function versionNeighbour(v, dir) {
  const i = v.index - 1 + (dir < 0 ? -1 : 1);
  return i >= 0 && i < v.count ? v.ids[i] : null;
}

/** A short key that changes when the control must be redrawn. */
export function versionKey(v) {
  return v ? `${v.index}/${v.count}/${v.ids.join(',')}` : '';
}

/**
 * Versions kept after the last message shown (a regenerate that never produced a reply): the
 * core sends them as `versions.end = { after: <last shown id | null>, ids }` (oldest first).
 * The ids when `end` belongs to `lastId`, else null.
 */
export function endVersions(versions, lastId) {
  const e = versions && typeof versions === 'object' ? versions.end : null;
  if (!e || typeof e !== 'object' || !Array.isArray(e.ids) || !e.ids.length) return null;
  if ((e.after ?? null) !== (lastId ?? null)) return null;
  return e.ids.every((id) => typeof id === 'string' && id) ? e.ids : null;
}
