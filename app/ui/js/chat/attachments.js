// Attachments on the Chat page, ported from LOCAL's public/js/attachments.js: the composer's
// tray (attach button, paste, drag and drop), the chips shown there and on sent messages, and
// the preview of exactly what the model is given.
//
// Files are read on this PC. Images are decoded and, if large, shrunk on a canvas here, then
// sent as PNG or JPEG; PDFs have their text read here by pdf.js in its own worker
// (chat/pdftext.js); the core then checks the bytes, keeps the file in Observatory's uploads
// folder and returns its description. Thumbnails are drawn on a <canvas> from bytes the core
// returns (`upload_image`): no image is ever loaded from a URL, so the strict CSP needs no
// change for them. No HTML strings: chips are built once and only their changing parts are
// written.

import { chatIcon } from './view.js';
import {
  MAX_FILE_BYTES, MAX_FILES, describe, isBig, fmtSize, detectFormat, fitImage, imageOutput, readingText,
  progressPercent, visionNote, errorShort, imageRefusal,
} from './attachfmt.js';
import { extractPdfText } from './pdftext.js';
import { toast } from './dialog.js';
import { errorText } from './chatfmt.js';
import { el } from '../dom.js';

const THUMB_PX = 36;
const bitmaps = new Map(); // upload id → Promise<ImageBitmap>

/**
 * The image the core keeps for `id`, decoded once per session. The core checks its size
 * before handing it over; the page checks the header again before decoding.
 */
function bitmapFor(api, id) {
  if (!bitmaps.has(id)) {
    const p = api.uploadImage(id).then((bytes) => {
      const refusal = imageRefusal(new Uint8Array(bytes));
      if (refusal) throw new Error(refusal);
      return createImageBitmap(new Blob([bytes]));
    });
    p.catch(() => bitmaps.delete(id));
    bitmaps.set(id, p);
  }
  return bitmaps.get(id);
}

/** Draws `bitmap` to fill a square canvas (its CSS size comes from the stylesheet). */
function drawCover(canvas, bitmap, size = THUMB_PX) {
  const dpr = window.devicePixelRatio || 1;
  canvas.width = Math.round(size * dpr);
  canvas.height = Math.round(size * dpr);
  const ctx = canvas.getContext('2d');
  const scale = Math.max(canvas.width / bitmap.width, canvas.height / bitmap.height);
  const w = bitmap.width * scale;
  const h = bitmap.height * scale;
  ctx.drawImage(bitmap, (canvas.width - w) / 2, (canvas.height - h) / 2, w, h);
}

function readAsBase64(blob) {
  return new Promise((resolve, reject) => {
    const r = new FileReader();
    r.onload = () => {
      const s = String(r.result);
      resolve(s.slice(s.indexOf(',') + 1));
    };
    r.onerror = () => reject(new Error('Could not read the file.'));
    r.readAsDataURL(blob); // a string only; nothing is loaded from it
  });
}

/**
 * Decodes a PNG, JPEG, WebP or GIF and re-encodes it as PNG or JPEG, shrunk if large. Its size
 * is read from the header first, and an unreadable header or one over 40 megapixels is refused
 * before anything is decoded (review 07 G2). The caller has already checked the 20 MiB cap.
 */
async function prepareImage(file) {
  const bytes = new Uint8Array(await file.arrayBuffer());
  const refusal = imageRefusal(bytes);
  if (refusal) throw new Error(refusal);
  let bitmap;
  try {
    bitmap = await createImageBitmap(new Blob([bytes]));
  } catch {
    throw new Error('This image type can’t be opened here. PNG, JPEG, WebP and GIF work.');
  }
  const { width, height } = fitImage(bitmap.width, bitmap.height);
  const canvas = document.createElement('canvas');
  canvas.width = width;
  canvas.height = height;
  const ctx = canvas.getContext('2d');
  const out = imageOutput(file);
  if (out.type === 'image/jpeg') {
    ctx.fillStyle = '#ffffff'; // JPEG has no transparency
    ctx.fillRect(0, 0, width, height);
  }
  ctx.drawImage(bitmap, 0, 0, width, height);
  const blob = await new Promise((r) => canvas.toBlob(r, out.type, 0.9));
  if (!blob) throw new Error('Could not prepare this image.');
  return { blob, name: out.name, thumb: bitmap };
}

/**
 * A chip for one attachment: thumbnail or file icon, name, description and (optionally)
 * remove. Returns `{ el, update(state) }`; `update` writes only what changed. `state`:
 * { meta, name, kind, status: 'reading'|'ready'|'error', error, thumb, progress }.
 */
export function attachmentChip(api, { onOpen = null, onRemove = null } = {}) {
  const chip = el('div', 'att-chip');
  const visual = el('div', 'att-visual');
  const text = el('div', 'att-text');
  const name = el('div', 'att-name');
  const desc = el('div', 'att-desc');
  const bar = el('div', 'att-progress');
  const fill = el('span', 'att-progress-fill');
  bar.append(fill);
  bar.hidden = true;
  text.append(name, desc, bar);
  chip.append(visual, text);
  let shown = {};
  let drawn = null; // what the visual shows: 'icon:<kind>', 'thumb' or 'canvas:<id>'
  let removeBtn = null;

  if (onRemove) {
    const x = el('button', 'icon-btn small att-remove');
    x.type = 'button';
    x.title = 'Remove';
    x.append(chatIcon('close'));
    x.addEventListener('click', (e) => {
      e.stopPropagation();
      onRemove();
    });
    chip.append(x);
    removeBtn = x;
  }

  const open = () => {
    if (chip.dataset.status === 'ready' && onOpen) onOpen(shown.meta);
  };
  chip.addEventListener('click', (e) => {
    if (!e.target.closest('.att-remove')) open();
  });
  chip.addEventListener('keydown', (e) => {
    if ((e.key === 'Enter' || e.key === ' ') && e.target === chip) {
      e.preventDefault();
      open();
    }
  });

  function drawVisual(s) {
    const kind = s.meta?.kind || s.kind;
    if (s.status === 'error') {
      // A refused file shows the warning sign, whatever kind it would have been.
      if (drawn === 'icon:alert') return;
      drawn = 'icon:alert';
      visual.replaceChildren(chatIcon('alert', 'md'));
      return;
    }
    if (kind === 'image' && s.thumb) {
      if (drawn === 'thumb') return;
      drawn = 'thumb';
      const canvas = el('canvas', 'att-thumb');
      drawCover(canvas, s.thumb);
      visual.replaceChildren(canvas);
      return;
    }
    if (kind === 'image' && s.meta?.id) {
      const key = `canvas:${s.meta.id}`;
      if (drawn === key) return;
      drawn = key;
      const canvas = el('canvas', 'att-thumb');
      visual.replaceChildren(chatIcon('image', 'md'));
      bitmapFor(api, s.meta.id)
        .then((bmp) => {
          if (drawn !== key) return;
          drawCover(canvas, bmp);
          visual.replaceChildren(canvas);
        })
        .catch(() => { /* the icon stays */ });
      return;
    }
    const key = `icon:${kind === 'image' ? 'image' : 'file'}`;
    if (drawn === key) return;
    drawn = key;
    visual.replaceChildren(chatIcon(kind === 'image' ? 'image' : 'file', 'md'));
  }

  function update(s) {
    shown = s;
    const status = s.status ?? 'ready';
    if (chip.dataset.status !== status) {
      chip.dataset.status = status;
      chip.className = `att-chip att-${status}`;
    }
    chip.classList.toggle('att-big', status === 'ready' && isBig(s.meta));
    const kind = s.meta?.kind || (s.kind === 'file' ? null : s.kind) || 'file';
    if (chip.dataset.kind !== kind) chip.dataset.kind = kind;
    const label = s.meta?.name || s.name || 'file';
    if (name.textContent !== label) name.textContent = label;
    name.title = label;
    let d;
    if (status === 'reading') d = readingText(s);
    else if (status === 'error') d = errorShort(label, s.error);
    else d = describe(s.meta);
    if (desc.textContent !== d) desc.textContent = d;
    desc.title = status === 'error' ? String(s.error ?? '') : '';
    const pct = status === 'reading' ? progressPercent(s) : null;
    bar.hidden = pct === null;
    // Width through the CSSOM is allowed by the page's CSP (no inline style attribute).
    if (pct !== null && fill.style.width !== `${pct}%`) fill.style.width = `${pct}%`;
    const clickable = status === 'ready' && Boolean(onOpen && s.meta);
    if (clickable) {
      chip.tabIndex = 0;
      chip.setAttribute('role', 'button');
      chip.title = `${label}: see exactly what the model is given`;
    } else {
      chip.removeAttribute('tabindex');
      chip.removeAttribute('role');
      chip.title = status === 'error' ? `${label}: ${s.error ?? ''}` : '';
    }
    chip.setAttribute('aria-busy', String(status === 'reading'));
    removeBtn?.setAttribute('aria-label', `Remove ${label}`);
    drawVisual(s);
  }

  return { el: chip, update };
}

/** A sent message's attachment: built once, never changes. */
export function sentChip(api, meta, onOpen) {
  const chip = attachmentChip(api, { onOpen });
  chip.update({ meta, status: 'ready' });
  return chip.el;
}

/** LOCAL's preview: the extracted text, or the image as the model gets it. */
export async function previewAttachment(api, meta, { vision = null } = {}) {
  const dlg = el('dialog', 'dialog preview-dialog');
  const box = el('div', 'dialog-box');
  const head = el('div', 'preview-head');
  const titles = el('div', 'preview-titles');
  const h = el('h2', null, meta.name);
  const sub = el('p', 'preview-sub', `${describe(meta)} · ${fmtSize(meta.size)} · read on this PC`);
  titles.append(h, sub);
  const close = el('button', 'icon-btn small');
  close.type = 'button';
  close.title = 'Close';
  close.setAttribute('aria-label', 'Close');
  close.append(chatIcon('close'));
  close.addEventListener('click', () => dlg.close());
  head.append(titles, close);
  const body = el('div', 'preview-body');
  const wait = el('p', 'preview-note', 'Loading…');
  body.append(wait);
  box.append(head, body);
  dlg.append(box);
  dlg.addEventListener('click', (e) => { if (e.target === dlg) dlg.close(); });
  dlg.addEventListener('close', () => dlg.remove());
  document.body.append(dlg);
  dlg.showModal();
  close.focus();

  try {
    if (meta.kind === 'image') {
      const bmp = await bitmapFor(api, meta.id);
      const canvas = el('canvas', 'preview-image');
      canvas.width = bmp.width;
      canvas.height = bmp.height;
      canvas.getContext('2d').drawImage(bmp, 0, 0);
      const note = el('p', 'preview-note', vision === false
        ? 'The model picked now can’t see images, so it is only told that an image was attached.'
        : 'This is the picture the model is given.');
      body.replaceChildren(note, canvas);
    } else {
      const { text } = await api.uploadText(meta.id);
      const note = el('p', 'preview-note', meta.truncated
        ? `This is the text the model is given. The file was longer, so only the first ${text.length.toLocaleString('en-GB')} characters are included.`
        : 'This is the text the model is given, exactly as read from the file.');
      const pre = el('pre', 'preview-text', text);
      pre.tabIndex = 0;
      body.replaceChildren(note, pre);
    }
  } catch (err) {
    wait.textContent = `Couldn’t load it. ${errorText(err)}`;
    wait.classList.add('is-error');
  }
}

/**
 * The composer's tray. `onChange()` runs after any change (the page re-checks Send);
 * `vision()` is true/false/null for the model picked now, `model()` its name.
 */
export class AttachmentTray {
  constructor({ api, el: host, onChange = () => {}, vision = () => null, model = () => '', onOpen = null }) {
    this.api = api;
    this.host = host;
    this.onChange = onChange;
    this.vision = vision;
    this.model = model;
    this.onOpen = onOpen;
    this.items = []; // { key, name, kind, status, meta?, error?, thumb?, progress?, chip, abort }
    this.nextKey = 1;
    this.list = el('div', 'att-list');
    this.note = el('p', 'att-note');
    this.noteText = el('span');
    this.note.append(chatIcon('alert'), this.noteText);
    this.note.hidden = true;
    host.append(this.list, this.note);
    host.hidden = true;
  }

  /** Re-draws the parts that depend on the rest of the page (the vision note). */
  refresh() {
    const images = this.items.some((p) => p.kind === 'image' && p.status !== 'error');
    const blind = images && this.vision() === false;
    if (this.note.hidden !== !blind) this.note.hidden = !blind;
    if (blind) {
      const t = visionNote(this.model());
      if (this.noteText.textContent !== t) this.noteText.textContent = t;
    }
    const empty = this.items.length === 0;
    if (this.host.hidden !== empty) this.host.hidden = empty;
  }

  #changed(item) {
    item?.chip.update(item);
    this.refresh();
    this.onChange();
  }

  #remove(item) {
    const i = this.items.indexOf(item);
    if (i < 0) return;
    this.items.splice(i, 1);
    item.chip.el.remove();
    item.abort?.abort();
    if (item.meta?.id) this.api.uploadDelete(item.meta.id).catch(() => {});
    this.#changed(null);
  }

  #track(state) {
    const item = { key: this.nextKey++, ...state };
    item.chip = attachmentChip(this.api, { onOpen: this.onOpen, onRemove: () => this.#remove(item) });
    item.chip.update(item);
    this.items.push(item);
    this.list.append(item.chip.el);
    return item;
  }

  addFiles(files) {
    for (const f of files) this.#add(f);
  }

  async #add(file) {
    if (this.items.length >= MAX_FILES) {
      toast(`Up to ${MAX_FILES} files per message.`, { kind: 'error' });
      return;
    }
    const isImage = file.type.startsWith('image/');
    const item = this.#track({
      name: file.name || (isImage ? 'pasted image.png' : 'file'),
      kind: isImage ? 'image' : 'file',
      status: 'reading',
      abort: new AbortController(),
    });
    this.#changed(item);
    try {
      if (file.size === 0) throw new Error('That file is empty.');
      if (file.size > MAX_FILE_BYTES) throw new Error(`Too big (${fmtSize(file.size)}; the limit is 20 MiB).`);
      let blob = file;
      let pdf;
      if (isImage) {
        const img = await prepareImage(file);
        blob = img.blob;
        item.name = img.name;
        item.thumb = img.thumb;
        if (blob.size > MAX_FILE_BYTES) throw new Error('This image is too big even after shrinking.');
      } else {
        const head = new Uint8Array(await file.slice(0, 1029).arrayBuffer());
        if (detectFormat(head) === 'pdf') {
          item.kind = 'pdf';
          this.#changed(item);
          const bytes = new Uint8Array(await file.arrayBuffer());
          pdf = await extractPdfText(bytes, {
            signal: item.abort.signal,
            onProgress: (page, pages) => {
              item.progress = { page, pages };
              if (this.items.includes(item)) this.#changed(item);
            },
          });
        }
      }
      if (!this.items.includes(item)) return; // removed while reading
      const data = await readAsBase64(blob);
      const { attachment } = await this.api.uploadAdd(item.name, data, pdf);
      if (!this.items.includes(item)) {
        this.api.uploadDelete(attachment.id).catch(() => {}); // removed meanwhile
        return;
      }
      item.meta = attachment;
      item.kind = attachment.kind;
      item.status = 'ready';
      item.progress = null;
      // A model that can't see images is explained by the note above the composer; no toast.
    } catch (err) {
      if (err?.name === 'AbortError' || !this.items.includes(item)) return;
      item.status = 'error';
      item.error = errorText(err);
      item.progress = null;
    }
    item.abort = null;
    this.#changed(item);
  }

  /** True while any file is still being read. */
  get reading() {
    return this.items.some((p) => p.status === 'reading');
  }

  /** Descriptions of the files ready to send, in tray order. */
  ready() {
    return this.items.filter((p) => p.status === 'ready').map((p) => p.meta);
  }

  /** After a send started: the ready files now belong to the message. Returns them. */
  takeReady() {
    const taken = [];
    for (const p of [...this.items]) {
      if (p.status !== 'ready') continue;
      taken.push(p.meta);
      this.items.splice(this.items.indexOf(p), 1);
      p.chip.el.remove();
    }
    this.#changed(null);
    return taken;
  }

  /** Puts files back after a send the core refused before it started (they were not used). */
  restore(metas) {
    for (const meta of metas) {
      if (this.items.some((p) => p.meta?.id === meta.id)) continue;
      this.#track({ name: meta.name, kind: meta.kind, status: 'ready', meta });
    }
    this.#changed(null);
  }
}
