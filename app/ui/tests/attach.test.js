// Run: node --test "app/ui/tests/*.test.js"  (Node built-ins only)
// Attachments' DOM-free parts: LOCAL's descriptions and limits, format sniffing, image sizing,
// and the PDF text rules of LOCAL's pdf-worker.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import {
  fmtSize, describe, isBig, detectFormat, fitImage, imageOutput, pageText, PdfCollector, readingText,
  progressPercent, attachmentIds, visionNote, approxTokens, MAX_TEXT_CHARS, PDF_ERRORS,
} from '../js/chat/attachfmt.js';

const bytes = (s) => Uint8Array.from(s, (c) => c.charCodeAt(0));

test('sizes and descriptions read as in LOCAL', () => {
  assert.equal(fmtSize(512), '512 bytes');
  assert.equal(fmtSize(14 * 1024 + 100), '14 KiB');
  assert.equal(fmtSize(2621440), '2.5 MiB');
  assert.equal(describe({ kind: 'image', width: 800, height: 600 }), 'Image · 800×600');
  assert.equal(describe({ kind: 'image', width: null }), 'Image');
  assert.equal(describe({ kind: 'pdf', pages: 1, chars: 4000 }), 'PDF · 1 page · ≈1,000 tokens');
  assert.equal(describe({ kind: 'pdf', pages: 24, chars: 30001, truncated: true }), 'PDF · 24 pages · ≈7,501 tokens · first part only');
  assert.equal(describe({ kind: 'text', chars: 13 }), 'Text · ≈4 tokens');
  assert.equal(describe(null), '');
  assert.equal(approxTokens(undefined), 0);
  assert.ok(isBig({ kind: 'text', chars: 20004 }));
  assert.ok(!isBig({ kind: 'text', chars: 20000 }));
  assert.ok(!isBig({ kind: 'image', chars: 1e9 }));
});

test('format is sniffed from the bytes, with the PDF header allowed in the first KB', () => {
  assert.equal(detectFormat(bytes('%PDF-1.7')), 'pdf');
  assert.equal(detectFormat(bytes(`${' '.repeat(1023)}%PDF-1.4`)), 'pdf');
  assert.equal(detectFormat(bytes(`${' '.repeat(1024)}%PDF-1.4`)), null);
  assert.equal(detectFormat(new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0])), 'png');
  assert.equal(detectFormat(new Uint8Array([0xff, 0xd8, 0xff, 0xe0])), 'jpeg');
  assert.equal(detectFormat(bytes('%PDF')), null);
  assert.equal(detectFormat(bytes('hello')), null);
  assert.equal(detectFormat(new Uint8Array()), null);
});

test('images shrink to 1600 px on the longer side and keep PNG only for PNG and GIF', () => {
  assert.deepEqual(fitImage(3200, 1800), { width: 1600, height: 900, scale: 0.5 });
  assert.deepEqual(fitImage(800, 600), { width: 800, height: 600, scale: 1 });
  assert.equal(fitImage(10000, 1).height, 1, 'never zero');
  assert.deepEqual(imageOutput({ type: 'image/png', name: 'a.png' }), { type: 'image/png', name: 'a.png' });
  assert.deepEqual(imageOutput({ type: 'image/gif', name: 'anim.gif' }), { type: 'image/png', name: 'anim.gif' });
  assert.deepEqual(imageOutput({ type: 'image/webp', name: 'photo.final.webp' }), { type: 'image/jpeg', name: 'photo.final.jpg' });
  assert.deepEqual(imageOutput({ type: 'image/png', name: '' }), { type: 'image/png', name: 'pasted image.png' });
});

test('page text follows LOCAL: items joined, line ends kept, blank runs folded', () => {
  const items = [
    { str: 'Title  ', hasEOL: true }, { str: '', hasEOL: true }, { str: '', hasEOL: true }, { str: '', hasEOL: true },
    { str: 'Body ', hasEOL: false }, { str: 'text', hasEOL: true }, { notText: 1 },
  ];
  assert.equal(pageText(items), 'Title\n\nBody text');
  assert.equal(pageText([]), '');
  assert.equal(pageText(undefined), '');
});

test('PDF pages are collected with markers, page and character limits', () => {
  const c = new PdfCollector(3);
  assert.equal(c.last, 3);
  c.add(1, 'One');
  c.add(2, '');
  c.add(3, 'Three');
  assert.deepEqual(c.result(), { text: '--- Page 1 ---\nOne\n\n--- Page 2 ---\n\n\n--- Page 3 ---\nThree', truncated: false, pages: 3 });

  const scanned = new PdfCollector(2);
  scanned.add(1, '');
  scanned.add(2, '');
  assert.deepEqual(scanned.result(), { text: '', truncated: false, pages: 2 }, 'only markers: nothing to read');

  const many = new PdfCollector(900);
  assert.equal(many.last, 500, 'LOCAL reads at most 500 pages');
  many.add(1, 'x');
  assert.equal(many.result().truncated, true);

  const long = new PdfCollector(5, { maxChars: 40 });
  assert.equal(long.add(1, 'a'.repeat(10)), true); // 15 + 10 + 2 = 27 chars
  assert.equal(long.add(2, 'b'.repeat(10)), false);
  assert.equal(long.add(3, 'c'), false, 'nothing after the limit');
  const r = long.result();
  assert.equal(r.truncated, true);
  assert.equal(r.text.length <= 40, true);
  assert.ok(r.text.startsWith('--- Page 1 ---\naaaaaaaaaa\n\n--- Page 2'));
  assert.equal(MAX_TEXT_CHARS, 200000);
});

test('chip states: reading text, PDF progress, ids and the vision note', () => {
  assert.equal(readingText({ kind: 'image' }), 'Preparing…');
  assert.equal(readingText({ kind: 'file' }), 'Reading on this PC…');
  assert.equal(readingText({ kind: 'pdf' }), 'Reading PDF on this PC…');
  assert.equal(readingText({ kind: 'pdf', progress: { page: 9, pages: 24 } }), 'Reading page 9 of 24…');
  assert.equal(progressPercent({ progress: { page: 9, pages: 24 } }), 38);
  assert.equal(progressPercent({ progress: { page: 0, pages: 0 } }), null);
  assert.equal(progressPercent({}), null);
  assert.deepEqual(attachmentIds([{ id: 'a' }, { id: 'b' }]), ['a', 'b']);
  assert.deepEqual(attachmentIds(null), []);
  assert.match(visionNote('qwen3:8b'), /^qwen3:8b can’t see images\./);
  assert.ok(Object.values(PDF_ERRORS).every((t) => t.endsWith('.')));
});

test('pdf.js is used only as the security conditions allow', () => {
  const src = readFileSync(fileURLToPath(new URL('../js/chat/pdftext.js', import.meta.url)), 'utf8');
  for (const need of ['isEvalSupported: false', 'disableFontFace: true', 'useWasm: false', 'enableXfa: false',
    'disableWorkerRendering: true', "new Worker(WORKER_SRC, { type: 'module' })", 'new pdfjs.PDFWorker({ port })']) {
    assert.ok(src.includes(need), `pdftext.js lacks ${need}`);
  }
  assert.ok(!/\.render\(|getOperatorList|standardFontDataUrl/.test(src), 'text only: no rendering, no font data');
  const conf = JSON.parse(readFileSync(fileURLToPath(new URL('../../src-tauri/tauri.conf.json', import.meta.url)), 'utf8'));
  const csp = conf.app.security.csp;
  assert.ok(csp.includes("worker-src 'self'"));
  assert.ok(!/unsafe-eval|wasm-unsafe-eval|blob:/.test(csp), 'no eval, no blob: in the CSP');
});

// ---- picture size before decoding (review 07 G2) ----------------------------------------------

test('picture headers: the page reads the size before decoding and refuses what Rust refuses', async () => {
  const { imageHeaderSize, imageRefusal, IMAGE_TOO_LARGE, IMAGE_UNREADABLE, errorShort } = await import('../js/chat/attachfmt.js');
  // The same fixture is checked by the Rust rule in app/src-tauri/src/uploads/tests.rs.
  const fixture = JSON.parse(readFileSync(new URL('./fixtures/image-headers.json', import.meta.url), 'utf8'));
  assert.ok(fixture.cases.length >= 20);
  for (const c of fixture.cases) {
    const bytes = Uint8Array.from(Buffer.from(c.hex, 'hex'));
    const refusal = imageRefusal(bytes);
    const info = imageHeaderSize(bytes);
    if (c.expect === 'ok' || c.expect === 'page_ok') {
      assert.equal(refusal, null, c.name);
      assert.deepEqual([info.width, info.height], [c.width, c.height], c.name);
    } else if (c.expect === 'too_large') assert.equal(refusal, IMAGE_TOO_LARGE, c.name);
    else if (c.expect === 'unreadable') assert.equal(refusal, IMAGE_UNREADABLE, c.name);
    else assert.match(refusal, /can’t be opened here/, c.name);
  }
  assert.equal(errorShort('a.png', IMAGE_TOO_LARGE), 'Picture too large');
  assert.equal(errorShort('a.png', IMAGE_UNREADABLE), 'Can’t check this picture');
});

test('nothing decodes a picture before its header is checked', () => {
  const src = readFileSync(fileURLToPath(new URL('../js/chat/attachments.js', import.meta.url)), 'utf8');
  const decodes = [...src.matchAll(/createImageBitmap\(/g)].map((m) => m.index);
  assert.equal(decodes.length, 2, 'two decodes: a dropped file and a stored thumbnail');
  for (const at of decodes) {
    const before = src.slice(Math.max(0, at - 400), at);
    assert.match(before, /const refusal = imageRefusal\(/, 'checked just before decoding');
    assert.match(before, /if \(refusal\) throw new Error\(refusal\);/);
  }
});
