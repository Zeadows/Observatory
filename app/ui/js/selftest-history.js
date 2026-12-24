// The chat self-test's S6a steps (history: the virtualised chat list, windowed messages and
// versions of a message), page side; the core seeds the chats and checks the report and the
// stored chat in app/src-tauri/src/diag/selftest_history.rs. Against the fake Ollama only,
// through the real UI:
//   1. the list draws only part of its chats, as lists with positions, with one tab stop, and
//      End / Up / Home move between chats;
//   2. the long chat (found with the list's search) opens at its end with most messages not
//      drawn; Find counts a word only its first message has, and going to it draws it;
//   3. "Try again" keeps the old reply ("2 / 2"), "‹" shows it again ("1 / 2"), and editing an
//      earlier question keeps the old one ("2 / 2");
//   4. S15: the Branches panel lists every branch, shows the old question's branch from two
//      choices away, and goes back to the edited one.

import { $ } from './dom.js';

const key = (el, k, extra = {}) => el.dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true, ...extra }));

/** Runs the steps; returns the `history` part of the report. `waitFor` and `open` are selftest.js's. */
export async function runHistorySelftest({ mode, waitFor, open }) {
  const h = mode.history ?? {};
  const out = { list: {}, long: {}, versions: {}, branches: {} };
  try {
    await open('chat');
    const list = $('#chat-list');
    const scroll = $('#chat-scroll');
    const send = $('#chat-send');
    const idle = () => waitFor('the composer to be free', () => !send.classList.contains('is-stop'), 20000);

    // 1. The virtualised list (shown first if the window is narrow enough to fold it away).
    // Every chat, including the ones the earlier steps made (the list is asked again, as after
    // an import, in case its last refresh came before the last of them).
    window.dispatchEvent(new Event('observatory:chats-changed'));
    await waitFor('the whole chat list', () => Number(list.dataset.total) === h.chats);
    const toggle = $('#sidebar-toggle');
    if (toggle.getAttribute('aria-expanded') !== 'true') toggle.click();
    // Reached after several page changes: the page must still be laid out (shell.js once hid
    // the whole content area after the first change).
    await waitFor('the chat list laid out', () => list.clientHeight > 0);
    out.list.view = { width: innerWidth, height: innerHeight, list: list.clientHeight };
    out.list.total = Number(list.dataset.total);
    const items = [...list.querySelectorAll('.chat-item')];
    out.list.drawn = items.length;
    out.list.aria = items.length > 0 && items.every((r) => {
      const pos = Number(r.getAttribute('aria-posinset'));
      const size = Number(r.getAttribute('aria-setsize'));
      return r.getAttribute('role') === 'listitem' && r.parentElement?.getAttribute('role') === 'list'
        && pos >= 1 && pos <= size;
    });
    out.list.oneTabStop = list.querySelectorAll('[tabindex="0"]').length > 0
      && list.querySelectorAll('.chat-open[tabindex="0"]').length === 1;
    const stop = await waitFor('focus in the list', () => {
      const s = list.querySelector('.chat-open[tabindex="0"]');
      s?.focus();
      return document.activeElement === s && s;
    });
    const firstItem = stop.closest('.chat-item');
    key(stop, 'End');
    const last = document.activeElement?.closest('.chat-item');
    const lists = () => list.querySelectorAll('.chat-group-list');
    out.list.endReached = Boolean(last) && last !== firstItem
      && last.getAttribute('aria-posinset') === last.getAttribute('aria-setsize')
      && [...lists()].at(-1)?.lastElementChild === last;
    key(document.activeElement, 'ArrowUp');
    const before = document.activeElement?.closest('.chat-item');
    out.list.arrowMoved = Boolean(before) && before !== last && before.nextElementSibling === last;
    key(document.activeElement, 'Home');
    const top = document.activeElement?.closest('.chat-item');
    out.list.homeTop = top?.getAttribute('aria-posinset') === '1' && lists()[0]?.firstElementChild === top
      && list.querySelectorAll('.chat-open[tabindex="0"]').length === 1;

    // 2. The long chat, found with the list's search.
    const search = $('#chat-search');
    search.value = h.longTitle;
    key(search, 'Enter');
    await waitFor('the search result', () => list.dataset.total === '1'
      && list.querySelector('.chat-item-title')?.textContent === h.longTitle);
    list.querySelector('.chat-open').click();
    await waitFor('the long chat', () => $('#chat-title').textContent === h.longTitle && scroll.querySelector('.msg[data-id]'));
    key(search, 'Escape');
    const rows = () => [...scroll.querySelectorAll('.chat-column > .msg[data-id]')];
    await waitFor('the long chat at its end', () => scroll.scrollHeight - scroll.scrollTop - scroll.clientHeight < 120);
    out.long.rows = rows().length;
    out.long.stubs = scroll.querySelectorAll('.msg.is-stub').length;
    out.long.atEnd = true;
    out.long.lastDrawn = !rows().at(-1)?.classList.contains('is-stub');
    const firstId = rows()[0]?.dataset.id;
    const firstWasStub = rows()[0]?.classList.contains('is-stub');
    key(document, 'f', { ctrlKey: true });
    const find = await waitFor('the find bar', () => document.querySelector('.find-bar:not([hidden]) .find-input'));
    find.value = h.firstMarker;
    find.dispatchEvent(new Event('input', { bubbles: true }));
    await waitFor('the match counted', () => document.querySelector('.find-count')?.textContent === '1 of 1');
    out.long.findCounted = firstWasStub === true;
    out.long.view = { scrollTop: scroll.scrollTop, height: scroll.clientHeight, drawnNow: !scroll.querySelector(`.msg[data-id="${firstId}"]`)?.classList.contains('is-stub') };
    const first = await waitFor('the first message drawn', () => {
      const el = scroll.querySelector(`.msg[data-id="${firstId}"]`);
      return el && !el.classList.contains('is-stub') && el;
    });
    // Drawn, and kept drawn while it holds the current match (which is highlighted).
    await new Promise((r) => setTimeout(r, 300));
    const current = typeof CSS !== 'undefined' && CSS.highlights ? CSS.highlights.get('find-current') : null;
    const range = current ? [...current][0] : null;
    out.long.findDrew = !first.classList.contains('is-stub') && first.isConnected
      && (!CSS.highlights || Boolean(range && first.contains(range.startContainer)));
    key(find, 'Escape');

    // 3. Versions: try again, switch back, edit an earlier question.
    $('#chat-jump')?.click();
    scroll.scrollTop = scroll.scrollHeight;
    const lastReply = () => rows().filter((r) => r.classList.contains('msg-assistant')).at(-1);
    const label = (el) => el?.querySelector('.msg-versions-label')?.textContent ?? '';
    const regen = await waitFor('Try again', () => {
      const btn = lastReply()?.querySelector('.icon-btn[aria-label="Try again"]');
      return btn && !btn.hidden && btn;
    });
    regen.click();
    await waitFor('the regenerated reply with its versions', () => label(lastReply()) === '2 / 2', 20000);
    await idle();
    out.versions.regenerated = label(lastReply());
    const back = await waitFor('the previous version arrow', () => {
      const btn = lastReply()?.querySelector('.msg-versions [data-dir="-1"]');
      return btn && !btn.disabled && btn;
    });
    back.click();
    await waitFor('the first version shown', () => label(lastReply()) === '1 / 2');
    out.versions.switchedBack = label(lastReply());
    // The earlier question may still be a stub for a moment (S9: WebKitGTK draws the rows in
    // view a little later than WebView2), so wait until it is drawn.
    const question = await waitFor('the earlier question drawn', () => rows()
      .filter((r) => r.classList.contains('msg-user') && !r.classList.contains('is-stub'))
      .at(-2));
    const qIndex = rows().indexOf(question);
    question.querySelector('.icon-btn[aria-label="Edit"]').click();
    const ta = await waitFor('the edit box', () => question.querySelector('.edit-box textarea'));
    ta.value = h.editText;
    ta.dispatchEvent(new Event('input', { bubbles: true }));
    [...question.querySelectorAll('.edit-box button')].find((x) => x.textContent === 'Send edited message').click();
    await waitFor('the edited question with its versions', () => {
      const q = rows()[qIndex];
      return q?.querySelector('.bubble')?.textContent === h.editText && label(q) === '2 / 2' && q;
    }, 20000);
    await idle();
    await waitFor('the reply to the edited question', () => rows().length === qIndex + 2
      && lastReply()?.dataset.stored === 'true');
    out.versions.edited = label(rows()[qIndex]);

    // 4. The branch tree: shows a reply of the old question's branch, then the edited one again.
    const panel = $('#branch-panel');
    const branches = await waitFor('the Branches button', () => !$('#chat-branches').hidden && $('#chat-branches'));
    branches.click();
    const treeRows = () => [...panel.querySelectorAll('[role="treeitem"]')];
    await waitFor('the branch tree', () => !panel.hidden && treeRows().length > 1);
    out.branches.rows = treeRows().length;
    out.branches.oneTabStop = treeRows().filter((r) => r.tabIndex === 0).length === 1;
    const settled = (what, count) => waitFor(what, () => rows().length === count
      && treeRows().length === out.branches.rows && treeRows().some((r) => r.getAttribute('aria-selected') === 'true')
      && !send.classList.contains('is-stop'));
    treeRows()[2].click(); // the first reply to the last question of the old branch
    await settled('the old branch', h.longMessages);
    await waitFor('the old branch marked in the tree', () => treeRows()[2].getAttribute('aria-selected') === 'true');
    out.branches.shown = rows().length;
    treeRows().at(-1).click();
    await settled('the edited branch again', qIndex + 2);
    out.branches.back = label(rows()[qIndex]);
    $('#branch-close').click();
    out.branches.closed = panel.hidden;
  } catch (err) {
    out.error = String(err?.message ?? err);
  }
  return out;
}
