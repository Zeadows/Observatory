// The coloured fit dot shared by the model picker and Fit to this PC. Green: fits on the
// graphics card. Amber: tight, or partly in system memory (runs, slower). Red: won't fit even
// with system memory. Grey ring: not known. Colour is never the only sign: the dot carries its
// words, and the places that use it also show them.

import { el } from './dom.js';

export function fitDot(level, words) {
  const dot = el('span', 'fit-dot');
  dot.dataset.fit = level ?? 'unknown';
  dot.setAttribute('role', 'img');
  dot.setAttribute('aria-label', words);
  dot.title = words;
  return dot;
}
