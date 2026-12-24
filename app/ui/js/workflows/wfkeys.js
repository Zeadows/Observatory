// The workflow editor's keyboard: one table for what a key does on the canvas and for the list of
// shortcuts. Pure: no DOM.

/** [command, keys, what it does, group] */
export const WF_KEYS = [
  ['add', ['A', 'Insert'], 'Add a box', 'Boxes'],
  ['edit', ['Enter'], 'Edit the selected box’s settings', 'Boxes'],
  ['rename', ['F2'], 'Rename the selected box or group', 'Boxes'],
  ['duplicate', ['Ctrl+D'], 'Duplicate', 'Boxes'],
  ['copy', ['Ctrl+C'], 'Copy', 'Boxes'],
  ['cut', ['Ctrl+X'], 'Cut', 'Boxes'],
  ['paste', ['Ctrl+V'], 'Paste, also into another workflow', 'Boxes'],
  ['pasteWired', ['Ctrl+Shift+V'], 'Paste with the wires that came in', 'Boxes'],
  ['delete', ['Delete', 'Backspace'], 'Delete', 'Boxes'],
  ['group', ['Ctrl+G'], 'Put a group around the selection', 'Boxes'],
  ['collapse', ['Alt+C'], 'Fold or unfold', 'Boxes'],
  ['next', ['N'], 'Select the next box', 'Select and move'],
  ['previous', ['Shift+N'], 'Select the box before', 'Select and move'],
  ['selectAll', ['Ctrl+A'], 'Select everything', 'Select and move'],
  ['escape', ['Escape'], 'Select nothing, or let go of a wire', 'Select and move'],
  ['left', ['ArrowLeft'], 'Move the selection (with Shift further); with nothing selected, the view', 'Select and move'],
  ['right', ['ArrowRight'], '', 'Select and move'],
  ['up', ['ArrowUp'], '', 'Select and move'],
  ['down', ['ArrowDown'], '', 'Select and move'],
  ['fit', ['F'], 'Show the selection, or all of it', 'View'],
  ['zoomReset', ['Ctrl+0'], 'Zoom to 100%', 'View'],
  ['zoomIn', ['Ctrl+='], 'Zoom in', 'View'],
  ['zoomOut', ['Ctrl+-'], 'Zoom out', 'View'],
  ['minimap', ['M'], 'Show or hide the small map', 'View'],
  ['snap', ['G'], 'Snap to the grid, on or off', 'View'],
  ['panel', ['P'], 'Show or hide the side panel', 'View'],
  ['undo', ['Ctrl+Z'], 'Undo', 'Workflow'],
  ['redo', ['Ctrl+Y', 'Ctrl+Shift+Z'], 'Redo', 'Workflow'],
  ['run', ['Ctrl+Enter'], 'Run', 'Workflow'],
  ['stop', ['Ctrl+.'], 'Stop', 'Workflow'],
  ['save', ['Ctrl+S'], 'Save now', 'Workflow'],
  ['help', ['?'], 'Show these shortcuts', 'Workflow'],
];

const TABLE = new Map(WF_KEYS.flatMap(([command, keys]) => keys.map((k) => [k.toLowerCase(), command])));

/** The command for a keydown on the canvas, or null. */
export function wfCommand(e) {
  if (e.isComposing) return null;
  const key = String(e.key ?? '').toLowerCase();
  const ctrl = e.ctrlKey || e.metaKey;
  if (key === '?' && !ctrl && !e.altKey) return 'help';
  if (ctrl && !e.altKey && (key === '+' || key === '=')) return 'zoomIn';
  // Shift makes an arrow go further, it is not another command.
  const shift = e.shiftKey && !(key.startsWith('arrow') && !ctrl && !e.altKey);
  return TABLE.get(`${ctrl ? 'ctrl+' : ''}${e.altKey ? 'alt+' : ''}${shift ? 'shift+' : ''}${key}`) ?? null;
}

const SHOWN = { Escape: 'Esc', ArrowLeft: 'Arrow keys' };

/** The shortcuts for the dialog: [group, [keys, what][]][]. What the mouse does comes first. */
export function wfShortcutList() {
  const groups = new Map([['Mouse', [
    ['Double-click', 'Add a box there'],
    ['Drag', 'Move the view on empty canvas, or a box by its title'],
    ['Space+Drag', 'Move the view from anywhere (the middle button does too)'],
    ['Wheel', 'Zoom'],
    ['Ctrl+Drag', 'Select with a frame'],
    ['Shift+Click', 'Add to the selection'],
    ['Drag from a socket', 'Draw a wire. Let go on empty canvas to add a box to it'],
    ['Alt+Click', 'On a wire: add a bend. On a bend: take it out'],
    ['Ctrl+Alt+Click', 'On a socket: take its wires off'],
    ['Right-click', 'Everything you can do with what is there'],
  ]]]);
  for (const [, keys, what, group] of WF_KEYS) {
    if (!what) continue;
    if (!groups.has(group)) groups.set(group, []);
    groups.get(group).push([keys.map((k) => SHOWN[k] ?? k).join(' / '), what]);
  }
  return [...groups];
}

/** The first key of a command as people read it, for tooltips and menus. */
export function wfKeyOf(command) {
  const key = WF_KEYS.find(([id]) => id === command)?.[1][0];
  return key ? SHOWN[key] ?? key : '';
}
