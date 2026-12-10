// Reads a PDF's text on this PC with pdf.js (pdfjs-dist 6.5.438, Mozilla, Apache-2.0), vendored
// in app/ui/vendor/pdfjs. Text only: nothing is ever rendered. The rules are LOCAL's
// server/files/pdf-worker.js, and the owner's security conditions (docs/HANDOFF.md, "PDF
// decision") hold here:
// - parsing runs in pdf.js's own Web Worker, which has no Tauri bridge. The page creates that
//   Worker itself and hands it to pdf.js as its port, so pdf.js can never fall back to its
//   "fake worker" (parsing on this page) if the worker fails; the read fails instead;
// - isEvalSupported: false and disableFontFace: true, as LOCAL passes them (6.5.438 no longer
//   has an eval path; the flag is kept so a version change cannot quietly turn it back on);
// - no URL is given to pdf.js except its own files (the worker and the character maps, which
//   CJK text needs); no fonts, no image decoders (no wasm), no rendering worker, no XFA.
// The CSP change is `worker-src 'self'` only.

import { PdfCollector, pageText, PDF_ERRORS, MAX_PDF_PAGES, MAX_TEXT_CHARS, PDF_TIMEOUT_MS } from './attachfmt.js';

const PDFJS_SRC = '/vendor/pdfjs/pdf.min.mjs';
const WORKER_SRC = '/vendor/pdfjs/pdf.worker.min.mjs';
const CMAP_DIR = '/vendor/pdfjs/cmaps/';

let loading = null;
function loadPdfjs() {
  // The preview bundler swaps this import for a stand-in (pdf.js cannot run there).
  loading ??= import(PDFJS_SRC).catch((err) => {
    loading = null;
    throw err;
  });
  return loading;
}

function abortError() {
  const err = new Error('Removed');
  err.name = 'AbortError';
  return err;
}

/**
 * `{ text, truncated, pages }` for the PDF in `bytes` (a Uint8Array, not changed).
 * `onProgress(page, lastPage)` after each page; `signal` stops the read. Rejects with a
 * plain-English Error (PDF_ERRORS), or an AbortError when stopped.
 */
export async function extractPdfText(bytes, {
  onProgress = null, signal = null, maxPages = MAX_PDF_PAGES, maxChars = MAX_TEXT_CHARS, timeoutMs = PDF_TIMEOUT_MS,
} = {}) {
  if (signal?.aborted) throw abortError();
  let pdfjs;
  try {
    pdfjs = await loadPdfjs();
  } catch {
    throw new Error(PDF_ERRORS.start);
  }
  pdfjs.GlobalWorkerOptions.workerSrc = WORKER_SRC;
  const port = new Worker(WORKER_SRC, { type: 'module' });
  const worker = new pdfjs.PDFWorker({ port });
  let task = null;
  let timer = 0;
  let onAbort = null;
  const stopped = new Promise((_, reject) => {
    timer = setTimeout(() => reject(new Error(PDF_ERRORS.timeout)), timeoutMs);
    port.addEventListener('error', () => reject(new Error(PDF_ERRORS.start)));
    onAbort = () => reject(abortError());
    signal?.addEventListener('abort', onAbort, { once: true });
  });

  async function read() {
    task = pdfjs.getDocument({
      data: bytes.slice(), // pdf.js hands its copy to the worker
      worker,
      isEvalSupported: false, // never turn PDF content into code
      disableFontFace: true,
      useSystemFonts: false,
      enableXfa: false,
      stopAtErrors: false,
      verbosity: 0,
      cMapUrl: new URL(CMAP_DIR, location.href).href,
      cMapPacked: true,
      useWorkerFetch: true, // the worker fetches the maps itself; this page's CSP allows no fetch
      useWasm: false, // wasm only decodes images, which text extraction never needs
      isOffscreenCanvasSupported: false,
      isImageDecoderSupported: false,
      disableWorkerRendering: true,
      disableAutoFetch: true,
      disableStream: true,
    });
    let doc;
    try {
      doc = await task.promise;
    } catch (err) {
      throw new Error(err?.name === 'PasswordException' ? PDF_ERRORS.password : PDF_ERRORS.damaged);
    }
    const pages = new PdfCollector(doc.numPages, { maxPages, maxChars });
    onProgress?.(0, pages.last);
    for (let n = 1; n <= pages.last; n++) {
      if (signal?.aborted) throw abortError();
      const page = await doc.getPage(n);
      const content = await page.getTextContent();
      page.cleanup();
      const more = pages.add(n, pageText(content.items));
      onProgress?.(n, pages.last);
      if (!more) break;
    }
    return pages.result();
  }

  try {
    return await Promise.race([read(), stopped]);
  } catch (err) {
    if (err?.name === 'AbortError' || Object.values(PDF_ERRORS).includes(err?.message)) throw err;
    throw new Error(PDF_ERRORS.unreadable);
  } finally {
    clearTimeout(timer);
    signal?.removeEventListener('abort', onAbort);
    task?.destroy().catch(() => {});
    worker.destroy();
    port.terminate();
  }
}
