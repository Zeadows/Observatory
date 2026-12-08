// Attachments: LOCAL's limits, descriptions and PDF text rules (public/js/attachments.js and
// server/files/pdf-worker.js), as pure functions so they run under `node --test`.
// The Rust core checks everything again; these only decide what the page shows and sends.

import { bytesText } from '../format.js';

export const MAX_FILE_BYTES = 20 * 1024 * 1024;
export const MAX_FILES = 8;
export const MAX_IMAGE_SIDE = 1600; // larger images are shrunk before sending
export const WARN_TOKENS = 5000;
export const MAX_PDF_PAGES = 500;
export const MAX_TEXT_CHARS = 200000;
export const PDF_TIMEOUT_MS = 60000;

/** LOCAL's wording for what can go wrong while reading a PDF on this PC. */
export const PDF_ERRORS = {
  password: 'This PDF is password-protected, so it can’t be read.',
  damaged: 'This file looks like a PDF but could not be opened. It may be damaged.',
  timeout: 'This PDF took too long to read (over a minute), so it was skipped.',
  unreadable: 'This PDF could not be read.',
  start: 'The PDF reader could not start, so this PDF was skipped.',
};

export const approxTokens = (chars) => Math.ceil((chars || 0) / 4);
const fmtInt = (n) => n.toLocaleString('en-GB');

/** "512 bytes", "14 KiB", "2.4 MiB" (LOCAL's fmtSize, through the app's one size formatter). */
export function fmtSize(bytes) {
  return bytesText(bytes);
}

/**
 * One short line for a file that can't be attached, so every card in the tray is the same
 * height: "Can't read .zip files". The full reason goes in the card's tooltip.
 */
export function errorShort(name, error) {
  const e = String(error ?? '');
  const ext = /\.([a-z0-9]{1,8})$/i.exec(String(name ?? ''))?.[1]?.toLowerCase();
  if (/can['’]t be read here/i.test(e)) return ext ? `Can’t read .${ext} files` : 'Can’t read this kind of file';
  if (/too big/i.test(e)) return 'Too big to attach';
  if (/password/i.test(e)) return 'Password-protected';
  if (/scanned|pictures of text/i.test(e)) return 'No text (scanned pages?)';
  if (/empty|no text/i.test(e)) return 'No text in it';
  if (/damaged/i.test(e)) return 'Can’t open: may be damaged';
  if (/too long/i.test(e)) return 'Took too long to read';
  if (/^up to \d+ files/i.test(e)) return 'Too many files';
  return e || 'Can’t attach this file'; // unknown wording: shown whole, cut to one line by CSS
}

/** LOCAL's one-line description: "Image · 800×600", "PDF · 3 pages · ≈1,200 tokens". */
export function describe(meta) {
  if (!meta) return '';
  if (meta.kind === 'image') return meta.width ? `Image · ${meta.width}×${meta.height}` : 'Image';
  const parts = [meta.kind === 'pdf' ? `PDF · ${meta.pages} page${meta.pages === 1 ? '' : 's'}` : 'Text'];
  parts.push(`≈${fmtInt(approxTokens(meta.chars))} tokens`);
  if (meta.truncated) parts.push('first part only');
  return parts.join(' · ');
}

/** A file whose text is large enough to fill much of a small model's memory. */
export const isBig = (meta) => Boolean(meta) && meta.kind !== 'image' && approxTokens(meta.chars) > WARN_TOKENS;

const startsWith = (bytes, magic) => magic.every((b, i) => bytes[i] === b);

/**
 * LOCAL's detectFormat on the first bytes of a file: 'pdf' (its header within the first KB),
 * 'png', 'jpeg', or null. Only decides whether the page must read a PDF first; the core
 * decides again from the whole file.
 */
export function detectFormat(bytes) {
  const limit = Math.min(bytes.length - 5, 1023);
  for (let i = 0; i <= limit; i++) {
    if (bytes[i] === 0x25 && bytes[i + 1] === 0x50 && bytes[i + 2] === 0x44 && bytes[i + 3] === 0x46 && bytes[i + 4] === 0x2d) {
      return 'pdf'; // "%PDF-"
    }
  }
  if (startsWith(bytes, [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a])) return 'png';
  if (startsWith(bytes, [0xff, 0xd8, 0xff])) return 'jpeg';
  return null;
}

/** Size to draw an image at so its longer side is at most `max` (never enlarged). */
export function fitImage(width, height, max = MAX_IMAGE_SIDE) {
  const scale = Math.min(1, max / Math.max(width, height));
  return { width: Math.max(1, Math.round(width * scale)), height: Math.max(1, Math.round(height * scale)), scale };
}

/** PNG stays PNG (GIFs too, for transparency); everything else is sent as JPEG, as LOCAL does. */
export function imageOutput(file) {
  const png = file.type === 'image/png' || file.type === 'image/gif';
  const name = file.name || 'pasted image.png';
  return { type: png ? 'image/png' : 'image/jpeg', name: png ? name : `${name.replace(/\.[^.]*$/, '')}.jpg` };
}

/** One page's text from pdf.js `getTextContent()` items, tidied as LOCAL's pdf-worker does. */
export function pageText(items) {
  let text = '';
  for (const item of items ?? []) {
    if (typeof item?.str !== 'string') continue;
    text += item.str;
    if (item.hasEOL) text += '\n';
  }
  return text.replace(/[ \t]+\n/g, '\n').replace(/\n{3,}/g, '\n\n').trim();
}

/**
 * Collects a PDF's pages as LOCAL's pdf-worker does: "--- Page n ---" blocks, at most
 * `maxPages` pages and `maxChars` characters (then `truncated`), and no text at all when
 * there are only page markers (scanned pages).
 */
export class PdfCollector {
  constructor(pages, { maxPages = MAX_PDF_PAGES, maxChars = MAX_TEXT_CHARS } = {}) {
    this.pages = pages;
    this.last = Math.min(pages, maxPages);
    this.maxChars = maxChars;
    this.parts = [];
    this.length = 0;
    this.truncated = false;
    this.full = false;
  }

  /** Adds page `n`'s text; returns false once nothing more fits. */
  add(n, text) {
    if (this.full) return false;
    const block = `--- Page ${n} ---\n${text}\n\n`;
    if (this.length + block.length > this.maxChars) {
      this.parts.push(block.slice(0, Math.max(0, this.maxChars - this.length)));
      this.truncated = true;
      this.full = true;
      return false;
    }
    this.parts.push(block);
    this.length += block.length;
    return true;
  }

  /** `{ text, truncated, pages }`, the shape the core stores. */
  result() {
    const body = this.parts.join('').trim();
    const hasWords = body.replace(/--- Page \d+ ---/g, '').trim().length > 0;
    return { text: hasWords ? body : '', truncated: this.truncated || this.last < this.pages, pages: this.pages };
  }
}

/** What a chip says while its file is being read. */
export function readingText(item) {
  if (item.kind === 'image') return 'Preparing…';
  if (item.kind === 'pdf') {
    const p = item.progress;
    return p?.pages ? `Reading page ${Math.max(1, p.page)} of ${p.pages}…` : 'Reading PDF on this PC…';
  }
  return 'Reading on this PC…';
}

/** 0–100 for a PDF's progress bar, or null when there is nothing to measure yet. */
export function progressPercent(item) {
  const p = item.progress;
  if (!p?.pages) return null;
  return Math.max(0, Math.min(100, Math.round((p.page / p.pages) * 100)));
}

/** The core's attachment ids for a send, in tray order. */
export const attachmentIds = (metas) => (metas ?? []).map((m) => m.id);

/** LOCAL's note when images are attached for a model that cannot see. */
export function visionNote(model) {
  return `${model || 'This model'} can’t see images. It will only be told that an image is attached. `
    + 'Pick a model that lists “Can see images” in Settings → Model.';
}
