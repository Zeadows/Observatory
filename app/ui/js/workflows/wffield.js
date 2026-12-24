// The settings drawn inside a box. Each is one rounded field: words of several lines, or a row
// with its name on the left and its value on the right. Clicking opens a real control over it
// (wfinline.js); here they are only measured and drawn, so hundreds of boxes stay smooth.

import { settingValue, slotsOf } from './wfdoc.js';
import { clipLine, lightMarkdown, wrapLines } from './wftext.js';
import { fadeColour } from './wftheme.js';

export const FIELD_PAD = 12;
const ROW = 26;
const GAP = 6;
const LINE = 18;
const TEXT_PAD = 8;
const CAPTION = 17;
const MIN_LINES = 3;
const MOST_LINES = 12;
export const FIELD_TEXT_PX = 13;
const SMALL_PX = 11.5;

const NUMERIC = new Set(['number', 'slider']);

/** A number as a field shows it: no more digits than its step has, and no rounding noise. */
export function numberText(setting, value) {
  const step = String(setting.step ?? 1);
  const digits = step.includes('.') ? step.split('.')[1].length : 0;
  return String(Number(value.toFixed(Math.max(digits, Number.isInteger(value) ? 0 : 4))));
}

/** `value` moved by some steps, within the setting's limits and without rounding noise. */
export function stepNumber(setting, value, steps) {
  const step = setting.step || 1;
  const digits = (String(step).split('.')[1] ?? '').length;
  const next = Number((value + steps * step).toFixed(Math.max(digits, (String(value).split('.')[1] ?? '').length)));
  return Math.min(setting.max, Math.max(setting.min, next));
}

export class WfField {
  /** `setting` is one of the catalogue, or { id: 'shown', field: 'shown' } for what a Show box shows. */
  constructor(node, setting, { caption = true } = {}) {
    this.node = node;
    this.setting = setting;
    this.name = setting.id;
    this.type = 'wf-field';
    this.caption = caption;
    this.y = 0;
    this.last_y = 0;
    this.computedHeight = ROW;
    this.wrapped = null;
  }

  get tall() { return this.setting.field === 'text' || this.setting.field === 'shown'; }

  /** Numbers are dragged; dragging anything else moves the box. */
  get dragged() { return NUMERIC.has(this.setting.field); }

  /** The library calls this for a press on a field that takes the drag for itself. */
  onPointerDown(pointer) { return this.node.env.pressNumber(pointer, this.node, this); }

  get value() { return settingValue(this.setting, this.node.box.settings); }

  /** The rectangle of the field itself, inside the box. */
  rect() {
    const top = this.tall && this.caption ? CAPTION : 0;
    return { x: FIELD_PAD, y: this.y + top, w: this.node.size[0] - 2 * FIELD_PAD, h: this.computedHeight - GAP - top };
  }

  lines(width, most) {
    const { env } = this.node;
    const shown = this.setting.field === 'shown' ? env.shownOf(this.node.id) : null;
    const text = shown ? shown.text : this.setting.field === 'shown' ? '' : this.value;
    const as = shown?.as ?? 'plain';
    const old = this.wrapped;
    if (old && old.text === text && old.as === as && old.width === width && old.most >= most && old.look === env.look) return old;
    const measure = env.measure(`${FIELD_TEXT_PX}px ${env.palette.font}`);
    let lines = [];
    let cut = false;
    if (as === 'markdown') {
      const mono = env.measure(`${FIELD_TEXT_PX - 1}px ${env.palette.mono}`);
      const bold = env.measure(`600 ${FIELD_TEXT_PX}px ${env.palette.font}`);
      for (const line of lightMarkdown(text, most + 1)) {
        const room = width - line.indent * 14;
        const part = wrapLines(line.text, room, line.style === 'code' ? mono : line.style === 'head' ? bold : measure, most - lines.length);
        lines.push(...part.lines.map((t) => ({ ...line, text: t })));
        cut ||= part.cut;
      }
    } else {
      const part = wrapLines(text, width, measure, most);
      lines = part.lines.map((t) => ({ text: t, style: 'plain', indent: 0 }));
      cut = part.cut;
    }
    this.wrapped = { text, as, width, most, look: env.look, lines, cut };
    return this.wrapped;
  }

  /** { min, natural }: its smallest height, and the one that shows its words. */
  heights(width) {
    if (!this.tall) return { min: ROW + GAP, natural: ROW + GAP };
    const extra = (this.caption ? CAPTION : 0) + 2 * TEXT_PAD + GAP - 4;
    const { lines } = this.lines(width - 2 * FIELD_PAD - 2 * TEXT_PAD, MOST_LINES);
    const n = Math.min(MOST_LINES, Math.max(MIN_LINES, lines.length));
    return { min: MIN_LINES * LINE + extra, natural: n * LINE + extra };
  }

  draw(ctx) {
    const { env } = this.node;
    const P = env.palette;
    const { x, y, w, h } = this.rect();
    const hot = this.node.mouseOver && env.hoverField === this;
    if (this.tall && this.caption) {
      ctx.font = `${SMALL_PX}px ${P.font}`;
      ctx.fillStyle = P.muted;
      ctx.textAlign = 'left';
      ctx.fillText(this.setting.label, x + 1, this.y + 11);
    }
    ctx.beginPath();
    ctx.roundRect(x, y, w, h, this.tall ? 6 : ROW / 2);
    ctx.fillStyle = P.field;
    ctx.fill();
    if (this.setting.field === 'slider') this.drawFill(ctx, x, y, w, h, P);
    ctx.lineWidth = 1;
    ctx.strokeStyle = hot ? P.muted : P.fieldLine;
    ctx.stroke();
    if (this.tall) this.drawText(ctx, x, y, w, h, P);
    else this.drawRow(ctx, x, y, w, h, P);
  }

  drawFill(ctx, x, y, w, h, P) {
    const { min, max } = this.setting;
    const share = (this.value - min) / (max - min || 1);
    ctx.save();
    ctx.clip();
    ctx.fillStyle = fadeColour(P.accent, 0.25);
    ctx.fillRect(x, y, w * share, h);
    ctx.restore();
    ctx.beginPath();
    ctx.roundRect(x, y, w, h, ROW / 2);
  }

  drawText(ctx, x, y, w, h, P) {
    const { env } = this.node;
    const most = Math.max(1, Math.floor((h - 2 * TEXT_PAD + 4) / LINE));
    const { lines, cut } = this.lines(w - 2 * TEXT_PAD, Math.max(most, MOST_LINES));
    ctx.textAlign = 'left';
    const left = x + TEXT_PAD;
    let base = y + TEXT_PAD + 11;
    if (!lines.length || (lines.length === 1 && !lines[0].text)) {
      ctx.font = `${FIELD_TEXT_PX}px ${P.font}`;
      ctx.fillStyle = P.muted;
      const hint = this.setting.field === 'shown' ? env.shownHint(this.node.id) : this.setting.hint || '';
      ctx.fillText(clipLine(hint, w - 2 * TEXT_PAD, env.measure(ctx.font)), left, base);
      return;
    }
    const more = cut || lines.length > most;
    lines.slice(0, most).forEach((line, i) => {
      const at = left + line.indent * 14;
      ctx.font = line.style === 'code' ? `${FIELD_TEXT_PX - 1}px ${P.mono}`
        : `${line.style === 'head' ? '600 ' : ''}${FIELD_TEXT_PX}px ${P.font}`;
      ctx.fillStyle = line.style === 'quote' ? P.muted : line.style === 'code' ? P.text2 : P.text;
      let { text } = line;
      if (more && i === most - 1) text = clipLine(`${text}  …`, w - 2 * TEXT_PAD, env.measure(ctx.font));
      if (this.node.slotted && text.includes('{{')) this.drawSlotted(ctx, text, at, base, P);
      else ctx.fillText(text, at, base);
      base += LINE;
    });
  }

  /** A line with its {{names}} in the accent colour. */
  drawSlotted(ctx, text, x, y, P) {
    let at = 0;
    let left = x;
    const put = (part, colour) => {
      if (!part) return;
      ctx.fillStyle = colour;
      ctx.fillText(part, left, y);
      left += ctx.measureText(part).width;
    };
    for (const slot of slotsOf(text)) {
      put(text.slice(at, slot.start), P.text);
      put(text.slice(slot.start, slot.end), P.accent);
      at = slot.end;
    }
    put(text.slice(at), P.text);
  }

  drawRow(ctx, x, y, w, h, P) {
    const { env } = this.node;
    const { setting } = this;
    const mid = y + h / 2 + 4.5;
    const font = `${FIELD_TEXT_PX - 0.5}px ${P.font}`;
    const measure = env.measure(font);
    const arrows = setting.field === 'number';
    let left = x + 12;
    let right = x + w - 12;
    ctx.font = font;
    if (arrows) {
      ctx.fillStyle = P.muted;
      chevron(ctx, x + 11, y + h / 2, -1);
      chevron(ctx, x + w - 11, y + h / 2, 1);
      left += 10;
      right -= 10;
    }
    if (setting.field === 'toggle') {
      this.drawSwitch(ctx, right - 28, y + (h - 16) / 2, P);
      right -= 36;
    } else if (setting.field === 'choice' || setting.field === 'model' || setting.field === 'collections' || setting.field === 'chat') {
      ctx.strokeStyle = P.muted;
      ctx.lineWidth = 1.5;
      ctx.beginPath();
      ctx.moveTo(right - 8, y + h / 2 - 2);
      ctx.lineTo(right - 4, y + h / 2 + 2);
      ctx.lineTo(right, y + h / 2 - 2);
      ctx.stroke();
      right -= 15;
    }
    const room = right - left;
    const label = clipLine(setting.label, Math.max(30, room * 0.6), measure);
    ctx.textAlign = 'left';
    ctx.fillStyle = P.muted;
    ctx.fillText(label, left, mid);
    if (setting.field === 'toggle') return;
    const shown = env.describe(this.node, setting, this.value);
    ctx.textAlign = 'right';
    ctx.fillStyle = shown.missing ? P.warn : shown.quiet ? P.muted : P.text;
    ctx.fillText(clipLine(shown.text, room - measure(label) - 10, measure), right, mid);
    ctx.textAlign = 'left';
  }

  drawSwitch(ctx, x, y, P) {
    const on = this.value;
    ctx.beginPath();
    ctx.roundRect(x, y, 28, 16, 8);
    ctx.fillStyle = on ? P.accent : P.field;
    ctx.fill();
    ctx.lineWidth = 1;
    ctx.strokeStyle = on ? P.accent : P.muted;
    ctx.stroke();
    ctx.beginPath();
    ctx.arc(x + (on ? 20 : 8), y + 8, 5, 0, Math.PI * 2);
    ctx.fillStyle = on ? P.onAccent : P.muted;
    ctx.fill();
  }
}

function chevron(ctx, x, y, dir) {
  ctx.beginPath();
  ctx.moveTo(x + 3 * dir, y);
  ctx.lineTo(x - 2 * dir, y - 4);
  ctx.lineTo(x - 2 * dir, y + 4);
  ctx.closePath();
  ctx.fill();
}
