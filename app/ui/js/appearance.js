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
