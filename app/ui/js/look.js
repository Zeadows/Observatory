// How a second window (the pop-out Monitor, the quick ask box) looks like the main one: the theme
// and text choices the main window saved last, followed when they change there (same storage).
// A second window has no settings command of its own.

import { applyCachedTheme, setThemeAttribute } from './settings/store.js';
import { applyCachedInterface } from './settings/interface.js';

export function followMainLook() {
  applyCachedTheme();
  applyCachedInterface();
  window.addEventListener('storage', (e) => {
    if (e.key === 'observatory.theme') {
      setThemeAttribute(e.newValue); // S12b: the presets too
    } else if (e.key === 'observatory.interface') {
      applyCachedInterface();
    }
  });
}
