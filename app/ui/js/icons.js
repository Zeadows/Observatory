// Outline icons drawn from SVG path data; colours and stroke come from `svg.icon` in CSS.

const NS = 'http://www.w3.org/2000/svg';

/** An outline icon from path data (strings), styled by `svg.icon` in CSS. */
export function svgIcon(paths) {
  const svg = document.createElementNS(NS, 'svg');
  svg.setAttribute('class', 'icon');
  svg.setAttribute('viewBox', '0 0 24 24');
  svg.setAttribute('aria-hidden', 'true');
  for (const d of paths) {
    const path = document.createElementNS(NS, 'path');
    path.setAttribute('d', d);
    svg.append(path);
  }
  return svg;
}
