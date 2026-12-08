// The HTML preview panel, ported from LOCAL (public/js/preview.js). Shows an HTML code block from
// a reply, offline, in a fully sandboxed frame. JavaScript is OFF.
//
// How it is kept apart from the app (the full design is in app/src-tauri/src/preview_service.rs):
// - The code is first reduced to an allowlist by preview-sanitize.js (the browser's own parser,
//   in a detached document; layout and look only, no addresses except data: pictures and fonts).
//   The core checks that copy again (preview_check.rs) before it keeps it, in memory only.
// - The frame loads http://preview.localhost/<id>, a separate origin served by the core's
//   `preview` scheme, with sandbox="" set BEFORE its address: no scripts, no same-origin (so not
//   even its own storage), no forms, pop-ups, top navigation or downloads. It cannot see
//   window.__TAURI__, the app's page, chats or settings.
// - The core gives the page its own strict policy: no scripts, nothing from any web address, no
//   fetch, framed only by the app. The app's own policy may frame only http://preview.localhost.
// - This page never listens for messages from the frame. No address bar, no navigation.
// The chat self-test (selftest-preview.js) checks all of this in the real WebView2.

import { chatIcon } from './view.js';
import { toast } from './dialog.js';
import { errorText } from './chatfmt.js';
import { sanitizePreview, removedSummary } from './preview-sanitize.js';

const WIDTHS = [
  { id: 'phone', label: 'Phone', px: 375 },
  { id: 'tablet', label: 'Tablet', px: 768 },
  { id: 'desktop', label: 'Desktop', px: 1280 },
];

/** The "left out for safety" line: how many parts, and which. */
export function removedNote(removed) {
  const total = removed.reduce((n, r) => n + r.count, 0);
  if (!total) return null;
  return {
    summary: `${total} ${total === 1 ? 'part' : 'parts'} left out for safety`,
    detail: `${removedSummary(removed)}. Copy code still copies the original.`,
  };
}

/** A fully sandboxed frame for one preview address. The sandbox is set before the address. */
export function makePreviewFrame(url) {
  const frame = document.createElement('iframe');
  frame.setAttribute('sandbox', ''); // nothing allowed: no scripts, same-origin, forms, pop-ups or navigation
  frame.setAttribute('referrerpolicy', 'no-referrer');
  frame.setAttribute('allow', ''); // no camera, microphone, location, fullscreen…
  frame.setAttribute('loading', 'eager');
  frame.setAttribute('title', 'Preview of the code (offline, JavaScript off)');
  frame.className = 'preview-frame';
  frame.src = url;
  return frame;
}

function button(label, iconName, onClick) {
  const b = document.createElement('button');
  b.type = 'button';
  b.className = 'btn btn-small';
  if (iconName) b.append(chatIcon(iconName));
  const s = document.createElement('span');
  s.textContent = label;
  b.append(s);
  b.addEventListener('click', onClick);
  return b;
}

/**
 * Opens the panel for `html` (the code block's original text). `create(safeHtml)` is the core's
 * `preview_create`, resolving { id, url }. Resolves the open dialog, or null when it could not.
 */
export async function openPreview(html, create) {
  // The original code is never changed; only the safe copy goes to the core and is shown.
  let safe;
  try {
    safe = sanitizePreview(html);
  } catch {
    toast('This code could not be prepared for a preview.', { kind: 'error', timeout: 6000 });
    return null;
  }
  let created;
  try {
    created = await create(safe.html);
  } catch (err) {
    toast(errorText(err), { kind: 'error', timeout: 6000 });
    return null;
  }

  const dlg = document.createElement('dialog');
  dlg.className = 'dialog preview-panel';
  dlg.setAttribute('aria-label', 'Code preview');

  // One compact bar (title, widths, size, Reload, Copy code, close) and one short line of notes,
  // so nearly all of the panel is the page itself.
  const h = document.createElement('h2');
  h.className = 'preview-title';
  h.textContent = 'Preview';
  const close = document.createElement('button');
  close.type = 'button';
  close.className = 'icon-btn small';
  close.title = 'Close (Esc)';
  close.setAttribute('aria-label', 'Close preview');
  close.append(chatIcon('close'));
  close.addEventListener('click', () => dlg.close());

  const notes = document.createElement('div');
  notes.className = 'preview-notes';
  const offline = document.createElement('span');
  offline.className = 'preview-offline';
  offline.textContent = 'Offline preview: anything from the internet is blocked.';
  const nojs = document.createElement('span');
  nojs.textContent = 'JavaScript is off, so only HTML and CSS work.';
  notes.append(offline, nojs);
  const note = removedNote(safe.removed);
  if (note) {
    const left = document.createElement('details');
    left.className = 'preview-removed';
    const sum = document.createElement('summary');
    sum.textContent = note.summary;
    const list = document.createElement('span');
    list.textContent = note.detail;
    left.append(sum, list);
    notes.append(left);
  }

  const bar = document.createElement('div');
  bar.className = 'preview-bar';
  const sizes = document.createElement('div');
  sizes.className = 'segmented';
  sizes.setAttribute('role', 'radiogroup');
  sizes.setAttribute('aria-label', 'Preview width');
  const sizeLabel = document.createElement('span');
  sizeLabel.className = 'preview-size num';

  const stage = document.createElement('div');
  stage.className = 'preview-stage';
  const holder = document.createElement('div');
  holder.className = 'preview-holder';
  stage.append(holder);
  let frame = makePreviewFrame(created.url);
  holder.append(frame);

  let width = WIDTHS[2];
  // Show the chosen width at its real size, scaled down when the panel is narrower. CSSOM
  // properties only (the app's policy allows no inline style attributes).
  const fit = () => {
    const avail = Math.max(1, stage.clientWidth - 16); // the stage's 8 px padding each side
    const scale = Math.min(1, avail / width.px);
    const height = Math.max(200, (stage.clientHeight - 16) / scale);
    frame.style.width = `${width.px}px`;
    frame.style.height = `${height}px`;
    frame.style.transform = scale < 1 ? `scale(${scale})` : '';
    holder.style.width = `${Math.round(width.px * scale)}px`;
    holder.style.height = `${Math.round(height * scale)}px`;
    sizeLabel.textContent = `${width.px} px wide${scale < 1 ? ` · shown at ${Math.round(scale * 100)}%` : ''}`;
  };
  for (const w of WIDTHS) {
    const b = document.createElement('button');
    b.type = 'button';
    b.textContent = w.label;
    b.setAttribute('role', 'radio');
    b.setAttribute('aria-checked', String(w === width));
    b.addEventListener('click', () => {
      width = w;
      for (const x of sizes.children) {
        x.setAttribute('aria-checked', String(x === b));
      }
      fit();
    });
    sizes.append(b);
  }

  const reload = button('Reload', 'refresh', async () => {
    // A fresh copy each time (also works after the 30-minute expiry).
    try {
      created = await create(safe.html);
    } catch (err) {
      toast(errorText(err), { kind: 'error' });
      return;
    }
    const next = makePreviewFrame(created.url);
    frame.replaceWith(next);
    frame = next;
    fit();
  });
  const copy = button('Copy code', 'copy', async () => {
    try {
      await navigator.clipboard.writeText(html); // the original, not the safe copy
      toast('Code copied.');
    } catch {
      toast('Could not copy. Select the code in the reply and press Ctrl+C instead.', { kind: 'error' });
    }
  });
  const spacer = document.createElement('span');
  spacer.className = 'preview-spacer';
  bar.append(h, sizes, sizeLabel, spacer, reload, copy, close);

  dlg.append(bar, notes, stage);
  const observer = new ResizeObserver(fit);
  dlg.addEventListener('close', () => {
    observer.disconnect();
    dlg.remove();
  });
  document.body.append(dlg);
  observer.observe(stage);
  dlg.showModal();
  fit();
  close.focus();
  return dlg;
}
