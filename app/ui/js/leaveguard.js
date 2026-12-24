// Polish C: unsaved text is never lost without asking. A page says whether it holds unsaved
// text and how to ask about it. Leaving the page (shell.js), closing the window (the core holds
// the close, close_guard.rs) and an update's restart (updates.js) then wait until the owner has
// saved, discarded or chosen to keep editing. No DOM here: the pages draw the question.

/** The core's event when it has held back a close of the main window. */
export const CLOSE_ASKED = 'close-asked';

const guards = new Map(); // page id → { dirty(), ask(): Promise<boolean> (true: safe to leave) }
let asking = false;
let watcher = null;
let told = false;

export function setLeaveGuard(pageId, guard) {
  guards.set(pageId, guard);
}

function unsavedGuard(pageId) {
  const list = pageId === null ? [...guards.values()] : [guards.get(pageId)];
  return list.find((g) => g?.dirty()) ?? null;
}

/** Whether `pageId` (null: any page) holds unsaved text. */
export function holdsUnsaved(pageId = null) {
  return unsavedGuard(pageId) !== null;
}

/**
 * Resolves true when nothing is left unsaved (there was nothing, or it was saved or discarded)
 * and false to stay. Only one question is open at a time: a second request stays.
 */
export async function settleUnsaved(pageId = null) {
  if (asking) return false;
  const guard = unsavedGuard(pageId);
  if (!guard) return true;
  asking = true;
  try {
    return Boolean(await guard.ask());
  } catch {
    return false;
  } finally {
    asking = false;
  }
}

/** A page calls this whenever its text may have become unsaved, or saved. */
export function unsavedChanged() {
  const now = holdsUnsaved();
  if (!watcher || now === told) return;
  told = now;
  watcher(now);
}

/**
 * Tells the core when there is unsaved text, and answers a held close: ask, then close the
 * window unless the owner keeps editing. `api` is settingsApi; `listen` is Tauri's listener.
 */
export function startCloseGuard({ api, listen }) {
  const arm = (unsaved) => Promise.resolve(api.setCloseGuard(unsaved)).catch(() => {});
  watcher = arm;
  told = false;
  unsavedChanged();
  return listen(CLOSE_ASKED, async (event) => {
    // S18a: Quit asks here too, and then ends Observatory even with the tray setting on.
    const quit = event?.payload?.quit === true;
    const guard = unsavedGuard(null);
    if (guard) {
      // The core re-holds a close only after the page answers with arm(true). Answer only
      // once the owner has chosen to keep editing: if the question can't be shown, throws or
      // never resolves, the core's "unanswered" flag stays set and the next close goes
      // through, so a broken or reloading page can never trap the window.
      if (asking) return;
      asking = true;
      let leave;
      try {
        leave = Boolean(await guard.ask());
      } catch {
        return;
      } finally {
        asking = false;
      }
      if (!leave) {
        await arm(true);
        return;
      }
    }
    await Promise.resolve(api.closeWindow(quit)).catch(() => {});
  });
}
