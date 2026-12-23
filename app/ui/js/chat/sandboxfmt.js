// What the system itself limited while a command ran, in plain words, from the record's
// `command.sandbox` (written by `dev/commands/sandbox.rs`; the shape is in the contract doc).
// Pure text, so it can be tested without a page.

const list = (value) => (Array.isArray(value) ? value.filter((x) => typeof x === 'string') : []);

/** What an older Linux couldn't stop (`gaps`), and what the limits broke (`alsoBlocked`). */
const GAPS = {
  emptyFiles: 'empty files elsewhere (this Linux version can’t stop that)',
  devices: 'send commands to devices it can open for reading',
  processes: 'send signals to your other programs',
  services: 'ask another program that is already running, such as Docker or your desktop’s service manager, to do something for it',
};
const BLOCKED = {
  localServers: 'Servers on this PC, so tests that start or use one fail',
  moves: 'Moving files from one folder to another (this Linux version refuses every such move)',
};
const NETWORK = {
  kernel: 'Blocked by the system',
  settings: 'Not blocked by the system. Settings point programs away from it, but a program can ignore them',
};

/** The one line everyone sees, or null when the record doesn't say (older records). */
export function sandboxLine(sandbox) {
  if (typeof sandbox?.writesLimited !== 'boolean') return null;
  if (!sandbox.writesLimited) {
    return `Not limited by the system: ${sandbox.reason || 'the reason was not recorded.'}`;
  }
  const folders = list(sandbox.writable);
  if (!folders.length) return 'The system stopped it from changing any files.';
  const where = folders.length === 1 ? 'the project folder' : 'your workspace folders';
  return list(sandbox.gaps).includes('emptyFiles')
    ? `The system kept most of its changes inside ${where}. See the details for what it can’t stop.`
    : `The system kept its changes inside ${where}.`;
}

/** The details behind [sandboxLine]: `[label, [lines], isPath]`. */
export function sandboxFacts(sandbox) {
  if (typeof sandbox?.writesLimited !== 'boolean') return [];
  const rows = [];
  const add = (label, lines, path = false) => { if (lines.length) rows.push([label, lines, path]); };
  const limited = sandbox.writesLimited;
  if (limited) {
    add('Could change files in', list(sandbox.writable), true);
    add('Its own temporary files and caches', list(sandbox.ownFolders), true);
    add('Folders left out', (Array.isArray(sandbox.skipped) ? sandbox.skipped : [])
      .filter((s) => typeof s?.folder === 'string')
      .map((s) => (s.reason ? `${s.folder}: ${s.reason}` : s.folder)));
  } else {
    add('Could change files in', ['Any folder your account can']);
  }
  add('Could read', [sandbox.readsLimited === true ? 'Only some files' : 'Any file your account can']);
  add('Network', [NETWORK[sandbox.network] ?? 'Not recorded']);
  add('Also blocked', list(sandbox.alsoBlocked).map((name) => BLOCKED[name] ?? name));
  if (limited) {
    add('Could still', [
      ...list(sandbox.gaps).map((name) => GAPS[name] ?? name),
      'change the permissions and dates of your other files',
    ]);
  }
  add('Settings changed', list(sandbox.redirected), true);
  add('How', [sandbox.mechanism || 'Nothing in the system limited it']);
  return rows;
}
