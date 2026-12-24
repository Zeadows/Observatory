// S16: the Knowledge chip on the message box: which collections (Library › Knowledge) the chat on
// screen may search. Off by default and saved with the chat; a new chat holds its choice here and
// sends it with the first message (chat/turns.js). Passages never go to another computer: with a
// model there, a line above the box says so and Send waits (Rust refuses it as well).
//
// Live-view rule: built once; `sync()` runs on every keystroke, so it only rewrites what changed.

import { el, setText, setHidden } from '../dom.js';
import { openPopover } from '../popover.js';
import { toolIcon } from './toolchips.js';
import { toast } from './dialog.js';
import { errorText } from './chatfmt.js';
import { chipView, chipOptions, keepExisting, isRemoteModel, REMOTE_BLOCKER } from './knowledgefmt.js';

const smallButton = (label, onClick) => {
  const b = el('button', 'btn btn-small', label);
  b.type = 'button';
  b.addEventListener('click', onClick);
  return b;
};

/** Starts the chip. Returns { sync(), blocker(), ids() }. `notify` shows an error. */
export function startKnowledgeChip(ctx, { notify = (text) => toast(text, { kind: 'error' }) } = {}) {
  const { state, api, settings } = ctx;
  const { formEl } = ctx.dom;
  let list = null; // the collections, once read
  let loading = null;
  let failed = null; // why the last read failed; typing never asks again (see load)
  let saving = false;
  let picker = null;

  const chip = el('button', 'know-chip');
  chip.type = 'button';
  chip.setAttribute('aria-haspopup', 'listbox');
  chip.setAttribute('aria-expanded', 'false');
  const label = el('span', 'know-chip-label', 'Knowledge');
  chip.append(toolIcon('book'), label);
  formEl.querySelector('.composer-tools').append(chip);
  chip.addEventListener('click', () => (picker?.isOpen() ? picker.close() : open()));

  const line = el('div', 'know-remote');
  line.setAttribute('role', 'status');
  line.hidden = true;
  line.append(
    el('span', null, 'Knowledge is on, and this model runs on another computer. Passages are never sent there.'),
    smallButton('Turn Knowledge off', () => choose([])),
  );
  formEl.insertBefore(line, formEl.querySelector('.composer-box'));

  /** The open chat's saved choice. */
  const saved = (view = state.current) => (Array.isArray(view?.chat.knowledge) ? view.chat.knowledge : []);
  const ids = () => keepExisting(saved(), list);
  const blocker = () => (ids().length && isRemoteModel(state.selectedModel) ? REMOTE_BLOCKER : null);

  /**
   * Reads the collections. After a failure the choice is kept, the chip says so, and the next try
   * is when the list is opened, another chat is shown, or the collections changed.
   */
  function load() {
    loading ??= settings.api.knowledgeList()
      .then((answer) => {
        list = answer?.collections ?? [];
        failed = null;
      })
      .catch((err) => { failed = errorText(err); })
      .finally(() => {
        loading = null;
        dropDeleted();
        ctx.renderComposer?.();
      });
    return loading;
  }

  /** A collection deleted in the Library leaves the open chat's saved choice too. */
  function dropDeleted() {
    const view = state.current;
    if (!list || !view || view.readOnly || saving) return;
    const kept = ids();
    if (kept.length !== saved(view).length) choose(kept, { quiet: true });
  }

  let shownView = null;
  function sync() {
    const view = state.current;
    if (view !== shownView) {
      shownView = view;
      picker?.close({ focus: false }); // it was about the chat shown before
      failed = null;
      if (list) dropDeleted();
    }
    const now = ids();
    if (now.length && !list && !loading && !failed) load();
    const v = chipView(now, list, { remote: isRemoteModel(state.selectedModel), failed });
    setText(label, v.label);
    if (chip.title !== v.title) {
      chip.title = v.title;
      chip.setAttribute('aria-label', v.title);
    }
    chip.classList.toggle('is-on', v.on);
    chip.classList.toggle('is-blocked', v.blocked);
    chip.classList.toggle('is-failed', v.failed);
    chip.disabled = Boolean(view?.readOnly);
    setHidden(line, !v.blocked || Boolean(view?.readOnly));
  }

  async function choose(next, { quiet = false } = {}) {
    const view = state.current;
    if (!view || view.readOnly || saving) return;
    const before = saved(view);
    view.chat.knowledge = next;
    ctx.renderComposer?.();
    if (!view.chat.id) return; // a new chat sends it with its first message
    saving = true;
    picker?.setBusy(true);
    try {
      view.chat.knowledge = await api.knowledgeSet(view.chat.id, next);
    } catch (err) {
      view.chat.knowledge = before;
      if (!quiet) notify(errorText(err));
    }
    saving = false;
    picker?.setBusy(false);
    draw();
    ctx.renderComposer?.();
  }

  const toggle = (id) => {
    const now = ids();
    return choose(now.includes(id) ? now.filter((x) => x !== id) : [...now, id]);
  };

  const groups = () => [{ options: chipOptions(ids(), list) }];
  function draw() {
    if (!picker?.isOpen()) return;
    picker.update(groups());
    picker.setStatus(failed || !list ? `The collections could not be read. ${failed ?? ''} Close this list and open it again to try again.`.replace('  ', ' ')
      : groups()[0].options.length ? null : 'No collections yet. Make one in Library › Knowledge.');
  }

  async function open() {
    await load();
    picker = openPopover({
      anchor: chip,
      label: 'Knowledge collections this chat may search',
      heading: 'Knowledge',
      note: isRemoteModel(state.selectedModel)
        ? 'Works only with models on this PC. Passages are never sent to another computer.'
        : 'Passages that match your question are sent with it, and listed under the reply. Pick one or more.',
      groups: groups(),
      className: 'know-popover',
      footer: () => {
        const nodes = [];
        if (ids().length) {
          nodes.push(smallButton('Turn off', () => {
            picker.close();
            choose([]);
          }));
        }
        nodes.push(smallButton('Open Library', () => {
          picker.close({ focus: false });
          window.dispatchEvent(new CustomEvent('observatory:open-knowledge'));
        }));
        return nodes;
      },
      onPick: async (id) => {
        await toggle(id);
        draw();
      },
      onClose: () => { picker = null; },
    });
    picker.el.querySelector('[role="listbox"]')?.setAttribute('aria-multiselectable', 'true');
    draw();
    // With nothing to pick, focus goes to the way out.
    if (!groups()[0].options.length) picker.el.querySelector('.popover-foot button')?.focus();
  }

  window.addEventListener('observatory:knowledge-changed', () => {
    if (list || ids().length) load();
  });

  sync();
  return { sync, blocker, ids };
}
