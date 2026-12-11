// What the Game mode notice (and its line on the Monitor) says, with the program that started
// it. Pure: runs under `node --test`.

const DETAIL = {
  active: 'Chat work pauses between steps and resumes automatically.',
  unloaded: 'Local models were unloaded. Paused work resumes automatically.',
  unload_failed: 'Some local models could not be unloaded. Paused work resumes automatically.',
};
const IDLE = {
  ready: 'Game mode is ready.',
  off: 'Game mode is off.',
  unavailable: 'Game mode detection is not available on this system.',
};

/** "game.exe is full screen", or '' when the program isn't known. */
export function gameTriggerText(trigger) {
  const program = trigger?.program;
  if (typeof program !== 'string' || !program) return '';
  return trigger.reason === 'graphics' ? `${program} is using the graphics card heavily` : `${program} is full screen`;
}

/** `{ active, detail }` for a `game-mode` status and its trigger, or null for an unknown one. */
export function gameModeView(status, trigger = null) {
  const why = gameTriggerText(trigger);
  if (DETAIL[status]) {
    return { active: true, detail: `Game mode is active${why ? ` because ${why}` : ''}. ${DETAIL[status]}` };
  }
  if (!IDLE[status]) return null;
  const program = status === 'ready' && why ? trigger.program : '';
  return { active: false, detail: `${IDLE[status]}${program ? ` It was last started by ${program}.` : ''}` };
}
