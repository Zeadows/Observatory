// S8b: updates in plain words. Pure: no page, no core, so the node tests run it. What a check
// sends is confirmed from tauri-plugin-updater 2.10.1's own code (docs/HANDOFF.md, S8b): one
// request for one small file, with a program name and nothing about you or your chats.

/** The choices in Settings › General › Updates and in the setup, default first. */
export const UPDATE_MODES = Object.freeze([
  ['ask', 'Check and ask'],
  ['download', 'Check, download and ask to restart'],
  ['off', 'Off'],
]);

export const DEFAULT_UPDATE_MODE = 'ask';

const MODE_IDS = UPDATE_MODES.map(([id]) => id);

/** The label of a mode ("Check and ask"). */
export function modeLabel(mode) {
  return (UPDATE_MODES.find(([id]) => id === mode) ?? UPDATE_MODES[0])[1];
}

/** The saved choices, with the defaults for anything missing or unknown. */
export function updatesOf(settings) {
  const u = settings?.updates;
  return {
    mode: MODE_IDS.includes(u?.mode) ? u.mode : DEFAULT_UPDATE_MODE,
    disclosed: u?.disclosed === true,
  };
}

/** What each mode does, in one sentence. */
export const MODE_HELP = Object.freeze({
  ask: 'A few seconds after Observatory opens, it checks github.com once. If there is a newer version, it shows what changed and asks before downloading anything.',
  download: 'A few seconds after Observatory opens, it checks github.com once and downloads a newer version by itself, then shows what changed and asks before restarting.',
  off: 'Observatory never contacts github.com by itself. “Check for updates now” still checks once when you press it.',
});

/**
 * S9: whether this status comes from a system where Observatory only says a version exists
 * (Linux: the core's `canInstall` is false) and the owner downloads it from the releases page.
 */
export function notifyOnly(status) {
  return status?.canInstall === false;
}

/** S9: what the modes mean on Linux, where nothing is downloaded. */
export const LINUX_MODE_NOTE = 'On Linux, Observatory only tells you a new version exists (“Check, download and ask to restart” checks the same way). You download the new package from the releases page yourself.';

/**
 * What a check contacts and sends, for the setup and Settings. `host` comes from the core
 * (updates::HOST), so the words follow the code. `notify` (S9, Linux): nothing is downloaded.
 */
export function disclosureText(host = 'github.com', { notify = false } = {}) {
  return [
    `A check asks ${host} for one small file (latest.json) from Observatory’s releases page; GitHub may pass the request on to its download server (githubusercontent.com).`,
    'The request carries only what every web request does (your IP address) and the program name “tauri-plugin-updater”. It doesn’t send your chats, settings, files, an ID, or even which version you have.',
    notify
      ? 'On Linux nothing is downloaded or installed by Observatory: when there is a newer version, it opens the releases page in your browser so you can download it yourself.'
      : 'A download comes from the same place. Before it is installed, Observatory checks its signature against the key built into this app and refuses anything else.',
  ];
}

/** The help line in the setup's Preferences step, under the choice. */
export function setupUpdateHelp(host = 'github.com') {
  return `Default: Check and ask. ${disclosureText(host).slice(0, 2).join(' ')}`;
}

/** "1.2 MB of 9.8 MB" or "1.2 MB" (no total known). */
export function bytesText(received, total) {
  const mb = (n) => `${(Math.max(0, Number(n) || 0) / 1e6).toFixed(1)} MB`;
  return Number(total) > 0 ? `${mb(received)} of ${mb(total)}` : mb(received);
}

/** 0–100, or null when the total isn't known. */
export function percent(received, total) {
  const t = Number(total);
  if (!(t > 0)) return null;
  return Math.max(0, Math.min(100, Math.floor((Number(received) || 0) * 100 / t)));
}

/** "9 December 2026", or '' when missing or unreadable. */
export function releaseDate(iso) {
  if (typeof iso !== 'string' || !iso) return '';
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return '';
  return d.toLocaleDateString('en-GB', { day: 'numeric', month: 'long', year: 'numeric' });
}

/** The longest release notes shown (a very long text is cut, and says so). */
export const NOTES_MAX = 20_000;

/** The notes as shown: trimmed, cut at NOTES_MAX, never empty. */
export function notesText(notes) {
  const t = typeof notes === 'string' ? notes.trim() : '';
  if (!t) return 'This release has no notes.';
  return t.length > NOTES_MAX ? `${t.slice(0, NOTES_MAX)}\n\n… (cut short; the full notes are on the release page)` : t;
}

/** "Observatory 0.2.0 (published 9 December 2026)". */
export function releaseTitle(release) {
  if (!release?.version) return 'A new version of Observatory';
  const date = releaseDate(release.date);
  return date ? `Observatory ${release.version} (published ${date})` : `Observatory ${release.version}`;
}

/**
 * The status line for Settings, in plain words.
 */
export function statusLine(status) {
  const s = status ?? {};
  const v = s.release?.version;
  switch (s.state) {
    case 'checking': return 'Checking for updates…';
    case 'none':
      if (notifyOnly(s)) return `No newer version for Linux was found${s.current ? ` (you have ${s.current})` : ''}. New versions are also listed on the releases page.`;
      return s.current ? `You have the newest version (${s.current}).` : 'You have the newest version.';
    case 'available':
      if (notifyOnly(s)) return `Observatory ${v} is available. You have ${s.current}. Download it from the releases page.`;
      return `Observatory ${v} is available. You have ${s.current}.`;
    case 'downloading': return `Downloading Observatory ${v}: ${bytesText(s.received, s.total)}.`;
    case 'ready': return `Observatory ${v} is downloaded and ready. Restart to update; your chats and settings are kept.`;
    case 'installing': return `Closing Observatory to install ${v}…`;
    case 'failed': return s.reason ?? 'The last update step failed.';
    default:
      if (s.mode === 'off') return 'Updates are off: Observatory doesn’t check by itself.';
      if (!s.disclosed) return 'Not checked yet: Observatory checks only after it has told you what a check sends.';
      return 'Not checked yet in this session.';
  }
}

/** When the last check finished ("Last checked at 14:05."), or ''. */
export function checkedLine(status) {
  if (!status?.checkedAt) return '';
  const d = new Date(status.checkedAt);
  if (Number.isNaN(d.getTime())) return '';
  return `Last checked at ${d.toLocaleTimeString('en-GB', { hour: '2-digit', minute: '2-digit' })}.`;
}

/**
 * The buttons a status offers, in order. `check` (Check for updates now), `notes` (What’s
 * new), `download`, `cancel`, `install` (Restart and update), `releases` (S9, Linux: open the
 * releases page; Linux never offers download or install).
 */
export function updateActions(status) {
  if (notifyOnly(status)) {
    switch (status.state) {
      case 'checking': return [];
      case 'available': return ['notes', 'releases'];
      default: return ['check', 'releases'];
    }
  }
  switch (status?.state) {
    case 'checking': case 'installing': return [];
    case 'available': return ['notes', 'download'];
    case 'downloading': return ['cancel'];
    case 'ready': return ['notes', 'install'];
    // A failed download or install keeps the release it was for: try again from there.
    case 'failed': return status.release?.version ? ['check', 'notes', 'download'] : ['check'];
    default: return ['check'];
  }
}

/** Whether the top-of-window notice offers this status (a release to download or install). */
export function noticeFor(status) {
  const v = status?.release?.version;
  if (!v) return null;
  if (status.state === 'available' && notifyOnly(status)) return { text: `Observatory ${v} is available. Download it from the releases page.`, action: 'notes', label: 'What’s new…' };
  if (status.state === 'available') return { text: `Observatory ${v} is available.`, action: 'notes', label: 'What’s new…' };
  if (status.state === 'ready') return { text: `Observatory ${v} is downloaded. Restart to update; your chats and settings are kept.`, action: 'notes', label: 'What’s new and restart…' };
  if (status.state === 'failed') return { text: `Observatory ${v} wasn’t updated. ${status.reason ?? ''}`.trim(), action: 'notes', label: 'Details…' };
  if (status.state === 'downloading') return { text: `Downloading Observatory ${v}: ${bytesText(status.received, status.total)}.`, action: null, label: null };
  return null;
}

/** Whether the one-time "what a check sends" notice is due (not while the setup tells it). */
export function disclosureDue(settings, { setupOpen = false } = {}) {
  if (!settings || setupOpen) return false;
  const u = updatesOf(settings);
  return u.mode !== 'off' && !u.disclosed;
}
