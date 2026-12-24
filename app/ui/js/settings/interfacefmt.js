// Interface settings (Settings › Interface): text size, density, send key and the key hint.
// They live in settings.json under Observatory's own `interface` key (Rust checks them: see
// INTERFACE_CHOICES in crates/observatory-chats/src/settings.rs). Pure: runs under `node --test`.

export const TEXT_SIZES = [
  ['small', 'Small'],
  ['default', 'Default'],
  ['large', 'Large'],
  ['larger', 'Larger'],
];
export const DENSITIES = [
  ['comfortable', 'Comfortable'],
  ['compact', 'Compact'],
];
export const SEND_KEYS = [
  ['enter', 'Enter sends, Shift+Enter starts a new line'],
  ['ctrl-enter', 'Ctrl+Enter sends, Enter starts a new line'],
];

/**
 * S8a: whether the side chat is open when Chat opens. S12a (owner): closed by default; within
 * one window session it stays as you left it (chat/side.js). The old "As I left it" (across
 * restarts) is gone; a saved "remember" reads as the default.
 */
export const SIDE_CHAT = [
  ['closed', 'Closed'],
  ['open', 'Open'],
];

/** S12a: how wide the conversation and the message box may grow. */
export const CHAT_WIDTHS = [
  ['comfortable', 'Comfortable'],
  ['wide', 'Wide'],
  ['full', 'Full'],
];

// S12b: Settings › Appearance. Fonts are ones the system has ("default" is the app's own).
export const FONTS = [
  ['default', 'System default'],
  ['system', 'System UI'],
  ['arial', 'Arial'],
  ['verdana', 'Verdana'],
  ['tahoma', 'Tahoma'],
  ['georgia', 'Georgia (serif)'],
  ['mono', 'Cascadia Mono (monospace)'],
];
export const LINE_SPACINGS = [
  ['compact', 'Compact'],
  ['default', 'Default'],
  ['relaxed', 'Relaxed'],
];
export const SIDEBAR_SIDES = [
  ['left', 'Left'],
  ['right', 'Right'],
];
export const SIDEBAR_STARTS = [
  ['remember', 'As I left it'],
  ['open', 'Open'],
  ['folded', 'Folded'],
];
export const STATUS_PLACES = [
  ['right', 'Beside Search'],
  ['left', 'After the page name'],
];
/** The Monitor strip: its place, or off (`monitorStrip` false). */
export const STRIP_CHOICES = [
  ['top', 'Top'],
  ['bottom', 'Bottom'],
  ['off', 'Off'],
];
export const MOTIONS = [
  ['system', 'As the system is set'],
  ['reduced', 'Reduced'],
];
/** The message-box chips that can be hidden: [setting, data-chips-hidden word, label]. The
 *  permission chip and Send always show. */
export const CHIPS = [
  ['chipAttach', 'attach', 'Attach'],
  ['chipKnowledge', 'knowledge', 'Knowledge'], // S16: still shown in a chat where it is on
  ['chipThinking', 'thinking', 'Thinking'],
  ['chipContext', 'context', 'Context meter'],
  ['chipModel', 'model', 'Model'],
  ['chipSideChat', 'side-chat', 'Side chat'],
];

// S10: `monitorStrip` (the Monitor strip on the Chat page), off by default.
// S11: `renderMaths` (KaTeX) and `colourCode` (Prism) in replies; both on by default.
// S12b: the Appearance tab's text, layout and motion choices, and the message-box chips.
export const INTERFACE_DEFAULTS = {
  textSize: 'default', density: 'comfortable', sendKey: 'enter', composerHint: true, sideChat: 'closed',
  monitorStrip: false, showLabs: true, renderMaths: true, colourCode: true, chatWidth: 'comfortable',
  fontFamily: 'default', lineSpacing: 'default', sidebarSide: 'left', sidebarStart: 'remember',
  statusChip: 'right', stripPlace: 'top', motion: 'system',
  chipAttach: true, chipKnowledge: true, chipThinking: true, chipContext: true, chipModel: true, chipSideChat: true,
};

/** S12b: the words of `data-chips-hidden` for these interface settings ('' when all show). */
export function hiddenChips(ui) {
  return CHIPS.filter(([key]) => ui?.[key] === false).map(([, word]) => word).join(' ');
}

/** S12b: the Monitor strip's three-way choice from its two settings. */
export function stripChoice(ui) {
  return ui?.monitorStrip ? (ui.stripPlace === 'bottom' ? 'bottom' : 'top') : 'off';
}

const pick = (v, choices, fallback) => (choices.some(([k]) => k === v) ? v : fallback);

/** The interface settings with defaults filled in and odd values ignored. */
export function interfaceOf(settings) {
  const i = settings?.interface && typeof settings.interface === 'object' ? settings.interface : {};
  return {
    textSize: pick(i.textSize, TEXT_SIZES, INTERFACE_DEFAULTS.textSize),
    density: pick(i.density, DENSITIES, INTERFACE_DEFAULTS.density),
    sendKey: pick(i.sendKey, SEND_KEYS, INTERFACE_DEFAULTS.sendKey),
    composerHint: typeof i.composerHint === 'boolean' ? i.composerHint : INTERFACE_DEFAULTS.composerHint,
    sideChat: pick(i.sideChat, SIDE_CHAT, INTERFACE_DEFAULTS.sideChat),
    // S10: the Monitor strip on the Chat page (off unless saved as true).
    monitorStrip: i.monitorStrip === true,
    showLabs: i.showLabs !== false,
    renderMaths: typeof i.renderMaths === 'boolean' ? i.renderMaths : INTERFACE_DEFAULTS.renderMaths,
    colourCode: typeof i.colourCode === 'boolean' ? i.colourCode : INTERFACE_DEFAULTS.colourCode,
    chatWidth: pick(i.chatWidth, CHAT_WIDTHS, INTERFACE_DEFAULTS.chatWidth),
    fontFamily: pick(i.fontFamily, FONTS, INTERFACE_DEFAULTS.fontFamily),
    lineSpacing: pick(i.lineSpacing, LINE_SPACINGS, INTERFACE_DEFAULTS.lineSpacing),
    sidebarSide: pick(i.sidebarSide, SIDEBAR_SIDES, INTERFACE_DEFAULTS.sidebarSide),
    sidebarStart: pick(i.sidebarStart, SIDEBAR_STARTS, INTERFACE_DEFAULTS.sidebarStart),
    statusChip: pick(i.statusChip, STATUS_PLACES, INTERFACE_DEFAULTS.statusChip),
    stripPlace: i.stripPlace === 'bottom' ? 'bottom' : 'top',
    motion: pick(i.motion, MOTIONS, INTERFACE_DEFAULTS.motion),
    ...Object.fromEntries(CHIPS.map(([key]) => [key, i[key] !== false])),
  };
}

// S12a: with the default text size, text grows a little on large windows by itself: not below
// AUTO_FROM px of window width, up to AUTO_MAX at AUTO_TO px and wider. A text size the user
// picked is never changed.
export const AUTO_FROM = 1600;
export const AUTO_TO = 3200;
export const AUTO_MAX = 1.2;

/**
 * The text scale for a window `width` CSS pixels wide when the text size is "Default": 1 up to
 * AUTO_FROM, then growing evenly to AUTO_MAX at AUTO_TO (1.12 at 2560), rounded to 0.01.
 * Odd widths count as 1.
 */
export function autoTextScale(width) {
  const w = Number(width);
  if (!Number.isFinite(w) || w <= AUTO_FROM) return 1;
  const t = Math.min(1, (w - AUTO_FROM) / (AUTO_TO - AUTO_FROM));
  return Math.round((1 + t * (AUTO_MAX - 1)) * 100) / 100;
}

/** Does this key press send the message? (Never while an input method is composing text.) */
export function isSendKey(e, mode) {
  if (e.key !== 'Enter' || e.isComposing || e.altKey) return false;
  if (mode === 'ctrl-enter') return Boolean(e.ctrlKey || e.metaKey) && !e.shiftKey;
  return !e.shiftKey && !e.ctrlKey && !e.metaKey;
}

/** The hint under the composer for this send key: [[keys, words], ...]. */
export function composerHint(mode) {
  return mode === 'ctrl-enter'
    ? [['Ctrl+Enter', 'to send'], ['Enter', 'for a new line']]
    : [['Enter', 'to send'], ['Shift+Enter', 'for a new line']];
}

/** Label for a choice key ("default" → "Default"). */
export function choiceLabel(choices, key) {
  return choices.find(([k]) => k === key)?.[1] ?? key;
}

/** The keyboard shortcuts, as shown in Settings › Interface and the shortcuts dialog. */
export function shortcutList(sendKey = 'enter') {
  const send = sendKey === 'ctrl-enter' ? 'Ctrl+Enter' : 'Enter';
  const line = sendKey === 'ctrl-enter' ? 'Enter' : 'Shift+Enter';
  return [
    ['Everywhere', [
      ['F10', 'Focus the application menu'],
      ['Ctrl+,', 'Open Settings'],
      ['Ctrl+= / Ctrl+- / Ctrl+0', 'Change or reset text size'],
      ['Ctrl+K', 'Open the command palette (every setting is there as “Settings: …”)'],
      ['Ctrl+Shift+O', 'New chat'],
      ['Ctrl+Shift+F', 'Search all chats'],
      ['Ctrl+B', 'Fold or show the sidebar'],
      ['Esc', 'Close a dialog, the palette or the find bar'],
    ]],
    ['In a chat', [
      [send, 'Send the message'],
      [line, 'Start a new line'],
      ['↑', 'Edit your last message (when the message box is empty)'],
      ['Ctrl+F', 'Find in this chat'],
      ['Enter / Shift+Enter', 'Next / previous match (in the find bar)'],
      ['Ctrl+Shift+S', 'Open or close the side chat'],
      ['Esc', 'Stop the reply being written'],
    ]],
    ['In the quick ask box', [
      [send, 'Ask, or follow up on the answer'],
      ['Ctrl+N', 'New question'],
      ['Esc', 'Close the box (an answer being written goes on)'],
    ]],
    ['In Settings', [
      ['Ctrl+F / /', 'Search all settings'],
      ['Enter', 'Go to the first match (in the search box)'],
      ['Esc', 'Clear the search'],
    ]],
  ];
}
