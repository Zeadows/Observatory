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
// Case-sensitive, and a frame must have a frame's shape ("at name (file:line)", "at file:line"
// or "at name (native)"), so a sentence such as "At least one folder is needed." is kept.
const FRAME = String.raw`at\s+(?:\S.*?\s\([^()]*:\d+(?::\d+)?\)|[^\s()]+:\d+(?::\d+)?|\S.*?\s\((?:native|<anonymous>|index \d+)\))\s*$`;
const STACK_LINE = new RegExp(String.raw`^\s*(?:${FRAME}|stack backtrace:|note: run with .RUST_BACKTRACE|\d+:\s+0x[0-9a-fA-F]|thread '[^']*' panicked|Caused by:|Backtrace:)`);

// The whole text of messages cut at MAX_CHARS, newest last, for "Show details" (errorDetails).
const CUT = new Map();
const CUT_KEEP = 20;

// The user's name may hold spaces when a folder follows it ("C:\Users\Some One\x"); a bare
// profile path at the end of a sentence stops at the first space.
const USER = String.raw`[A-Za-z]:[\\/]Users[\\/](?:[^\\/"'<>|:\r\n]+(?=[\\/])|[^\\/\s"'<>|:]+)`;
const ALIASES = [
  [new RegExp(`${USER}[\\\\/]AppData[\\\\/]Local[\\\\/]Temp`, 'gi'), '%TEMP%'],
  [new RegExp(`${USER}[\\\\/]AppData[\\\\/]Roaming`, 'gi'), '%APPDATA%'],
  [new RegExp(`${USER}[\\\\/]AppData[\\\\/]Local`, 'gi'), '%LOCALAPPDATA%'],
  [new RegExp(USER, 'gi'), '%USERPROFILE%'],
];

// S9, Linux: a home folder (/home/<name>, or /root) becomes ~, as in the log. It must start a
// path (start of text, after a space, quote, bracket, = or :) and end at a / or the path's end.
const LINUX_HOME = /(^|[\s"'`(<[=:,;])\/(?:home\/[^/\s"'`<>|:;,()[\]]+|root)(?=$|[/\s"'`<>|:;,.)\]])/g;

/** Folders under the user's profile in their %ALIAS% form (as in the log and "What was sent"),
 * and on Linux the home folder as ~. */
export function aliasPaths(text) {
  // Windows' long-path prefix (\\?\C:\…) goes first, so the folder underneath is recognised.
  let out = String(text).replace(/\\\\\?\\(?=[A-Za-z]:[\\/])/g, '');
  for (const [re, alias] of ALIASES) out = out.replace(re, alias);
  return out.replace(LINUX_HOME, '$1~');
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
  if (s.length > MAX_CHARS) {
    const short = `${s.slice(0, MAX_CHARS - 1).trimEnd()}…`;
    CUT.delete(short);
    CUT.set(short, s);
    if (CUT.size > CUT_KEEP) CUT.delete(CUT.keys().next().value);
    s = short;
  }
  return s;
}

/**
 * When `message` holds an error text that was cut at MAX_CHARS (alone or inside a longer
 * sentence), the message with the whole cleaned text in its place, for a "Show details"
 * disclosure (js/errorview.js); otherwise null.
 */
export function errorDetails(message) {
  const m = String(message ?? '');
  if (!m.includes('…')) return null;
  for (const [short, full] of [...CUT].reverse()) {
    if (m.includes(short)) return m.replace(short, () => full);
  }
  return null;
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
