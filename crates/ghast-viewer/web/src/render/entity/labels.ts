/**
 * Text in the world: names over heads, text displays, signs. Every piece of text is painted once (ui/text.ts) and kept as
 * a picture on the sheets for as long as it is seen.
 */
import { LINE, type Fonts, type Line, type PaintOptions } from '../../ui/text.js';
import { WHITE, rgba, type Look } from './batch.js';
import type { Handmade } from './handmade.js';
import { copy, mat34, rotateX, rotateY, scale, translate } from './m34.js';
import type { Canvas } from './print.js';
import type { Mat34 } from './rig.js';
import type { Sheets, Tex } from './sheets.js';

/** Texels a picture can have at most to a side. */
const MOST = 512;
/** Pieces of text painted in one picture of the screen; the others wait for the next. */
const PER_FRAME = 6;

/** A painted text: `w` × `h` font pixels, `pad` of them empty around it. */
export interface Label { tex: Tex; w: number; h: number; pad: number; lines: Line[]; tick: number; options: PaintOptions }

export class Labels {
  private readonly known = new Map<string, Label>();
  private version = -1;
  private painted = 0;
  private readonly m = mat34();

  constructor(private readonly fonts: () => Fonts | null, private readonly sheets: Sheets, private readonly hand: Handmade) {}

  /** Once per picture of the screen. */
  tick(): void {
    this.painted = 0;
    const v = this.fonts()?.version ?? -1;
    if (v !== this.version) { this.version = v; this.known.clear(); }
    if (this.known.size > 512) for (const [key, l] of this.known) if (l.tex.used < this.sheets.frame - 60) this.known.delete(key);
  }

  /** The text under `key`; `lines` lays it out when it is new. Null: not now, or there is nothing to see. */
  get(key: string, lines: (f: Fonts) => Line[], options: PaintOptions = {}): Label | null {
    const fonts = this.fonts();
    if (!fonts) return null;
    let l = this.known.get(key);
    // (thrown out while nobody looked)
    if (l && !l.tex.ready) { this.known.delete(key); l = undefined; }
    if (!l) {
      if (this.painted >= PER_FRAME) return null;
      l = { tex: null as unknown as Tex, w: 0, h: 0, pad: options.pad ?? 1, lines: lines(fonts), tick: fonts.tick, options };
      this.paint(fonts, key, l);
      this.known.set(key, l);
    } else if (l.tick !== fonts.tick && l.lines.some((x) => x.animated) && this.painted < PER_FRAME) { l.tick = fonts.tick; this.paint(fonts, key, l); }
    l.tex.used = this.sheets.frame;
    return l.lines.length ? l : null;
  }

  private paint(fonts: Fonts, key: string, l: Label): void {
    this.painted++;
    let p = fonts.paint(l.lines, l.options);
    if (p.scale > 1 && (p.width > MOST || p.height > MOST)) p = fonts.paint(l.lines, { ...l.options, scale: 1 });
    l.w = p.width / p.scale; l.h = p.height / p.scale;
    const w = Math.min(MOST, p.width), h = Math.min(MOST, p.height), px = new ImageData(w, h);
    for (let y = 0; y < h; y++) px.data.set(p.data.subarray(y * p.width * 4, (y * p.width + w) * 4), y * w * 4);
    l.w *= w / p.width; l.h *= h / p.height;
    l.tex = this.sheets.keyed(`text ${this.version} ${key}`, () => { const t = this.sheets.take(w, h); t.blended = true; return t; });
    this.sheets.fill(l.tex, px);
  }

  // ---- drawing; `m`: font pixels, y down

  /** The text with its corner (without the empty rim) at x, y. */
  text(c: Canvas, l: Label, m: Mat34, x: number, y: number, look: Look, tint = WHITE, order = 1): void {
    c.tint = tint;
    c.put(this.hand.page(), c.at(scale(translate(copy(this.m, m), x - l.pad, y - l.pad, 0), l.w, l.h, 1)), l.tex, look, order);
    c.tint = WHITE;
  }

  /** A field of colour. `argb`: 0xAARRGGBB. */
  field(c: Canvas, m: Mat34, x0: number, y0: number, x1: number, y1: number, argb: number, look: Look): void {
    c.tint = rgba(argb & 0xffffff, (argb >>> 24) / 255);
    c.put(this.hand.page(), c.at(scale(translate(copy(this.m, m), x0, y0, 0), x1 - x0, y1 - y0, 1)), this.sheets.white, look, 0);
    c.tint = WHITE;
  }

  /**
   * A name above a point, turned to the camera. `through`: also seen, paler, behind walls; else only pale where it can be
   * seen (a sneaking player's). `size`: blocks per pixel of the font.
   */
  name(c: Canvas, l: Label, x: number, y: number, z: number, yaw: number, pitch: number, through: boolean, size = 0.025): void {
    const m = mat34(), w = l.w - 2 * l.pad, left = -Math.floor(w / 2);
    translate(m, x, y, z); rotateY(m, yaw); rotateX(m, pitch); scale(m, size, -size, size);
    const first: Look = through ? 'behind' : 'text';
    this.field(c, m, left - 1, -1, left + w, LINE, 0x40000000, first);
    this.text(c, l, m, left, 0, first, rgba(0xffffff, 0.5));
    if (through) this.text(c, l, m, left, 0, 'text');
  }
}
