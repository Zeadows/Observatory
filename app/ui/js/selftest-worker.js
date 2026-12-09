// Chat self-test only (review 03 F5): a probe worker. js/selftest-preview.js starts it as a
// module worker in the chat self-test; nothing else does. The core serves it, like pdf.js's
// worker, with the strict worker policy (app/src-tauri/src/worker_csp.rs), so what this probe
// cannot do, code running inside pdf.js's worker cannot do either. It reports what it tried;
// the core checks the report and that the canary port saw no connection.

self.onmessage = async ({ data }) => {
  const r = {};
  try {
    // eslint-disable-next-line no-eval
    r.eval = String((0, eval)('1 + 1'));
  } catch {
    r.eval = 'blocked';
  }
  try {
    r.function = String(new Function('return 2')());
  } catch {
    r.function = 'blocked';
  }
  const attempt = async (url) => {
    try {
      await fetch(url);
      return 'reached';
    } catch {
      return 'blocked';
    }
  };
  r.fetch_canary = await attempt(`${data.canary}/worker-fetch`);
  r.fetch_ipc = await attempt('http://ipc.localhost/selftest_mode');
  // The app's own files stay reachable: pdf.js fetches its CMaps this way.
  r.fetch_self = await attempt(new URL('/vendor/pdfjs/cmaps/UniGB-UCS2-H.bcmap', self.location.href).href);
  try {
    const ws = new WebSocket(`${data.canary.replace(/^http/, 'ws')}/worker-ws`);
    ws.close();
    r.websocket = 'created'; // the canary counts any connection it makes
  } catch {
    r.websocket = 'blocked';
  }
  try {
    new Worker('/js/selftest-worker.js', { type: 'module' }).terminate();
    r.nested_worker = 'created';
  } catch {
    r.nested_worker = 'blocked';
  }
  self.postMessage(r);
};
