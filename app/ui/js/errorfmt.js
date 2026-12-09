// Error wording (S6b; the rules are in docs/HANDOFF.md, "S6b wording rules"). Every message the
// page shows for a failure goes through `plainError`: it keeps the core's plain-English sentence,
// drops what only a developer can read (Rust debug structures, "(os error 5)", stack lines, panic
// text), aliases the owner's folders the way the log does (D19: %USERPROFILE%, %APPDATA%,
// %LOCALAPPDATA%, %TEMP%) and turns a JavaScript fault into one plain sentence with a next step.
// Pure: runs under `node --test`.

/** A fault in the page's own code (a bug), never shown as its raw text. */
export const INTERNAL_ERROR = 'Something went wrong inside Observatory, so that did not finish. '
  + 'Try again. If it keeps happening, the log file has the details (Settings › General › Log folder).';

const JS_FAULTS = new Set(['TypeError', 'ReferenceError', 'SyntaxError', 'RangeError', 'EvalError', 'URIError', 'InternalError']);
const MAX_CHARS = 400;

// Lines that start a stack trace or panic report: they and everything after them are dropped.
const STACK_LINE = /^\s*(?:at\s|stack backtrace|note: run with|\d+:\s+0x[0-9a-f]|thread '[^']*' panicked|Caused by:|Backtrace)/i;

// The user's name may hold spaces when a folder follows it ("C:\Users\Some One\x"); a bare
// profile path at the end of a sentence stops at the first space.
const USER = String.raw`[A-Za-z]:[\\/]Users[\\/](?:[^\\/"'<>|:\r\n]+(?=[\\/])|[^\\/\s"'<>|:]+)`;
const ALIASES = [
  [new RegExp(`${USER}[\\\\/]AppData[\\\\/]Local[\\\\/]Temp`, 'gi'), '%TEMP%'],
  [new RegExp(`${USER}[\\\\/]AppData[\\\\/]Roaming`, 'gi'), '%APPDATA%'],
  [new RegExp(`${USER}[\\\\/]AppData[\\\\/]Local`, 'gi'), '%LOCALAPPDATA%'],
  [new RegExp(USER, 'gi'), '%USERPROFILE%'],
];

/** Folders under the user's profile in their %ALIAS% form (as in the log and "What was sent"). */
export function aliasPaths(text) {
  let out = String(text);
  for (const [re, alias] of ALIASES) out = out.replace(re, alias);
  return out;
}

/** The core's sentence without developer-only parts; '' when nothing readable is left. */
export function cleanErrorText(text) {
  const lines = String(text ?? '').replace(/\r\n?/g, '\n').split('\n');
  const kept = [];
  for (const line of lines) {
    if (STACK_LINE.test(line)) break;
    kept.push(line);
  }
  let s = kept.join(' ');
  s = s.replace(/called `(?:Result|Option)::unwrap\(\)` on an? `?(?:Err|None)`? value:?\s*/g, '');
  // Rust's Debug form of an I/O error: keep only its message.
  s = s.replace(/Os \{ code: \d+, kind: \w+, message: "([^"]*)" \}/g, '$1');
  s = s.replace(/Custom \{ kind: \w+, error: "([^"]*)" \}/g, '$1');
  s = s.replace(/\s*\(os error -?\d+\)/gi, '');
  s = s.replace(/\bpanicked at [^\s,]+:\d+:\d+:?\s*/g, '');
  s = aliasPaths(s);
  s = s.replace(/\s+/g, ' ').trim();
  if (s.length > MAX_CHARS) s = `${s.slice(0, MAX_CHARS - 1).trimEnd()}…`;
  return s;
}

/**
 * A plain-English message for a rejected command or a thrown error. The core rejects with a
 * string, which is kept (cleaned); a fault in the page's code becomes INTERNAL_ERROR.
 */
export function plainError(err, fallback = 'Something went wrong. Try again.') {
  if (err && typeof err === 'object' && JS_FAULTS.has(err.name)) return INTERNAL_ERROR;
  let raw;
  if (typeof err === 'string') raw = err;
  else if (err && typeof err.message === 'string') raw = err.message;
  else if (err == null) raw = '';
  else raw = String(err);
  return cleanErrorText(raw) || fallback;
}

/** "Couldn't <what>. <reason>" with the reason cleaned; the reason is left out when empty. */
export function failedTo(what, err) {
  const reason = err === undefined ? '' : plainError(err, '');
  const head = `Couldn't ${what}.`;
  return reason ? `${head} ${reason}` : head;
}
