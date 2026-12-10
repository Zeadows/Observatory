// S12a: the design tokens each area of the window draws with, for the S12b appearance editor.
// Every area in index.html (and the Monitor strip, built in monitorstrip.js) carries a
// data-area attribute naming one entry here; the entry lists the CSS custom properties from
// css/tokens.css that its look comes from. S12b can offer exactly these per area, and a test
// checks that each one is defined in tokens.css and that every data-area has an entry.
// Pure data: nothing here changes the page.

/** Area name -> { label, tokens } (tokens: custom property names from tokens.css). */
export const AREA_TOKENS = Object.freeze({
  topbar: {
    label: 'Top bar',
    tokens: ['--bg-titlebar', '--titlebar-h', '--winbtn-w', '--winbtn-icon', '--win-close-hover', '--on-win-close', '--text', '--text-2', '--bg-hover'],
  },
  sidebar: {
    label: 'Sidebar',
    tokens: ['--bg-sidebar', '--sidebar-w', '--sidebar-folded-w', '--sidebar-item-h', '--sidebar-pad', '--nav-icon', '--bg-hover', '--bg-selected', '--text', '--text-2', '--muted', '--accent'],
  },
  'chat-head': {
    label: 'Chat title',
    tokens: ['--bg', '--text', '--t-lg'],
  },
  messages: {
    label: 'Messages',
    tokens: ['--bg', '--chat-width', '--msg-size', '--msg-gap', '--bubble-r', '--surface-2', '--text', '--muted'],
  },
  composer: {
    label: 'Message box',
    tokens: ['--bg-composer', '--r-composer', '--composer-pad', '--composer-max-h', '--chip-h', '--chip-pad', '--r-chip', '--bg-chip-hover', '--send-size', '--accent', '--on-accent', '--border'],
  },
  'status-chip': {
    label: 'Local AI status',
    tokens: ['--chip-h', '--chip-pad', '--r-chip', '--bg-chip-hover', '--ok', '--warn', '--bad', '--muted', '--panel-w', '--panel-shadow', '--surface'],
  },
  'monitor-strip': {
    label: 'Monitor strip',
    tokens: ['--surface-2', '--text-2', '--muted', '--t-xs', '--ok', '--warn', '--bad'],
  },
  'side-chat': {
    label: 'Side chat',
    tokens: ['--surface', '--panel-w', '--text', '--muted', '--border'],
  },
});

/** The area names, in the order an editor would list them. */
export const AREAS = Object.freeze(Object.keys(AREA_TOKENS));

/**
 * S12b: the tokens a custom theme may set, with what each takes (a colour, or pixels between
 * `min` and `max`). The Rust core checks every saved value against the same list
 * (settings/appearance.rs TOKENS; a Rust test reads this block). The window buttons and the top
 * bar's height are not here: their size is shared with Rust's Snap Layouts window.
 */
export const TOKEN_SPECS = Object.freeze({
  '--accent': { kind: 'colour', label: 'Accent' },
  '--bg': { kind: 'colour', label: 'Background' },
  '--surface': { kind: 'colour', label: 'Panels' },
  '--text': { kind: 'colour', label: 'Text' },
  '--muted': { kind: 'colour', label: 'Muted text' },
  '--border': { kind: 'colour', label: 'Borders' },
  '--text-2': { kind: 'colour', label: 'Secondary text' },
  '--surface-2': { kind: 'colour', label: 'Raised panels' },
  '--on-accent': { kind: 'colour', label: 'Text on the accent' },
  '--bg-titlebar': { kind: 'colour', label: 'Top bar' },
  '--bg-sidebar': { kind: 'colour', label: 'Sidebar' },
  '--bg-composer': { kind: 'colour', label: 'Message box' },
  '--bg-hover': { kind: 'colour', label: 'Under the pointer' },
  '--bg-selected': { kind: 'colour', label: 'Selected' },
  '--bg-chip-hover': { kind: 'colour', label: 'Chip under the pointer' },
  '--ok': { kind: 'colour', label: 'Good' },
  '--warn': { kind: 'colour', label: 'Warning' },
  '--bad': { kind: 'colour', label: 'Error' },
  '--sidebar-w': { kind: 'px', min: 200, max: 420, label: 'Sidebar width' },
  '--sidebar-item-h': { kind: 'px', min: 26, max: 48, label: 'Sidebar row height' },
  '--sidebar-pad': { kind: 'px', min: 0, max: 24, label: 'Sidebar padding' },
  '--nav-icon': { kind: 'px', min: 14, max: 26, label: 'Icon size' },
  '--chip-h': { kind: 'px', min: 24, max: 40, label: 'Chip height' },
  '--chip-pad': { kind: 'px', min: 4, max: 20, label: 'Chip padding' },
  '--r-chip': { kind: 'px', min: 0, max: 999, label: 'Chip rounding' },
  '--r-composer': { kind: 'px', min: 0, max: 32, label: 'Message box rounding' },
  '--composer-pad': { kind: 'px', min: 4, max: 24, label: 'Message box padding' },
  '--send-size': { kind: 'px', min: 28, max: 44, label: 'Send button size' },
  '--msg-size': { kind: 'px', min: 12, max: 24, label: 'Message text size' },
  '--msg-gap': { kind: 'px', min: 8, max: 48, label: 'Space between messages' },
  '--bubble-r': { kind: 'px', min: 0, max: 28, label: 'Bubble rounding' },
  '--panel-w': { kind: 'px', min: 280, max: 480, label: 'Panel width' },
  '--composer-max-h': { kind: 'px', min: 160, max: 600, label: 'Message box height limit' },
});

/** The six main colours Settings › Appearance offers directly. */
export const MAIN_COLOURS = Object.freeze(['--accent', '--bg', '--surface', '--text', '--muted', '--border']);

/** S12b: the tokens of an area that a theme may change (the edit mode's panel lists these). */
export function editableTokens(area) {
  return (AREA_TOKENS[area]?.tokens ?? []).filter((t) => TOKEN_SPECS[t]);
}
