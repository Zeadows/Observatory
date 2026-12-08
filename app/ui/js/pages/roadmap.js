// Roadmap page: the one place planned areas are listed (they never appear as navigation).

import { STATUS_LABEL, railAreas, plannedAreas } from '../areas.js';
import { svgIcon } from '../icons.js';

function row(area, detail) {
  const item = document.createElement('article');
  item.className = `roadmap-item ${area.status}`;
  item.id = `roadmap-${area.id}`;
  const icon = document.createElement('div');
  icon.className = 'roadmap-icon';
  icon.append(svgIcon(area.icon));
  const body = document.createElement('div');
  const head = document.createElement('div');
  head.className = 'roadmap-head';
  const title = document.createElement('strong');
  title.textContent = area.title;
  const badge = document.createElement('span');
  badge.className = `badge ${area.status}`;
  badge.textContent = STATUS_LABEL[area.status] ?? area.status;
  head.append(title, badge);
  const summary = document.createElement('p');
  summary.textContent = area.summary;
  body.append(head, summary);
  const meta = document.createElement('div');
  meta.className = 'roadmap-meta num';
  meta.textContent = detail;
  item.append(icon, body, meta);
  return item;
}

export function renderRoadmap() {
  document.querySelector('#roadmap-built')
    .replaceChildren(...railAreas().map((a) => row(a, 'In the side rail')));
  document.querySelector('#roadmap-planned')
    .replaceChildren(...plannedAreas().map((a) => row(a, `Phase ${a.phase}`)));
}

/** Briefly highlights one planned area (used when the palette opens the Roadmap for it). */
export function highlight(id) {
  const item = document.getElementById(`roadmap-${id}`);
  if (!item) return;
  item.scrollIntoView({ block: 'nearest' });
  item.classList.remove('flash');
  void item.offsetWidth; // restart the animation
  item.classList.add('flash');
}
