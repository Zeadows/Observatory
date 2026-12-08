// A small "Default: X · Reset" line for a settings row: says what the default is and puts the
// setting back with one click. Reset is shown only while the setting differs from its default.

import { el, setText, setHidden } from '../dom.js';
import { button } from './ui.js';

/**
 * `label`: the setting's name (for the button's accessible name). `defaultText`: what the
 * default reads as ("Default", "On"). `onReset`: async; puts the default back.
 * Returns { el, sync(isDefault) }; place `el` under the row's label.
 */
export function resetLine(label, defaultText, onReset) {
  const line = el('div', 'reset-line');
  const text = el('span', 'reset-default', `Default: ${defaultText}`);
  const reset = button('Reset', 'btn-link reset-btn');
  reset.setAttribute('aria-label', `Reset ${label} to its default (${defaultText})`);
  reset.title = `Back to ${defaultText}`;
  reset.addEventListener('click', async () => {
    reset.disabled = true;
    try {
      await onReset();
    } finally {
      reset.disabled = false;
    }
  });
  line.append(text, reset);
  return {
    el: line,
    sync(isDefault) {
      setHidden(reset, Boolean(isDefault));
      setText(text, isDefault ? `Default: ${defaultText} (in use)` : `Default: ${defaultText}`);
    },
  };
}
