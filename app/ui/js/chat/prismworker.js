// S11: cuts code into tokens with Prism (vendored in app/ui/vendor/prism), away from the page.
// chat/richtext.js starts it, sends one block at a time ({ text, lang }) and stops it when a
// block takes too long. Once Prism is loaded it says { ready: true }; then it answers each
// block with Prism's token stream ({ tokens }: strings and plain { type, content, alias }
// objects) or { tokens: null }; it never makes HTML. A classic worker
// (importScripts), because Prism's files are classic scripts; like pdf.js's worker it runs under
// the core's worker policy (worker_csp.rs): no network, no eval, no further workers. The file
// list is codefmt.PRISM_FILES (tests/richtext.test.js keeps the two the same).

/* global importScripts, Prism */
// Read by Prism's core as it starts: never highlight anything by itself, and leave this
// worker's messages to the handler below.
self.Prism = { manual: true, disableWorkerMessageHandler: true };
const PRISM_FILES = [
  'core', 'markup', 'css', 'clike', 'javascript', 'typescript', 'json', 'bash', 'powershell',
  'python', 'rust', 'c', 'cpp', 'csharp', 'java', 'go', 'sql', 'yaml', 'toml', 'markdown',
  'diff', 'ini', 'lua', 'markup-templating', 'php', 'ruby',
];
importScripts(...PRISM_FILES.map((f) => `/vendor/prism/prism-${f}.min.js`));
// Ready: the page starts each block's time limit from here, not from the cold start.
self.postMessage({ ready: true });

self.onmessage = (e) => {
  const { text, lang } = e.data ?? {};
  let tokens = null;
  try {
    const grammar = typeof text === 'string' && Object.hasOwn(Prism.languages, lang) ? Prism.languages[lang] : null;
    if (grammar) tokens = Prism.tokenize(text, grammar);
  } catch {
    tokens = null;
  }
  self.postMessage({ tokens });
};
