// S9: which system Observatory runs on, as the core says in its first answer
// (`startup_status.platform`: 'windows', 'linux' or 'macos'). Pages use it only for wording and
// for hiding what a system doesn't have; every rule is still enforced by the core. Until the
// core has answered (and in the preview) it is Windows, as before S9.

const KNOWN = new Set(['windows', 'linux', 'macos']);
let current = 'windows';

/** Sets the system from the core's answer; anything unknown is ignored. */
export function setPlatform(value) {
  if (KNOWN.has(value)) current = value;
}

// What commands can reach on this PC (`startup_status.commandAccess`, from the core's own check).
// Until the core has answered, that nothing is limited.
const OPEN = {
  text: 'Programs can access files and the network with your account’s permissions.',
  changesLimited: false,
  networkBlocked: false,
  canEmpty: false,
  services: false,
};
let access = OPEN;

/** Sets it from the core's answer; anything incomplete is ignored. */
export function setCommandAccess(value) {
  access = typeof value?.text === 'string' && value.text ? value : OPEN;
}

export function commandAccess() {
  return access;
}

/** 'windows', 'linux' or 'macos'. */
export function platform() {
  return current;
}

/** Whether this is Linux. */
export function isLinux() {
  return current === 'linux';
}
