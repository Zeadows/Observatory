// Settings › Interface: theme, text size, density, send key, the default mode, showing the
// model's reasoning, the key hint under the message box, the Monitor strip and the pop-out
// Monitor (S10), and the keyboard shortcuts. Every
// row says its default and has its own Reset. Built once; `sync()` only writes what changed.

import { el, setText } from '../dom.js';
import { button, card, row, toggle } from './ui.js';
import { resetLine } from './resetrow.js';
import { THEMES, themeOf } from './prefs.js';
import { TEXT_SIZES, DENSITIES, SIDE_CHAT, CHAT_WIDTHS, interfaceOf, INTERFACE_DEFAULTS, choiceLabel } from './interfacefmt.js';
import { renderShortcuts } from '../shortcuts.js';
import { toast } from '../chat/dialog.js';
import { errorText } from '../chat/chatfmt.js';

const SEND_CHOICES = [['enter', 'Enter'], ['ctrl-enter', 'Ctrl+Enter']];
const MODES = [['chat', 'Chat'], ['developer', 'Developer']];

/** A radio group of buttons (arrow keys move and pick). Returns { el, buttons, sync(value, disabled) }. */
function segmented(label, choices, onPick) {
  const group = el('div', 'segmented');
  group.setAttribute('role', 'radiogroup');
  group.setAttribute('aria-label', label);
  let value = null;
  const buttons = choices.map(([v, text]) => {
    const b = button(text, '');
    b.setAttribute('role', 'radio');
    b.dataset.value = v;
    b.addEventListener('click', () => onPick(v));
    group.append(b);
    return b;
  });
  group.addEventListener('keydown', (e) => {
    const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[e.key];
    if (!step) return;
    e.preventDefault();
    const i = Math.max(0, choices.findIndex(([v]) => v === value));
    const next = choices[(i + step + choices.length) % choices.length][0];
    Promise.resolve(onPick(next)).then(() => buttons.find((b) => b.dataset.value === next)?.focus());
  });
  return {
    el: group,
    buttons,
    sync(v, disabled) {
      value = v;
      for (const b of buttons) {
        const on = b.dataset.value === v;
        if (b.getAttribute('aria-checked') !== String(on)) b.setAttribute('aria-checked', String(on));
        b.tabIndex = on ? 0 : -1;
        if (b.disabled !== disabled) b.disabled = disabled;
      }
    },
  };
}

/**
 * Builds the tab in `panel`. `openTab(id, then)` shows another Settings tab, then runs `then`.
 * Returns { sync, actions } (the palette's "Settings: …" entries for these rows).
 */
export function buildUiTab(panel, settings, { openTab, monitorWindow = null }) {
  const current = () => settings.current;
  const save = async (changes, done) => {
    try {
      await settings.save(changes);
      if (done) toast(done);
    } catch (err) {
      toast(errorText(err), { kind: 'error' });
    }
  };
  const saveUi = (patch, done) => save({ interface: patch }, done);
  const rows = []; // { id, label, hint, focus }
  const syncs = [];

  /** One row: label, help, a control and its "Default: X · Reset" line. */
  function settingRow(parent, { id, label, help, hint, defaultText, control, focus, isDefault, reset, sync }) {
    const r = row(parent, label, help);
    r.row.dataset.setting = id;
    const line = resetLine(label, defaultText, reset);
    r.text.append(line.el);
    r.control.append(control);
    rows.push({ id, label, hint, focus });
    syncs.push((s) => {
      const def = isDefault(s);
      line.sync(def);
      r.row.classList.toggle('changed', !def);
      sync(s);
    });
    return r;
  }

  // ---- appearance --------------------------------------------------------------------------
  const look = card(panel, 'Appearance');
  const theme = segmented('Theme', THEMES, (v) => (themeOf(current()) === v ? null : save({ theme: v })));
  settingRow(look, {
    id: 'theme', label: 'Theme', help: 'System follows your Windows light or dark setting.', hint: 'Light, dark, or as Windows is set',
    defaultText: 'System', control: theme.el, focus: () => theme.buttons.find((b) => b.tabIndex === 0)?.focus(),
    isDefault: (s) => themeOf(s) === 'system', reset: () => save({ theme: 'system' }),
    sync: (s) => theme.sync(themeOf(s), !s),
  });

  const size = segmented('Text size', TEXT_SIZES, (v) => (interfaceOf(current()).textSize === v ? null : saveUi({ textSize: v })));
  settingRow(look, {
    id: 'text-size', label: 'Text size', help: 'Makes all text in Observatory smaller or larger. Default grows a little by itself on large windows.', hint: 'Small, default, large or larger text',
    defaultText: choiceLabel(TEXT_SIZES, INTERFACE_DEFAULTS.textSize), control: size.el,
    focus: () => size.buttons.find((b) => b.tabIndex === 0)?.focus(),
    isDefault: (s) => interfaceOf(s).textSize === INTERFACE_DEFAULTS.textSize,
    reset: () => saveUi({ textSize: INTERFACE_DEFAULTS.textSize }),
    sync: (s) => size.sync(interfaceOf(s).textSize, !s),
  });

  const density = segmented('Density', DENSITIES, (v) => (interfaceOf(current()).density === v ? null : saveUi({ density: v })));
  settingRow(look, {
    id: 'density', label: 'Density', help: 'Compact uses less space between things, so more fits on screen.', hint: 'Comfortable or compact spacing',
    defaultText: choiceLabel(DENSITIES, INTERFACE_DEFAULTS.density), control: density.el,
    focus: () => density.buttons.find((b) => b.tabIndex === 0)?.focus(),
    isDefault: (s) => interfaceOf(s).density === INTERFACE_DEFAULTS.density,
    reset: () => saveUi({ density: INTERFACE_DEFAULTS.density }),
    sync: (s) => density.sync(interfaceOf(s).density, !s),
  });

  // ---- chatting ----------------------------------------------------------------------------
  const chatCard = card(panel, 'Chat');
  // S12a: how wide the conversation may grow on a wide window.
  const width = segmented('Chat width', CHAT_WIDTHS, (v) => (interfaceOf(current()).chatWidth === v ? null : saveUi({ chatWidth: v })));
  settingRow(chatCard, {
    id: 'chat-width', label: 'Chat width',
    help: 'Comfortable keeps lines short enough to read easily. Wide uses more of a large window; Full uses all of it.',
    hint: 'Comfortable, wide or full-width conversation', defaultText: choiceLabel(CHAT_WIDTHS, INTERFACE_DEFAULTS.chatWidth), control: width.el,
    focus: () => width.buttons.find((b) => b.tabIndex === 0)?.focus(),
    isDefault: (s) => interfaceOf(s).chatWidth === INTERFACE_DEFAULTS.chatWidth,
    reset: () => saveUi({ chatWidth: INTERFACE_DEFAULTS.chatWidth }),
    sync: (s) => width.sync(interfaceOf(s).chatWidth, !s),
  });
  const sendKey = segmented('Send key', SEND_CHOICES, (v) => (interfaceOf(current()).sendKey === v ? null : saveUi({ sendKey: v })));
  const sendRow = settingRow(chatCard, {
    id: 'send-key', label: 'Send key', help: '', hint: 'Enter or Ctrl+Enter sends a message',
    defaultText: 'Enter', control: sendKey.el, focus: () => sendKey.buttons.find((b) => b.tabIndex === 0)?.focus(),
    isDefault: (s) => interfaceOf(s).sendKey === INTERFACE_DEFAULTS.sendKey,
    reset: () => saveUi({ sendKey: INTERFACE_DEFAULTS.sendKey }),
    sync: (s) => {
      const k = interfaceOf(s).sendKey;
      sendKey.sync(k, !s);
      setText(sendRow.help, k === 'ctrl-enter'
        ? 'Ctrl+Enter sends. Enter starts a new line, which suits long messages.'
        : 'Enter sends. Shift+Enter starts a new line.');
    },
  });

  const hint = toggle('Show the key hint', (v, input) => saveUi({ composerHint: v }).then(() => {
    if (interfaceOf(current()).composerHint !== v) input.checked = !v;
  }));
  settingRow(chatCard, {
    id: 'composer-hint', label: 'Show the key hint', help: 'The line under the message box that says which key sends (on wide windows).',
    hint: 'The send-key hint under the message box', defaultText: 'On', control: hint.el, focus: () => hint.input.focus(),
    isDefault: (s) => interfaceOf(s).composerHint === INTERFACE_DEFAULTS.composerHint,
    reset: () => saveUi({ composerHint: INTERFACE_DEFAULTS.composerHint }),
    sync: (s) => {
      hint.input.checked = interfaceOf(s).composerHint;
      hint.input.disabled = !s;
    },
  });

  // S8a: the side chat when Chat opens (the setup's Preferences step sets it too).
  const side = segmented('Side chat when Chat opens', SIDE_CHAT, (v) => (interfaceOf(current()).sideChat === v ? null : saveUi({ sideChat: v })));
  settingRow(chatCard, {
    id: 'side-chat', label: 'Side chat when Chat opens',
    help: 'Closed or open each time Observatory starts. While Observatory stays open, it stays as you left it.',
    hint: 'Whether the side chat starts open', defaultText: choiceLabel(SIDE_CHAT, INTERFACE_DEFAULTS.sideChat), control: side.el,
    focus: () => side.buttons.find((b) => b.tabIndex === 0)?.focus(),
    isDefault: (s) => interfaceOf(s).sideChat === INTERFACE_DEFAULTS.sideChat,
    reset: () => saveUi({ sideChat: INTERFACE_DEFAULTS.sideChat }),
    sync: (s) => side.sync(interfaceOf(s).sideChat, !s),
  });

  const reason = toggle('Show reasoning', (v, input) => save({ showReasoning: v }).then(() => {
    if ((current()?.showReasoning === true) !== v) input.checked = !v;
  }));
  settingRow(chatCard, {
    id: 'reasoning', label: 'Show the model’s reasoning',
    help: 'Some models think before answering. When this is on, that thinking appears in a folded "Reasoning" box above the answer. Thinking itself is switched on or off per model in Generation.',
    hint: 'Whether replies show the model’s thinking', defaultText: 'Off', control: reason.el, focus: () => reason.input.focus(),
    isDefault: (s) => s?.showReasoning !== true, reset: () => save({ showReasoning: false }),
    sync: (s) => {
      reason.input.checked = s?.showReasoning === true;
      reason.input.disabled = !s;
    },
  });

  // S11: maths and coloured code in replies.
  const maths = toggle('Render maths', (v, input) => saveUi({ renderMaths: v }).then(() => {
    if (interfaceOf(current()).renderMaths !== v) input.checked = !v;
  }));
  settingRow(chatCard, {
    id: 'render-maths', label: 'Render maths',
    help: 'Draws maths written in LaTeX, such as $x^2$ or \\[ … \\], as formulas. When off, replies show the LaTeX as written. Copy always copies the LaTeX.',
    hint: 'Draw LaTeX maths in replies as formulas', defaultText: 'On', control: maths.el, focus: () => maths.input.focus(),
    isDefault: (s) => interfaceOf(s).renderMaths === INTERFACE_DEFAULTS.renderMaths,
    reset: () => saveUi({ renderMaths: INTERFACE_DEFAULTS.renderMaths }),
    sync: (s) => {
      maths.input.checked = interfaceOf(s).renderMaths;
      maths.input.disabled = !s;
    },
  });

  const colour = toggle('Colour code', (v, input) => saveUi({ colourCode: v }).then(() => {
    if (interfaceOf(current()).colourCode !== v) input.checked = !v;
  }));
  settingRow(chatCard, {
    id: 'colour-code', label: 'Colour code',
    help: 'Colours code blocks by their language (the label after the opening ```), for common languages. Very large blocks stay plain.',
    hint: 'Syntax colouring for code blocks in replies', defaultText: 'On', control: colour.el, focus: () => colour.input.focus(),
    isDefault: (s) => interfaceOf(s).colourCode === INTERFACE_DEFAULTS.colourCode,
    reset: () => saveUi({ colourCode: INTERFACE_DEFAULTS.colourCode }),
    sync: (s) => {
      colour.input.checked = interfaceOf(s).colourCode;
      colour.input.disabled = !s;
    },
  });

  const modeBox = el('div', 'set-buttons');
  const mode = segmented('Mode', MODES, (v) => ((current()?.mode ?? 'chat') === v ? null : save({ mode: v })));
  const devLink = button('Folders and limits…', 'btn-link');
  devLink.addEventListener('click', () => openTab('developer'));
  modeBox.append(mode.el, devLink);
  settingRow(chatCard, {
    id: 'mode', label: 'Mode', help: 'Chat, or Developer (the model may look things up in your folders). The same switch as in Settings › Developer and the chat header.',
    hint: 'Chat or Developer mode', defaultText: 'Chat', control: modeBox,
    focus: () => mode.buttons.find((b) => b.tabIndex === 0)?.focus(),
    isDefault: (s) => (s?.mode ?? 'chat') === 'chat', reset: () => save({ mode: 'chat' }),
    sync: (s) => mode.sync(s?.mode ?? 'chat', !s),
  });

  // ---- S10: the Monitor while chatting -----------------------------------------------------
  const watch = card(panel, 'Monitor while chatting');
  const strip = toggle('Monitor strip on Chat', (v, input) => saveUi({ monitorStrip: v }).then(() => {
    if (interfaceOf(current()).monitorStrip !== v) input.checked = !v;
  }));
  settingRow(watch, {
    id: 'monitor-strip', label: 'Monitor strip on Chat',
    help: 'A slim line above the messages with GPU use, graphics memory, the loaded model and the reply speed. It never covers the messages or the message box.',
    hint: 'GPU, VRAM, model and speed above the chat', defaultText: 'Off', control: strip.el, focus: () => strip.input.focus(),
    isDefault: (s) => interfaceOf(s).monitorStrip === INTERFACE_DEFAULTS.monitorStrip,
    reset: () => saveUi({ monitorStrip: INTERFACE_DEFAULTS.monitorStrip }),
    sync: (s) => {
      strip.input.checked = interfaceOf(s).monitorStrip;
      strip.input.disabled = !s;
    },
  });

  if (monitorWindow) {
    // The pop-out's own state lives in the core (monitor_window_status), not in this tab's
    // settings object, so this row syncs from its status.
    const popRow = row(watch, 'Pop-out Monitor', 'The Monitor in its own small window, which you can keep on top of other windows. It remembers its size and place, and closes when Observatory closes.');
    popRow.row.dataset.setting = 'monitor-window';
    const popReset = resetLine('Pop-out Monitor', 'Not on top, default size', async () => {
      try {
        await monitorWindow.reset();
        toast('The pop-out Monitor is back to its default size and is not kept on top.');
      } catch (err) {
        toast(errorText(err), { kind: 'error' });
      }
    });
    popRow.text.append(popReset.el);
    const popBox = el('div', 'set-buttons');
    const openBtn = button('Open');
    openBtn.addEventListener('click', () => monitorWindow.open().catch((err) => toast(errorText(err), { kind: 'error' })));
    const onTopLabel = el('label', 'set-inline-switch');
    const onTop = toggle('Keep the pop-out Monitor on top', (v, input) => monitorWindow.setOnTop(v).catch((err) => {
      input.checked = !v;
      toast(errorText(err), { kind: 'error' });
    }));
    onTopLabel.append(onTop.el, el('span', '', 'Keep on top'));
    popBox.append(openBtn, onTopLabel);
    popRow.control.append(popBox);
    rows.push({ id: 'monitor-window', label: 'Pop-out Monitor', hint: 'Open the Monitor in its own window, keep it on top', focus: () => openBtn.focus() });
    const syncPop = (st) => {
      const isDefault = !st || (!st.alwaysOnTop && !st.remembered);
      popReset.sync(isDefault);
      popRow.row.classList.toggle('changed', !isDefault);
      onTop.input.checked = Boolean(st?.alwaysOnTop);
      onTop.input.disabled = !st;
      setText(openBtn, st?.open ? 'Bring to front' : 'Open');
    };
    syncPop(null);
    monitorWindow.subscribe(syncPop);
    monitorWindow.refresh().catch(() => {});
  }

  // ---- keyboard ----------------------------------------------------------------------------
  const keys = card(panel, 'Keyboard shortcuts', 'These cannot be changed, apart from the send key above.');
  const keysBody = el('div', 'shortcuts-body');
  keys.append(keysBody);

  function sync() {
    const s = current();
    for (const fn of syncs) fn(s);
    renderShortcuts(keysBody, interfaceOf(s).sendKey);
  }
  sync();

  const actions = rows.map((r) => {
    const name = r.label.replace('the model’s ', '');
    return {
      id: `settings:ui:${r.id}`,
      label: `Settings: ${name.charAt(0).toLowerCase()}${name.slice(1)}`,
      hint: r.hint,
      route: 'settings',
      run: () => openTab('interface', r.focus),
    };
  });
  actions.push({
    id: 'settings:ui:shortcuts', label: 'Settings: keyboard shortcuts', hint: 'Every keyboard shortcut, in Settings › Interface',
    route: 'settings', run: () => openTab('interface', () => keys.scrollIntoView({ block: 'nearest' })),
  });
  return { sync, actions };
}
