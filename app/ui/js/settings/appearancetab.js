// S12b: Settings › Appearance. The theme (presets and the six main colours, with a live
// readability warning), saved themes and theme files, text and spacing, bounded layout choices,
// and custom CSS (advanced, off by default), with a live preview of the look. Every row says its
// default and has its own Reset; "Reset everything" puts the whole tab back. The Rust core
// checks every value saved (settings/appearance.rs); this page only previews and explains.
//
// Built once; `sync()` only writes what changed. Text goes in through textContent only.

import { el, setText, setHidden } from '../dom.js';
import { button, card, row, toggle, note, showNote } from './ui.js';
import { resetLine } from './resetrow.js';
import { segmented } from './uitab.js';
import { THEMES, themeOf } from './prefs.js';
import {
  TEXT_SIZES, DENSITIES, CHAT_WIDTHS, FONTS, LINE_SPACINGS, SIDEBAR_SIDES, SIDEBAR_STARTS, STATUS_PLACES,
  STRIP_CHOICES, MOTIONS, CHIPS, interfaceOf, INTERFACE_DEFAULTS, choiceLabel, stripChoice,
} from './interfacefmt.js';
import { MAIN_COLOURS, TOKEN_SPECS } from '../appearance.js';
import { parseColour, toHex, cssSize, baseTheme, freeName } from './appearancefmt.js';
import { toast, confirmDialog, promptDialog } from '../chat/dialog.js';
import { errorText } from '../chat/chatfmt.js';
import { isLinux } from '../platform.js';

/** The live preview: a small, inert copy of the window drawn with the same tokens. */
function previewBox() {
  const fig = el('figure', 'ap-preview');
  const cap = el('figcaption', 'ap-preview-cap', 'Preview');
  const shot = el('div', 'ap-shot');
  shot.setAttribute('aria-hidden', 'true');
  shot.inert = true;
  const bar = el('div', 'ap-bar');
  bar.append(el('span', 'ap-mark', 'O'), el('span', 'ap-bar-title', 'Chat'), el('span', 'ap-fill'),
    el('span', 'ap-chip', 'Local AI · Running'));
  const side = el('div', 'ap-side');
  side.append(el('span', 'ap-side-new', '+ New chat'), el('span', 'ap-side-item is-on', 'Chat'),
    el('span', 'ap-side-item', 'Monitor'), el('span', 'ap-side-group', 'Today'), el('span', 'ap-side-item', 'GPU questions'));
  const main = el('div', 'ap-main');
  const user = el('div', 'ap-user', 'How warm is my graphics card?');
  const reply = el('div', 'ap-reply');
  reply.append(el('p', '', 'About 61 °C under load, which is normal.'),
    el('p', 'ap-muted', 'qwen3:8b · 42 tokens/s'), el('span', 'ap-link', 'Open the Monitor'));
  const panel = el('div', 'ap-panel');
  panel.append(el('span', 'ap-panel-title', 'A panel'), el('span', 'ap-text-2', 'Secondary text on a panel'));
  const box = el('div', 'ap-composer');
  box.append(el('span', 'ap-placeholder', 'Message your local AI'), el('span', 'ap-send', '↑'));
  main.append(user, reply, panel, box);
  const body = el('div', 'ap-body');
  body.append(side, main);
  shot.append(bar, body);
  fig.append(cap, shot);
  return fig;
}

/**
 * Builds the tab in `panel`. `appearance` is settings/appearanceapply.js; `openEditMode()`
 * starts the "Edit appearance" mode. Returns { sync, actions }.
 */
export function buildAppearanceTab(panel, settings, { appearance, openEditMode = () => {}, openTab = () => {} }) {
  const current = () => settings.current;
  const api = settings.api;
  const save = async (changes, done) => {
    try {
      await settings.save(changes);
      if (done) toast(done);
      return true;
    } catch (err) {
      toast(errorText(err), { kind: 'error' });
      return false;
    }
  };
  const saveUi = (patch, done) => save({ interface: patch }, done);
  const tokensNow = () => ({ ...(current()?.appearance?.tokens ?? {}) });
  const saveTokens = async (tokens, done) => {
    const ok = await save({ appearance: { tokens } }, done);
    appearance.preview(null);
    return ok;
  };
  const rows = [];
  const syncs = [];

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

  /** A row for one interface choice shown as a radio group. */
  function choiceRow(parent, { id, key, label, help, hint, choices }) {
    const group = segmented(label, choices, (v) => (interfaceOf(current())[key] === v ? null : saveUi({ [key]: v })));
    return settingRow(parent, {
      id, label, help, hint, defaultText: choiceLabel(choices, INTERFACE_DEFAULTS[key]), control: group.el,
      focus: () => group.buttons.find((b) => b.tabIndex === 0)?.focus(),
      isDefault: (s) => interfaceOf(s)[key] === INTERFACE_DEFAULTS[key],
      reset: () => saveUi({ [key]: INTERFACE_DEFAULTS[key] }),
      sync: (s) => group.sync(interfaceOf(s)[key], !s),
    });
  }

  // ---- theme ----------------------------------------------------------------------------------
  const themeCard = card(panel, 'Theme', 'How Observatory looks. Changes show at once, here and in the whole window.');
  themeCard.id = 'appearance-theme-card';
  const themeLayout = el('div', 'ap-theme-layout');
  const themeRows = el('div', 'ap-theme-rows');
  const preview = previewBox();
  themeLayout.append(themeRows, preview);
  themeCard.append(themeLayout);
  const theme = segmented('Theme', THEMES, (v) => (themeOf(current()) === v ? null : save({ theme: v })));
  theme.el.classList.add('segmented-wrap');
  settingRow(themeRows, {
    id: 'theme', label: 'Theme',
    help: `System follows ${isLinux() ? 'your desktop' : 'Windows'}' light or dark setting. Every preset passes the WCAG AA contrast check. Windows' own contrast themes always win.`,
    hint: 'System, dark, light, midnight, high contrast or warm', defaultText: 'System', control: theme.el,
    focus: () => theme.buttons.find((b) => b.tabIndex === 0)?.focus(),
    isDefault: (s) => themeOf(s) === 'system', reset: () => save({ theme: 'system' }),
    sync: (s) => theme.sync(themeOf(s), !s),
  });

  // ---- the six main colours -------------------------------------------------------------------
  const colourCard = card(panel, 'Colours',
    'Change the main colours of the theme above. A warning shows when text becomes hard to read; it never stops you.');
  colourCard.id = 'appearance-colours-card';
  const colourRows = new Map();
  for (const token of MAIN_COLOURS) {
    const label = TOKEN_SPECS[token].label;
    const box = el('div', 'ap-colour');
    const picker = document.createElement('input');
    picker.type = 'color';
    picker.className = 'ap-colour-pick';
    picker.setAttribute('aria-label', `${label} colour`);
    const text = document.createElement('input');
    text.type = 'text';
    text.className = 'set-input ap-colour-text';
    text.maxLength = 24;
    text.spellcheck = false;
    text.setAttribute('aria-label', `${label} colour as #rrggbb`);
    box.append(picker, text);
    const bad = note(colourCard);
    picker.addEventListener('input', () => {
      text.value = picker.value;
      appearance.preview({ ...tokensNow(), [token]: picker.value });
    });
    picker.addEventListener('change', () => saveTokens({ ...tokensNow(), [token]: picker.value }));
    text.addEventListener('change', () => {
      const c = parseColour(text.value);
      if (!c) {
        text.setAttribute('aria-invalid', 'true');
        showNote(bad, `${label}: use a colour such as #5fd1bf or rgb(95, 209, 191).`, 'error');
        return;
      }
      text.removeAttribute('aria-invalid');
      showNote(bad, null);
      saveTokens({ ...tokensNow(), [token]: toHex(c) });
    });
    const r = settingRow(colourCard, {
      id: `colour${token}`, label, help: '', hint: `The ${label.toLowerCase()} colour`,
      defaultText: 'From the theme', control: box, focus: () => picker.focus(),
      isDefault: (s) => !s?.appearance?.tokens?.[token],
      reset: () => {
        const next = tokensNow();
        delete next[token];
        return saveTokens(next);
      },
      sync: () => {
        if (document.activeElement === text) return;
        const shown = appearance.tokens()[token] ?? appearance.value(token);
        const c = parseColour(shown, { alpha: true });
        const hex = c ? toHex(c) : '';
        if (hex && picker.value !== hex) picker.value = hex;
        if (text.value !== hex) text.value = hex;
        picker.disabled = !current();
        text.disabled = !current();
      },
    });
    r.row.after(bad);
    colourRows.set(token, r);
  }
  const warnBox = el('div', 'ap-warnings');
  warnBox.setAttribute('role', 'status');
  const warnList = el('ul', 'ap-warn-list');
  warnBox.append(warnList);
  colourCard.append(warnBox);
  const colourBar = el('div', 'set-buttons');
  const editBtn = button('Edit appearance…', 'btn btn-primary');
  editBtn.title = 'Click any part of the window to change its colours, sizes and spacing (Ctrl+K: Edit appearance)';
  editBtn.addEventListener('click', () => openEditMode());
  const resetColours = button('Reset all colours and sizes');
  resetColours.addEventListener('click', () => saveTokens({}, 'Colours and sizes are back to the theme’s own.'));
  colourBar.append(editBtn, resetColours);
  colourCard.append(colourBar);
  rows.push({ id: 'edit-appearance', label: 'Edit appearance', hint: 'Click a part of the window to change it', focus: () => editBtn.focus() });

  let lastWarnings = '';
  function syncWarnings() {
    const list = current() ? appearance.warnings() : [];
    const key = list.map((w) => w.text).join('\n');
    if (key === lastWarnings) return;
    lastWarnings = key;
    warnList.replaceChildren(...list.map((w) => el('li', 'set-note set-note-warn', w.text)));
    setHidden(warnBox, list.length === 0);
  }

  // ---- saved themes and theme files ------------------------------------------------------------
  const themesCard = card(panel, 'Your themes',
    'Save the current colours and sizes as a named theme, switch between your themes, or share one as a small file. A theme file holds colours and sizes only; it is checked before it is used.');
  themesCard.id = 'appearance-themes-card';
  const themeList = el('ul', 'ap-theme-list');
  themeList.setAttribute('aria-label', 'Your themes');
  const themesEmpty = el('p', 'set-help', 'No saved themes yet.');
  const themesBar = el('div', 'set-buttons');
  const saveAs = button('Save current as a theme…');
  const importTheme = button('Import a theme…');
  const exportTheme = button('Export current theme…');
  themesBar.append(saveAs, importTheme, exportTheme);
  const themesNote = note(themesCard);
  themesCard.append(themeList, themesEmpty, themesBar);
  themesCard.append(themesNote);
  rows.push({ id: 'themes', label: 'Your themes', hint: 'Save, import and export themes', focus: () => saveAs.focus() });

  const savedThemes = () => (current()?.appearance?.themes ?? []);
  const currentBase = () => baseTheme(themeOf(current()), window.matchMedia?.('(prefers-color-scheme: dark)').matches ?? true);
  const currentTheme = (name) => ({ name, base: currentBase(), tokens: tokensNow() });

  async function saveTheme(item, { replace = false } = {}) {
    const others = savedThemes().filter((t) => !(replace && t.name.toLowerCase() === item.name.toLowerCase()));
    return save({ appearance: { themes: [...others, item], themeName: item.name } }, `Saved the theme “${item.name}”.`);
  }
  saveAs.addEventListener('click', async () => {
    const name = await promptDialog({
      title: 'Save as a theme', label: 'Theme name', value: freeName(current()?.appearance?.themeName || 'My theme', savedThemes().map((t) => t.name)),
      confirmLabel: 'Save', maxLength: 60,
    });
    if (!name?.trim()) return;
    const taken = savedThemes().some((t) => t.name.toLowerCase() === name.trim().toLowerCase());
    if (taken && !(await confirmDialog({ title: 'Replace the theme?', message: `A theme called “${name.trim()}” exists. Replace it with the current colours and sizes?`, confirmLabel: 'Replace' }))) return;
    await saveTheme(currentTheme(name.trim()), { replace: true });
  });
  importTheme.addEventListener('click', async () => {
    showNote(themesNote, null);
    let got;
    try {
      got = await api.appearanceImport('theme');
    } catch (err) {
      showNote(themesNote, errorText(err), 'error');
      return;
    }
    if (!got || got.cancelled) return;
    const item = got.item;
    const warn = (got.warnings ?? []).join(' ');
    const ok = await confirmDialog({
      title: `Use the theme “${item.name}”?`,
      message: `It is made on the ${choiceLabel(THEMES, item.base)} preset and changes ${Object.keys(item.tokens ?? {}).length} colours and sizes. ${warn ? `Readability: ${warn}` : 'All its text passes the readability check.'} It is also added to your themes.`,
      confirmLabel: 'Use it',
    });
    if (!ok) return;
    const name = freeName(item.name, savedThemes().map((t) => t.name));
    const themes = [...savedThemes(), { ...item, name }];
    if (await save({ theme: item.base, appearance: { tokens: item.tokens, themeName: name, themes } }, `Now using the theme “${name}”.`)) {
      if (warn) showNote(themesNote, warn, 'warn');
    }
  });
  exportTheme.addEventListener('click', async () => {
    showNote(themesNote, null);
    const name = current()?.appearance?.themeName || freeName('My theme', []);
    try {
      const r = await api.appearanceExport('theme', currentTheme(name));
      if (r?.cancelled) return;
      showNote(themesNote, `Saved ${r.name} in ${r.folder}.`, 'info');
    } catch (err) {
      showNote(themesNote, errorText(err), 'error');
    }
  });

  let themesKey = '';
  function syncThemes() {
    const list = savedThemes();
    const active = current()?.appearance?.themeName ?? '';
    const key = JSON.stringify([list, active]);
    if (key === themesKey) return;
    themesKey = key;
    setHidden(themesEmpty, list.length > 0);
    themeList.replaceChildren(...list.map((t) => {
      const li = el('li', 'ap-theme-item');
      const swatches = el('span', 'ap-swatches');
      swatches.setAttribute('aria-hidden', 'true');
      for (const tok of ['--bg', '--surface', '--text', '--accent']) {
        const sw = el('span', 'ap-swatch');
        const c = parseColour(t.tokens?.[tok]);
        if (c) sw.style.setProperty('--swatch', toHex(c));
        else sw.classList.add('is-base');
        swatches.append(sw);
      }
      const name = el('span', 'ap-theme-name', t.name);
      const meta = el('span', 'set-help', `${choiceLabel(THEMES, t.base)} · ${Object.keys(t.tokens ?? {}).length} changes${t.name === active ? ' · in use' : ''}`);
      const text = el('span', 'ap-theme-text');
      text.append(name, meta);
      const use = button(t.name === active ? 'In use' : 'Use', 'btn btn-small');
      use.disabled = t.name === active;
      use.setAttribute('aria-label', `Use the theme ${t.name}`);
      use.addEventListener('click', () => save({ theme: t.base, appearance: { tokens: t.tokens, themeName: t.name } }, `Now using the theme “${t.name}”.`));
      const exp = button('Export…', 'btn btn-small');
      exp.setAttribute('aria-label', `Export the theme ${t.name} as a file`);
      exp.addEventListener('click', async () => {
        try {
          const r = await api.appearanceExport('theme', t);
          if (!r?.cancelled) showNote(themesNote, `Saved ${r.name} in ${r.folder}.`, 'info');
        } catch (err) {
          showNote(themesNote, errorText(err), 'error');
        }
      });
      const ren = button('Rename…', 'btn btn-small');
      ren.setAttribute('aria-label', `Rename the theme ${t.name}`);
      ren.addEventListener('click', async () => {
        const next = (await promptDialog({ title: 'Rename the theme', label: 'Theme name', value: t.name, confirmLabel: 'Rename', maxLength: 60 }))?.trim();
        if (!next || next === t.name) return;
        if (savedThemes().some((x) => x !== t && x.name.toLowerCase() === next.toLowerCase())) {
          toast(`A theme called “${next}” exists already. Choose another name.`, { kind: 'error' });
          return;
        }
        const themes = savedThemes().map((x) => (x.name === t.name ? { ...x, name: next } : x));
        save({ appearance: { themes, ...(active === t.name ? { themeName: next } : {}) } }, `Renamed to “${next}”.`);
      });
      const del = button('Delete…', 'btn btn-small');
      del.setAttribute('aria-label', `Delete the theme ${t.name}`);
      del.addEventListener('click', async () => {
        if (!(await confirmDialog({ title: `Delete the theme “${t.name}”?`, message: 'Only the saved theme goes. The colours you see now stay until you change them.', confirmLabel: 'Delete', danger: true }))) return;
        save({ appearance: { themes: savedThemes().filter((x) => x.name !== t.name), ...(active === t.name ? { themeName: '' } : {}) } }, `Deleted the theme “${t.name}”.`);
      });
      const actions = el('span', 'ap-theme-actions');
      actions.append(use, exp, ren, del);
      li.append(swatches, text, actions);
      return li;
    }));
  }

  // ---- text and spacing -------------------------------------------------------------------------
  const textCard = card(panel, 'Text and spacing');
  textCard.id = 'appearance-text-card';
  const font = document.createElement('select');
  font.className = 'set-select';
  font.setAttribute('aria-label', 'Font');
  font.append(...FONTS.map(([v, l]) => new Option(l, v)));
  font.addEventListener('change', () => saveUi({ fontFamily: font.value }));
  settingRow(textCard, {
    id: 'font', label: 'Font', help: 'Fonts already on this computer; nothing is downloaded. System default is the font Observatory was designed with.',
    hint: 'The font of all text', defaultText: choiceLabel(FONTS, INTERFACE_DEFAULTS.fontFamily), control: font, focus: () => font.focus(),
    isDefault: (s) => interfaceOf(s).fontFamily === INTERFACE_DEFAULTS.fontFamily,
    reset: () => saveUi({ fontFamily: INTERFACE_DEFAULTS.fontFamily }),
    sync: (s) => {
      const v = interfaceOf(s).fontFamily;
      if (font.value !== v) font.value = v;
      font.disabled = !s;
    },
  });
  choiceRow(textCard, {
    id: 'text-size', key: 'textSize', label: 'Text size', choices: TEXT_SIZES,
    help: 'Makes all text in Observatory smaller or larger. Default grows a little by itself on large windows.', hint: 'Small, default, large or larger text',
  });
  choiceRow(textCard, {
    id: 'line-spacing', key: 'lineSpacing', label: 'Line spacing', choices: LINE_SPACINGS,
    help: 'The space between lines of text, in replies and everywhere else.', hint: 'Compact, default or relaxed lines',
  });
  choiceRow(textCard, {
    id: 'density', key: 'density', label: 'Density', choices: DENSITIES,
    help: 'Compact uses less space between things, so more fits on screen.', hint: 'Comfortable or compact spacing',
  });
  choiceRow(textCard, {
    id: 'motion', key: 'motion', label: 'Motion', choices: MOTIONS,
    help: 'Reduced stops animations and smooth scrolling, as the system’s own “reduce motion” setting does (that one always counts too).', hint: 'Reduce animations',
  });

  // ---- layout -----------------------------------------------------------------------------------
  const layoutCard = card(panel, 'Layout', 'A few fixed choices of where things go. Everything stays reachable with the keyboard.');
  layoutCard.id = 'appearance-layout-card';
  choiceRow(layoutCard, { id: 'sidebar-side', key: 'sidebarSide', label: 'Sidebar side', choices: SIDEBAR_SIDES, help: 'Which side of the window the sidebar is on.', hint: 'Sidebar on the left or right' });
  choiceRow(layoutCard, {
    id: 'sidebar-start', key: 'sidebarStart', label: 'Sidebar when Observatory starts', choices: SIDEBAR_STARTS,
    help: 'As I left it remembers whether you folded it (Ctrl+B). Takes effect the next time Observatory starts.', hint: 'Start with the sidebar open or folded',
  });
  choiceRow(layoutCard, {
    id: 'chat-width', key: 'chatWidth', label: 'Chat width', choices: CHAT_WIDTHS,
    help: 'Comfortable keeps lines short enough to read easily. Wide uses more of a large window; Full uses all of it.', hint: 'Comfortable, wide or full-width conversation',
  });
  choiceRow(layoutCard, { id: 'status-chip', key: 'statusChip', label: 'Status chip place', choices: STATUS_PLACES, help: 'Where the Local AI status sits in the top bar.', hint: 'Where the Local AI status chip sits' });
  const strip = segmented('Monitor strip', STRIP_CHOICES, (v) => {
    if (stripChoice(interfaceOf(current())) === v) return null;
    return saveUi(v === 'off' ? { monitorStrip: false } : { monitorStrip: true, stripPlace: v });
  });
  settingRow(layoutCard, {
    id: 'strip-place', label: 'Monitor strip', help: 'The slim line with GPU use, graphics memory, the model and the reply speed on the Chat page: above the messages, above the message box, or off.',
    hint: 'Monitor strip on top, at the bottom or off', defaultText: 'Off', control: strip.el,
    focus: () => strip.buttons.find((b) => b.tabIndex === 0)?.focus(),
    isDefault: (s) => !interfaceOf(s).monitorStrip && interfaceOf(s).stripPlace === INTERFACE_DEFAULTS.stripPlace,
    reset: () => saveUi({ monitorStrip: INTERFACE_DEFAULTS.monitorStrip, stripPlace: INTERFACE_DEFAULTS.stripPlace }),
    sync: (s) => strip.sync(stripChoice(interfaceOf(s)), !s),
  });
  const chipBox = el('div', 'ap-chips');
  chipBox.setAttribute('role', 'group');
  chipBox.setAttribute('aria-label', 'Message box chips');
  const chipInputs = CHIPS.map(([key, , label]) => {
    const lab = el('label', 'set-inline-switch');
    const sw = toggle(`Show the ${label} chip`, (v, input) => saveUi({ [key]: v }).then(() => {
      if (interfaceOf(current())[key] !== v) input.checked = !v;
    }));
    lab.append(sw.el, el('span', '', label));
    chipBox.append(lab);
    return [key, sw.input];
  });
  settingRow(layoutCard, {
    id: 'chips', label: 'Message box chips',
    help: 'Which controls show under the message box. Hidden ones still work from Ctrl+K and their shortcuts. The permission chip and Send always show.',
    hint: 'Show or hide attach, thinking, context, model and side chat', defaultText: 'All shown', control: chipBox,
    focus: () => chipInputs[0][1].focus(),
    isDefault: (s) => CHIPS.every(([key]) => interfaceOf(s)[key]),
    reset: () => saveUi(Object.fromEntries(CHIPS.map(([key]) => [key, true]))),
    sync: (s) => {
      for (const [key, input] of chipInputs) {
        input.checked = interfaceOf(s)[key];
        input.disabled = !s;
      }
    },
  });

  // ---- custom CSS -------------------------------------------------------------------------------
  const cssCard = card(panel, 'Custom CSS (advanced)',
    `Your own CSS rules on top of everything else. Off by default. It can't load anything: @import and url(…) are refused. If it makes Observatory hard to use, ${isLinux() ? 'start Observatory with --safe-mode' : 'hold Shift while Observatory starts (or start it with --safe-mode)'} to open it without custom CSS and custom colours.`);
  cssCard.id = 'appearance-css-card';
  const cssSwitch = toggle('Use custom CSS', async (v, input) => {
    const ok = await save({ appearance: { customCssOn: v } }, v ? 'Custom CSS is on.' : 'Custom CSS is off.');
    if (!ok) input.checked = !v;
  });
  settingRow(cssCard, {
    id: 'custom-css', label: 'Use custom CSS', help: '', hint: 'Your own CSS rules (advanced)', defaultText: 'Off', control: cssSwitch.el,
    focus: () => cssSwitch.input.focus(),
    isDefault: (s) => s?.appearance?.customCssOn !== true,
    reset: () => save({ appearance: { customCssOn: false } }),
    sync: (s) => {
      cssSwitch.input.checked = s?.appearance?.customCssOn === true;
      cssSwitch.input.disabled = !s || !s.appearance?.customCss || !appearance.cssSupported;
    },
  });
  const cssText = el('textarea', 'set-textarea ap-css');
  cssText.rows = 8;
  cssText.spellcheck = false;
  cssText.placeholder = '.msg-user .bubble { border-radius: 4px; }';
  cssText.setAttribute('aria-label', 'Custom CSS');
  const cssBar = el('div', 'set-bar');
  const cssCount = el('span', 'set-help num');
  const cssRevert = button('Undo changes');
  const cssSave = button('Save', 'btn btn-primary');
  cssBar.append(cssCount, cssRevert, cssSave);
  const cssNote = note(cssCard);
  cssCard.append(cssText, cssBar);
  cssCard.append(cssNote);
  let savedCss = null;
  const syncCssBar = () => {
    const size = cssSize(cssText.value);
    setText(cssCount, size.text);
    cssCount.classList.toggle('is-over', size.over);
    const dirty = cssText.value !== (savedCss ?? '');
    cssSave.disabled = !dirty || size.over || !current();
    setHidden(cssRevert, !dirty);
  };
  cssText.addEventListener('input', syncCssBar);
  cssRevert.addEventListener('click', () => {
    cssText.value = savedCss ?? '';
    showNote(cssNote, null);
    syncCssBar();
  });
  cssSave.addEventListener('click', async () => {
    showNote(cssNote, null);
    try {
      // Saving text that was empty turns it on, so what you wrote is what you see.
      const turnOn = !savedCss && cssText.value.trim() !== '';
      await settings.save({ appearance: { customCss: cssText.value, ...(turnOn ? { customCssOn: true } : {}) } });
      savedCss = cssText.value;
      syncCssBar();
      const problem = appearance.cssError();
      showNote(cssNote, problem ? `Saved, but the web view could not read it: ${problem}` : 'Saved.', problem ? 'warn' : 'info');
    } catch (err) {
      showNote(cssNote, errorText(err), 'error');
    }
  });
  if (!appearance.cssSupported) showNote(cssNote, 'This system’s web view can’t apply custom CSS, so it stays off here.', 'warn');
  const syncCss = (s) => {
    const text = s?.appearance?.customCss ?? '';
    if (savedCss === null || (cssText.value === savedCss && text !== savedCss)) cssText.value = text;
    savedCss = text;
    cssText.disabled = !s;
    syncCssBar();
    const safe = appearance.safe();
    if (safe.on && safe.css) showNote(cssNote, 'Safe mode: custom CSS is not applied until Observatory restarts.', 'warn');
  };
  rows.push({ id: 'custom-css-text', label: 'Custom CSS', hint: 'Write your own CSS rules', focus: () => cssText.focus() });

  // ---- reset everything -------------------------------------------------------------------------
  const resetCard = card(panel, 'Reset');
  const resetAll = button('Reset everything on this page…', 'btn btn-danger');
  resetAll.addEventListener('click', async () => {
    const ok = await confirmDialog({
      title: 'Reset all of Appearance?',
      message: 'The theme goes back to System, colours and sizes to the theme’s own, every text, spacing and layout choice to its default, and custom CSS is switched off and emptied. Your saved themes and profiles are kept.',
      confirmLabel: 'Reset everything', danger: true,
    });
    if (!ok) return;
    const ui = {};
    for (const key of ['textSize', 'density', 'chatWidth', 'fontFamily', 'lineSpacing', 'sidebarSide', 'sidebarStart', 'statusChip', 'stripPlace', 'motion', 'monitorStrip', ...CHIPS.map(([k]) => k)]) {
      ui[key] = INTERFACE_DEFAULTS[key];
    }
    await save({ theme: 'system', interface: ui, appearance: { tokens: {}, themeName: '', customCss: '', customCssOn: false } }, 'Appearance is back to its defaults.');
    appearance.preview(null);
  });
  resetCard.append(resetAll);
  rows.push({ id: 'reset-appearance', label: 'Reset all appearance settings', hint: 'Every appearance choice back to its default', focus: () => resetAll.focus() });

  function sync() {
    const s = current();
    for (const fn of syncs) fn(s);
    syncThemes();
    syncCss(s);
    syncWarnings();
  }
  appearance.onChange(() => {
    const s = current();
    // Only the colour rows and the warnings follow a preview.
    for (const fn of syncs.slice(1, 1 + MAIN_COLOURS.length)) fn(s);
    syncWarnings();
  });
  sync();

  const actions = rows.map((r) => ({
    id: `settings:appearance:${r.id}`,
    label: `Appearance: ${r.label.charAt(0).toLowerCase()}${r.label.slice(1)}`,
    hint: r.hint,
    route: 'settings',
    run: () => openTab('appearance', r.focus),
  }));
  return { sync, actions };
}
