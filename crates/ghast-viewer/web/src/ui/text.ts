/**
 * Text in the game's fonts: how wide it is, where its lines break, and its pixels. One renderer for the HUD and the
 * screens (into a `Painter`) and for what hangs in the world (`paint`: a picture for a texture).
 */
import type { Text } from '../shared/protocol2.js';
import { MAX_CHARS, PLAIN, resolve, type Inline, type Run, type Style, type Translate } from './components.js';
import { Font, drawGlyph, type Glyph } from './font.js';
import { Painter, bitmap, withAlpha, type Bitmap } from './raster.js';

/** Height of a line in font pixels. */
export const LINE = 9;

/** Until the data is there: every character is a box. */
const NO_FONT = new Font({ spaces: {}, sets: [] }, bitmap(1, 1));

export interface Line {
  runs: Run[];
  /** Font pixels. */
  width: number;
  /** Some of it has texels smaller than a font pixel, or leans: draw it at scale 2 or more. */
  fine: boolean;
  /** Obfuscated text: another picture in every tick. */
  animated: boolean;
  /** It goes on with the line before, which was too long. */
  wrapped: boolean;
}

/** Part of a picture that stands in a line of text (8×8 font pixels); several lie over each other. */
export interface InlinePicture { image: Bitmap; x: number; y: number; w: number; h: number }
export type InlineSource = (what: Inline) => readonly InlinePicture[];

export interface DrawOptions {
  /** 0xAARRGGBB of text without a colour of its own; its alpha is that of the whole text. Default white. */
  color?: number;
  /** Default true. */
  shadow?: boolean;
  /** 0xRRGGBB: every run in this colour, whatever its own. */
  force?: number;
}

export interface LayoutOptions {
  /** Font pixels; default: lines break at line feeds only. */
  maxWidth?: number;
  /** Default 100. */
  maxLines?: number;
  /** What the text's own style builds on. */
  style?: Style;
  /** Characters looked at (default `MAX_CHARS`): for a line that is as wide as the screen at most. */
  chars?: number;
}

/** Characters of a line that is not broken: more than any screen shows, and little enough to draw in every tick. */
export const LINE_CHARS = 512;

export interface PaintOptions {
  /** Texels per font pixel; default 1, 2 where a line is `fine`. */
  scale?: number;
  /** 0xRRGGBB of text without a colour of its own, default white. */
  color?: number;
  /** Default false. */
  shadow?: boolean;
  /** 0xRRGGBB around every letter (a glowing sign). */
  outline?: number;
  /** Default `center`. */
  align?: 'left' | 'center' | 'right';
  /** Font pixels from line to line, default 9. */
  lineHeight?: number;
  /** 0xAARRGGBB behind all of it. */
  background?: number;
  /** Font pixels around the text, default 1. */
  pad?: number;
}

export class Fonts {
  /** Another number when the fonts or the language changed: pictures made before are out of date. */
  version = 0;
  /** The client tick: which letters obfuscated text shows. */
  tick = 0;
  private fonts = new Map<string, Font>();
  private base = NO_FONT;
  private words: Translate = () => undefined;
  private inline: InlineSource = () => [];

  /** `fonts` by id without `minecraft:`; `default` is the one for everything that names none. */
  set(fonts: Map<string, Font>, words: Translate, inline?: InlineSource): void {
    this.fonts = fonts;
    this.base = fonts.get('default') ?? NO_FONT;
    this.words = words;
    if (inline) this.inline = inline;
    this.version++;
  }

  /** Characters that were not there have been loaded. */
  refresh(): void {
    for (const f of this.fonts.values()) f.refresh();
    this.version++;
  }

  /** A translation of the session's version. */
  readonly lang: Translate = (key) => this.words(key);

  /** A component's runs. */
  runs(t: Text | undefined, style: Style = PLAIN, chars = MAX_CHARS): Run[] { return resolve(t, this.lang, style, chars); }

  private font(s: Style): Font { return (s.font !== null && this.fonts.get(s.font)) || this.base; }

  private advance(cp: number, run: Run): number {
    if (run.inline) return 8;
    const g = this.font(run.style).get(cp);
    return run.style.bold ? g.advance + g.bold : g.advance;
  }

  /** Font pixels, rounded up as the game does. */
  width(t: string | Run[]): number {
    let w = 0;
    if (typeof t === 'string') { for (const c of t) w += this.base.get(c.codePointAt(0)!).advance; } else {
      for (const run of t) for (const c of run.text) w += this.advance(c.codePointAt(0)!, run);
    }
    return Math.ceil(w);
  }

  private line(runs: Run[]): Line {
    let fine = false, animated = false;
    for (const r of runs) {
      fine ||= r.style.italic;
      animated ||= r.style.obfuscated;
      if (!fine && !r.inline) for (const c of r.text) if (this.font(r.style).get(c.codePointAt(0)!).unit < 1) { fine = true; break; }
    }
    return { runs, width: this.width(runs), fine, animated, wrapped: false };
  }

  /** Breaks at line feeds, and where it is wider than `maxWidth`: at the last space, else in the middle of the word. */
  wrap(runs: Run[], maxWidth = Infinity, maxLines = 100): Line[] {
    const cps: number[] = [], of: number[] = [];
    runs.forEach((r, i) => { for (const c of r.text) { cps.push(c.codePointAt(0)!); of.push(i); } });
    const cut = (from: number, to: number): Line => {
      const out: Run[] = [];
      for (let i = from; i < to;) {
        const run = runs[of[i]];
        let text = '';
        const first = of[i];
        for (; i < to && of[i] === first; i++) text += String.fromCodePoint(cps[i]);
        out.push({ ...run, text });
      }
      return this.line(out);
    };
    const lines: Line[] = [], n = cps.length;
    let from = 0, wrapped = false;
    while (lines.length < maxLines) {
      let width = 0, space = -1, seen = false, end = -1, skip = 0;
      for (let i = from; i < n; i++) {
        const cp = cps[i];
        if (cp === 10) { end = i; skip = 1; break; }
        if (cp === 32) space = i;
        const a = this.advance(cp, runs[of[i]]);
        width += a;
        if (seen && width > maxWidth) {
          if (space >= 0) { end = space; skip = 1; } else end = i;
          break;
        }
        seen ||= a !== 0;
      }
      if (end < 0) {
        // the rest fits; nothing is left after a full line, an empty line after a line feed
        if (from < n || (from > 0 && cps[from - 1] === 10)) lines.push({ ...cut(from, n), wrapped });
        break;
      }
      lines.push({ ...cut(from, end), wrapped });
      wrapped = cps[end] !== 10;
      from = end + skip;
    }
    return lines;
  }

  /** A component's lines. */
  layout(t: Text | undefined, o: LayoutOptions = {}): Line[] { return this.wrap(this.runs(t, o.style, o.chars), o.maxWidth, o.maxLines); }

  /** The first line of a component, for where the game does not break it; undefined: it is empty. */
  single(t: Text | undefined): Line | undefined { return this.layout(t, { maxLines: 1, chars: LINE_CHARS })[0]; }

  /** Runs that fit into `maxWidth`; `...` where something was left out. */
  fit(runs: Run[], maxWidth: number): Run[] {
    if (this.width(runs) <= maxWidth) return runs;
    const out: Run[] = [], room = maxWidth - this.width('...');
    let w = 0;
    for (const run of runs) {
      let text = '';
      for (const c of run.text) {
        w += this.advance(c.codePointAt(0)!, run);
        if (w > room) { out.push({ ...run, text }, { text: '...', style: runs[0].style }); return out; }
        text += c;
      }
      out.push(run);
    }
    return out;
  }

  /** Draws one line with its top left corner at (x, y), and returns the pen's x behind it. */
  draw(p: Painter, t: string | Run[], x: number, y: number, o: DrawOptions = {}): number {
    const base = o.color ?? 0xffffffff, alpha = base >>> 24;
    if (typeof t === 'string') t = [{ text: t, style: PLAIN }];
    const effects: Array<[from: number, to: number, y: number, color: number, shadow: number, off: number]> = [];
    let n = 0;
    for (const run of t) {
      const s = run.style, font = this.font(s), from = x;
      const rgb = o.force ?? s.color, color = rgb === null ? base : ((alpha << 24) | rgb) >>> 0;
      let shadow = 0;
      if (s.shadow !== null && o.force === undefined) shadow = alpha === 255 ? s.shadow : withAlpha(s.shadow, ((s.shadow >>> 24) * alpha) / 65025);
      else if (o.shadow !== false) shadow = ((color & 0xff000000) | ((color >>> 2) & 0x3f3f3f)) >>> 0;
      let off = 1;
      for (const c of run.text) {
        n++;
        if (run.inline) { this.drawInline(p, run.inline, x, y, color, shadow); x += 8; continue; }
        const cp = c.codePointAt(0)!, own = font.get(cp);
        const g: Glyph = s.obfuscated ? font.scrambled(cp, this.tick * 7919 + n * 31) : own;
        off = g.shadow;
        if (shadow >>> 24) {
          drawGlyph(p, g, x + off, y + off, shadow, s.italic);
          if (s.bold) drawGlyph(p, g, x + off + g.bold, y + off, shadow, s.italic);
        }
        drawGlyph(p, g, x, y, color, s.italic);
        if (s.bold) drawGlyph(p, g, x + g.bold, y, color, s.italic);
        x += s.bold ? own.advance + own.bold : own.advance;
      }
      if (s.strikethrough) effects.push([from - 1, x, y + 3.5, color, shadow, off]);
      if (s.underlined) effects.push([from - 1, x, y + 8, color, shadow, off]);
    }
    for (const [from, to, top, color, shadow, off] of effects) {
      p.fill(from + off, top + off, to + off, top + 1 + off, shadow);
      p.fill(from, top, to, top + 1, color);
    }
    return x;
  }

  private drawInline(p: Painter, what: Inline, x: number, y: number, color: number, shadow: number): void {
    const parts = this.inline(what);
    for (const [c, d] of [[shadow, 1], [color, 0]]) {
      if (c >>> 24) for (const i of parts) p.blit(i.image, i.x, i.y, i.w, i.h, x + d, y - 1 + d, 8, 8, c);
    }
  }

  /** The lines as one picture, straight alpha, rows from the top. Its size in font pixels is `width / scale`, `height / scale`. */
  paint(lines: Line[], o: PaintOptions = {}): Bitmap & { scale: number } {
    const scale = o.scale ?? (lines.some(l => l.fine) ? 2 : 1), pad = o.pad ?? 1, step = o.lineHeight ?? LINE;
    const w = Math.max(0, ...lines.map(l => l.width)), h = lines.length ? (lines.length - 1) * step + LINE : 0;
    const out = bitmap(Math.max(1, Math.ceil((w + 2 * pad) * scale)), Math.max(1, Math.ceil((h + 2 * pad) * scale)));
    const p = new Painter(out, scale, pad * scale, pad * scale);
    if (o.background) p.fill(-pad, -pad, w + pad, h + pad, o.background);
    const color = (0xff000000 | (o.color ?? 0xffffff)) >>> 0;
    lines.forEach((l, i) => {
      // the game centres in whole pixels
      const x = o.align === 'left' ? 0 : o.align === 'right' ? w - l.width : Math.floor((w - l.width) / 2), y = i * step;
      if (o.outline !== undefined) {
        const bare = l.runs.map(r => ({ ...r, style: { ...r.style, underlined: false, strikethrough: false, shadow: null } }));
        for (let dy = -1; dy <= 1; dy++) for (let dx = -1; dx <= 1; dx++) if (dx || dy) this.draw(p, bare, x + dx, y + dy, { shadow: false, force: o.outline });
      }
      this.draw(p, l.runs, x, y, { color, shadow: o.shadow ?? false });
    });
    return Object.assign(out, { scale });
  }
}
