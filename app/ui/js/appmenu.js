import { $, el } from './dom.js';
import { pages } from './areas.js';
import { currentPage, navigate, runAction } from './shell.js';
import { interfaceOf, TEXT_SIZES } from './settings/interfacefmt.js';
import { toast } from './chat/dialog.js';
import { errorText } from './chat/chatfmt.js';

export function startAppMenu(settings) {
  const root = $('#app-menu');
  const fail = (err) => toast(errorText(err), { kind: 'error' });
  const textSize = (direction) => {
    const current = TEXT_SIZES.findIndex(([id]) => id === interfaceOf(settings.current).textSize);
    const next = direction ? TEXT_SIZES[Math.max(0, Math.min(TEXT_SIZES.length - 1, current + direction))][0] : 'default';
    if (settings.current && next !== interfaceOf(settings.current).textSize) {
      settings.save({ interface: { textSize: next } }).catch(fail);
    }
  };
  const preferences = () => navigate('settings');
  const find = () => runAction(currentPage() === 'settings' ? 'settings:search' : 'chat:find');
  const menus = [
    ['File', () => [
      ['New chat', 'Ctrl+Shift+O', () => runAction('chat:new')],
      ['Export chat…', '', () => runAction('chat:export')],
      ['Settings', 'Ctrl+,', preferences],
      ['Quit Observatory', '', () => runAction('app:quit')],
    ]],
    ['Edit', () => [
      [currentPage() === 'settings' ? 'Find in Settings' : 'Find in chat', 'Ctrl+F', find],
      ['Search all chats', 'Ctrl+Shift+F', () => runAction('chat:search-all')],
    ]],
    ['View', () => [
      ['Larger text', 'Ctrl+=', () => textSize(1)],
      ['Smaller text', 'Ctrl+-', () => textSize(-1)],
      ['Reset text size', 'Ctrl+0', () => textSize(0)],
      ['Fold or show sidebar', 'Ctrl+B', () => $('#sidebar-toggle').click()],
    ]],
    ['Go', () => pages(interfaceOf(settings.current).showLabs).map(({ id, title }) => [title, '', () => navigate(id)])],
    ['Help', () => [
      ['Documentation', '', () => settings.api.openExternal('https://github.com/Zeadows/Observatory/blob/main/docs/ARCHITECTURE.md').catch(fail)],
      ['Keyboard shortcuts', '', () => runAction('help:shortcuts')],
      ['Check for updates', '', () => runAction('updates:check')],
      ['About Observatory', '', () => runAction('help:about')],
    ]],
  ];
  root.setAttribute('role', 'menubar');
  const popup = el('div', 'app-menu-popup');
  popup.id = 'app-menu-popup';
  popup.setAttribute('role', 'menu');
  popup.hidden = true;
  const triggers = menus.map(([name], index) => {
    const trigger = el('button', 'app-menu-trigger', name);
    trigger.type = 'button';
    trigger.setAttribute('role', 'menuitem');
    trigger.setAttribute('aria-haspopup', 'menu');
    trigger.setAttribute('aria-expanded', 'false');
    trigger.setAttribute('aria-controls', popup.id);
    trigger.tabIndex = index === 0 ? 0 : -1;
    trigger.addEventListener('click', () => {
      if (opened === index) {
        previousFocus = null;
        close(true);
      } else open(index);
    });
    root.append(trigger);
    return trigger;
  });
  root.append(popup);
  root.hidden = false;

  let opened = -1;
  let previousFocus = null;
  function focusTrigger(index) {
    for (const [i, trigger] of triggers.entries()) trigger.tabIndex = i === index ? 0 : -1;
    triggers[index].focus();
  }
  function close(returnFocus = false) {
    if (opened < 0) return;
    const index = opened;
    opened = -1;
    popup.hidden = true;
    triggers[index].setAttribute('aria-expanded', 'false');
    if (returnFocus) focusTrigger(index);
  }
  function open(index, last = false) {
    close();
    opened = index;
    const trigger = triggers[index];
    trigger.setAttribute('aria-expanded', 'true');
    popup.setAttribute('aria-label', trigger.textContent);
    popup.replaceChildren(...menus[index][1]().map(([label, keys, run]) => {
      const item = el('button', 'app-menu-item');
      item.type = 'button';
      item.tabIndex = -1;
      item.setAttribute('role', 'menuitem');
      item.append(el('span', '', label));
      if (keys) item.append(el('kbd', '', keys));
      item.addEventListener('click', () => {
        previousFocus = null;
        close(true);
        run();
      });
      return item;
    }));
    popup.style.insetInlineStart = trigger.offsetLeft + 'px';
    popup.hidden = false;
    (last ? popup.lastElementChild : popup.firstElementChild)?.focus();
  }
  function exit(index) {
    const saved = previousFocus;
    previousFocus = null;
    close();
    if (saved?.isConnected && saved !== document.body) saved.focus();
    if (index >= 0 && (document.activeElement !== saved || saved === document.body)) {
      focusTrigger(index);
    }
  }

  function dismiss() {
    previousFocus = null;
    close();
  }

  root.addEventListener('keydown', (event) => {
    const index = opened >= 0 ? opened : triggers.indexOf(document.activeElement);
    if (index < 0) return;
    const move = event.key === 'ArrowRight' ? 1 : event.key === 'ArrowLeft' ? -1 : 0;
    if (move) {
      const next = (index + move + triggers.length) % triggers.length;
      if (opened < 0) focusTrigger(next);
      else open(next);
    } else if (event.key === 'Escape') {
      if (opened >= 0) close(true);
      else exit(index);
      event.stopPropagation();
    } else if (event.key === 'Tab') {
      previousFocus = null;
      close(true);
      return;
    } else if (event.key === 'Home' || event.key === 'End') {
      if (opened < 0) focusTrigger(event.key === 'Home' ? 0 : triggers.length - 1);
      else (event.key === 'Home' ? popup.firstElementChild : popup.lastElementChild).focus();
    } else if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      const backwards = event.key === 'ArrowUp';
      if (opened < 0) open(index, backwards);
      else {
        const item = document.activeElement;
        const next = backwards ? item.previousElementSibling ?? popup.lastElementChild : item.nextElementSibling ?? popup.firstElementChild;
        next.focus();
      }
    } else return;
    event.preventDefault();
  });
  root.addEventListener('focusout', (event) => {
    if (event.relatedTarget && !root.contains(event.relatedTarget)) dismiss();
  });
  document.addEventListener('pointerdown', (event) => {
    if (!root.contains(event.target)) dismiss();
  });
  document.addEventListener('keydown', (event) => {
    if (event.defaultPrevented || event.isComposing || document.querySelector('dialog[open]')) return;
    if (event.key === 'F10' && !event.shiftKey && !event.altKey && !event.ctrlKey) {
      if (root.contains(document.activeElement)) {
        exit(opened >= 0 ? opened : triggers.indexOf(document.activeElement));
      } else {
        previousFocus = document.activeElement;
        focusTrigger(0);
      }
    } else if (event.ctrlKey && !event.shiftKey && !event.altKey && !event.metaKey) {
      if (event.key === ',') preferences();
      else if (event.key === '=' || event.key === '+') textSize(1);
      else if (event.key === '-') textSize(-1);
      else if (event.key === '0') textSize(0);
      else if (event.key.toLowerCase() === 'f' && !['chat', 'settings'].includes(currentPage())) find();
      else return;
    } else return;
    event.preventDefault();
  });
}
