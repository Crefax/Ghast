/**
 * The glyphs of the Minecraft fonts, cut out of the game's pictures in script (shared/gui-data.ts has their layout). A
 * character that is nowhere comes from the browser's own fonts, drawn at the size the game's small unicode font has.
 */
import type { Font as FontData, GlyphSet } from '../shared/gui-data.js';
import { bitmap, over, pixels, swap, times, type Bitmap, type Painter } from './raster.js';

/** One character of a font. Sizes in font pixels (a line is 9 high) unless they say texels. */
export interface Glyph {
  /** How far the next character is. */
  advance: number;
  /** What bold adds to the advance (and how far its second copy is shifted), and how far the shadow is. */
  bold: number; shadow: number;
  /** Where the picture's left and top edges are, from the pen and from the top of the line. */
  left: number; top: number;
  /** Size of the picture in texels, and font pixels per texel. */
  w: number; h: number; unit: number;
  /** 0xAABBGGRR, `w * h`; white where the text's colour is to show. */
  px: Uint32Array;
}

/** The pages for the characters the fonts do not have (before 26.x), loaded when one of them turns up. */
export interface UnicodeSource {
  /** Per character the first and the last used column (high and low half of a byte), 0: no glyph; null: not there yet. */
  sizes: Uint8Array | null;
  /** The game rounds the width of such a character down (1.16.5), or not (1.8.9, 1.12.2). */
  whole: boolean;
  /** 16 × 16 cells; null: not there yet, `none`: there is no such page. */
  page(n: number): Bitmap | null | 'none';
}

/** A character from the browser's fonts; null: there is none. */
export type Fallback = (cp: number) => Glyph | null;

const EMPTY = new Uint32Array(0);
const space = (advance: number): Glyph => ({ advance, bold: 1, shadow: 1, left: 0, top: 0, w: 0, h: 0, unit: 1, px: EMPTY });
const SPACE = space(4), NOTHING = space(0);
/** The box for a character nobody has. */
const MISSING: Glyph = (() => {
  const px = new Uint32Array(5 * 8);
  for (let y = 0; y < 8; y++) for (let x = 0; x < 5; x++) if (x % 4 === 0 || y % 7 === 0) px[y * 5 + x] = 0xffffffff;
  return { advance: 6, bold: 1, shadow: 1, left: 0, top: 0, w: 5, h: 8, unit: 1, px };
})();

/** Characters kept per font; a server can send every character there is. */
const KEPT = 8192;

export class Font {
  private readonly cells = new Map<number, [set: GlyphSet, cell: number]>();
  private readonly spaces = new Map<number, number>();
  private readonly glyphs = new Map<number, Glyph>();
  /** For obfuscated text: the characters by their width. */
  private byWidth: Map<number, number[]> | null = null;

  /** `image`: the picture all glyph sets are cut from. */
  constructor(data: FontData, private readonly image: Bitmap, private readonly unicode: UnicodeSource | null = null, private readonly fallback: Fallback = () => null) {
    for (const [c, advance] of Object.entries(data.spaces)) this.spaces.set(c.codePointAt(0)!, advance);
    for (const set of data.sets) {
      let cell = 0;
      for (const c of set.chars) {
        const cp = c.codePointAt(0)!;
        if (cp && !this.cells.has(cp)) this.cells.set(cp, [set, cell]);
        cell++;
      }
    }
  }

  get(cp: number): Glyph {
    let g = this.glyphs.get(cp);
    if (!g) {
      g = this.make(cp);
      if (this.glyphs.size >= KEPT) this.glyphs.clear();
      this.glyphs.set(cp, g);
    }
    return g;
  }

  /** More pages are there: characters that were not may be now. */
  refresh(): void { this.glyphs.clear(); }

  /** Another character of the same width, by a number that changes: what obfuscated text shows. */
  scrambled(cp: number, seed: number): Glyph {
    const own = this.get(cp);
    if (cp === 0x20 || !own.w) return own;
    if (!this.byWidth) {
      this.byWidth = new Map();
      for (const [c, [set, cell]] of this.cells) {
        const list = this.byWidth.get(set.advance[cell]);
        if (list) list.push(c); else this.byWidth.set(set.advance[cell], [c]);
      }
    }
    const list = this.byWidth.get(Math.ceil(own.advance));
    return list ? this.get(list[hash(seed) % list.length]) : own;
  }

  private make(cp: number): Glyph {
    const advance = this.spaces.get(cp);
    if (advance !== undefined) return space(advance);
    const cell = this.cells.get(cp);
    if (cell) return this.cut(...cell);
    if (cp === 0x20) return SPACE;
    // control characters have no picture; half of a pair stands for nothing
    if (cp < 0x20 || (cp >= 0x7f && cp < 0xa0)) return NOTHING;
    if (cp >= 0xd800 && cp < 0xe000) return MISSING;
    return this.fromPage(cp) ?? this.fallback(cp) ?? MISSING;
  }

  private cut(s: GlyphSet, cell: number): Glyph {
    const X = s.x + (cell % s.columns) * s.w, Y = s.y + Math.floor(cell / s.columns) * s.h, unit = s.height / s.h;
    // (only as wide as what is in it: the advance has one more)
    const w = Math.min(s.w, Math.max(0, Math.ceil((s.advance[cell] - 1) / unit)));
    return { advance: s.advance[cell], bold: 1, shadow: 1, left: 0, top: 7 - s.ascent, w, h: s.h, unit, px: part(this.image, X, Y, w, s.h) };
  }

  private fromPage(cp: number): Glyph | null {
    const u = this.unicode, size = u?.sizes?.[cp];
    if (!u || !size) return null;
    const image = u.page(cp >> 8), first = size >> 4, w = (size & 15) + 1 - first;
    if (!image || image === 'none' || w <= 0) return null;
    const px = part(image, (cp & 15) * 16 + first, ((cp >> 4) & 15) * 16, w, 16);
    return { advance: (u.whole ? Math.floor(w / 2) : w / 2) + 1, bold: 0.5, shadow: 0.5, left: 0, top: 0, w, h: 16, unit: 0.5, px };
  }
}

function part(b: Bitmap, X: number, Y: number, w: number, h: number): Uint32Array {
  const from = pixels(b), px = new Uint32Array(w * h);
  for (let y = 0; y < h; y++) px.set(from.subarray((Y + y) * b.width + X, (Y + y) * b.width + X + w), y * w);
  return px;
}

function hash(n: number): number {
  n = Math.imul(n ^ (n >>> 15), 0x2c1b3c6d);
  n = Math.imul(n ^ (n >>> 12), 0x297a2d39);
  return (n ^ (n >>> 15)) >>> 0;
}

/**
 * One character with its line's top left corner at (x, y). Italics lean: a texel is a pixel further right for every
 * four it is higher, and stays in place four below the top of the line.
 */
export function drawGlyph(p: Painter, g: Glyph, x: number, y: number, argb: number, italic: boolean): void {
  const tint = swap(argb);
  if (!g.w || !(tint >>> 24)) return;
  const { px, scale } = p, W = p.target.width, k = scale * g.unit;
  const X0 = p.devX(x + g.left), Y0 = p.devY(y + g.top), line = p.y + y * scale;
  const cols = Math.round(g.w * k), rows = Math.round(g.h * k);
  for (let r = 0; r < rows; r++) {
    const Y = Y0 + r;
    if (Y < p.y0 || Y >= p.y1) continue;
    const from = Math.min(g.h - 1, Math.floor((r + 0.5) / k)) * g.w;
    const X = X0 + (italic ? Math.round((1 - 0.25 * ((Y + 0.5 - line) / scale)) * scale) : 0);
    for (let c = Math.max(0, p.x0 - X), end = Math.min(cols, p.x1 - X); c < end; c++) {
      const s = g.px[from + Math.min(g.w - 1, Math.floor((c + 0.5) / k))];
      if (!(s >>> 24)) continue;
      const i = Y * W + X + c;
      px[i] = over(px[i], s === 0xffffffff ? tint : times(s, tint));
    }
  }
}

/** The part of a 2D context the fallback needs (the page's canvas, a stand-in in the tests). */
export interface GlyphCanvas {
  font: string;
  measureText(s: string): { width: number };
  clearRect(x: number, y: number, w: number, h: number): void;
  fillText(s: string, x: number, y: number): void;
  getImageData(x: number, y: number, w: number, h: number): { data: Uint8ClampedArray };
}

/**
 * Characters drawn by the browser's fonts, on a canvas of at least 96 × 48 pixels that draws in white: 8 font pixels
 * high like those of the game's unicode font, 4 texels per font pixel.
 */
export function browserGlyphs(ctx: GlyphCanvas): Fallback {
  const K = 4, SIZE = 8 * K, BASE = 7 * K, W = 96, H = 48, PAD = 4;
  return (cp) => {
    const s = String.fromCodePoint(cp);
    ctx.font = `${SIZE}px "Noto Sans", "Segoe UI", system-ui, sans-serif`;
    const width = ctx.measureText(s).width;
    if (!(width > 0)) return space(0);
    ctx.clearRect(0, 0, W, H);
    ctx.fillText(s, PAD, PAD + BASE);
    const drawn = bitmap(W, H), all = pixels(drawn);
    drawn.data.set(ctx.getImageData(0, 0, W, H).data);
    let x0 = W, x1 = 0, y0 = H, y1 = 0;
    for (let y = 0; y < H; y++) {
      for (let x = 0; x < W; x++) {
        if (all[y * W + x] >>> 28) { x0 = Math.min(x0, x); x1 = Math.max(x1, x + 1); y0 = Math.min(y0, y); y1 = Math.max(y1, y + 1); }
      }
    }
    const advance = Math.max(1, Math.ceil(Math.min(width, W - 2 * PAD) / K - 0.25)) + 1;
    if (x1 <= x0) return space(advance);
    const w = x1 - x0, h = y1 - y0;
    return { advance, bold: 0.5, shadow: 0.5, left: (x0 - PAD) / K, top: (y0 - PAD) / K, w, h, unit: 1 / K, px: part(drawn, x0, y0, w, h) };
  };
}
