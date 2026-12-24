// What the system itself limited while a command ran, in plain words, from the record's
// `command.sandbox` (written by `dev/commands/sandbox.rs`; the shape is in the contract doc).
// Pure text, so it can be tested without a page.

const list = (value) => (Array.isArray(value) ? value.filter((x) => typeof x === 'string') : []);

/** What an older Linux couldn't stop (`gaps`), and what the limits broke (`alsoBlocked`). */
const GAPS = {
  emptyFiles: 'empty files elsewhere (this Linux version can’t stop that)',
  devices: 'send commands to devices it can open for reading',
  processes: 'send signals to your other programs',
  services: 'ask another program that is already running, such as Docker or your desktop’s service manager, to change files or use the network for it',
};
const BLOCKED = {
  localServers: 'Servers on this PC, so tests that start or use one fail',
  namespaces: 'Making a container or sandbox of its own, so a browser that a test starts may refuse to run',
  services: 'Local connections between programs, its own helpers included. Programs report this as “Operation not permitted”. It is always so for Observatory’s own Git checks; for other commands it is a setting under Settings › Developer › Command limits',
  moves: 'Moving files from one folder to another (this Linux version refuses every such move)',
};
/** What the file limits break most often, for the details of a command that had folders. */
const BREAKS = [
  'Build folders outside the workspace, such as a shared Cargo target folder',
  'Commits in a linked Git worktree whose main repository is outside the workspace',
  'Programs that use the graphics card, make a terminal of their own or always write to /tmp',
  'Gradle, which writes to its folder in your home folder',
  '.NET builds of several projects, which wait until the time limit unless they run with -m:1',
  'Adding a folder to the workspace lets commands change files there',
];
/** The record has names for Observatory's own folders and the project, not their paths. */
const PROJECT = { '.': 'The project folder' };
const OWN = {
  temp: 'A temporary folder of its own, removed when it ended',
  cache: 'A cache folder kept for commands in this workspace',
};
const named = (value, names) => list(value).map((name) => (Object.hasOwn(names, name) ? names[name] : name));
const NETWORK = {
  kernel: 'Blocked by the system',
  settings: 'Not blocked by the system. Settings point programs away from it, but a program can ignore them',
};

/** The one line everyone sees, or null when the record doesn't say (older records). */
export function sandboxLine(sandbox) {
  if (typeof sandbox?.writesLimited !== 'boolean') return null;
  if (!sandbox.writesLimited) {
    const what = sandbox.network === 'kernel' ? 'Its file changes weren’t limited by the system' : 'Not limited by the system';
    return `${what}: ${sandbox.reason || 'the reason was not recorded.'}`;
  }
  const folders = list(sandbox.writable);
  const gaps = list(sandbox.gaps);
  const all = !gaps.includes('emptyFiles');
  const except = gaps.includes('services')
    ? ', unless it asked another running program to make them' : '';
  // There always are some: permissions and dates, and the memory every program shares.
  const more = ' The details list the exceptions.';
  if (!folders.length) {
    return `The system stopped it from making ${all ? '' : 'most '}changes to files${except}.${more}`;
  }
  const where = folders.length === 1 ? 'the project folder' : 'your workspace folders';
  return `The system kept ${all ? 'its' : 'most of its'} changes inside ${where}${except}.${more}`;
}

/** The details behind [sandboxLine]: `[label, [lines], isPath]`. */
export function sandboxFacts(sandbox) {
  if (typeof sandbox?.writesLimited !== 'boolean') return [];
  const rows = [];
  const add = (label, lines, path = false) => { if (lines.length) rows.push([label, lines, path]); };
  const limited = sandbox.writesLimited;
  if (limited) {
    add('Could change files in', named(sandbox.writable, PROJECT));
    add('Its own temporary files and caches', named(sandbox.ownFolders, OWN));
    add('Memory shared with every program', list(sandbox.sharedFolders), true);
    add('Folders left out', (Array.isArray(sandbox.skipped) ? sandbox.skipped : [])
      .filter((s) => typeof s?.folder === 'string')
      .map((s) => (s.reason ? `${s.folder}: ${s.reason}` : s.folder)));
  } else {
    add('Could change files in', ['Any folder your account can']);
  }
  add('Could read', [sandbox.readsLimited === true ? 'Only some files' : 'Any file your account can']);
  const network = NETWORK[sandbox.network] ?? 'Not recorded';
  add('Network', [sandbox.network === 'kernel' && list(sandbox.gaps).includes('services')
    ? `${network}, unless it asked another running program to connect for it` : network]);
  add('Also blocked', list(sandbox.alsoBlocked).map((name) => BLOCKED[name] ?? name));
  if (limited) {
    add('Could still', [
      ...list(sandbox.gaps).map((name) => GAPS[name] ?? name),
      'change the permissions and dates of your other files',
    ]);
  }
  if (limited && list(sandbox.writable).length) add('Often stopped by this', BREAKS);
  add('Settings changed', list(sandbox.redirected), true);
  add('How', [sandbox.mechanism || 'Nothing in the system limited it']);
  return rows;
}
