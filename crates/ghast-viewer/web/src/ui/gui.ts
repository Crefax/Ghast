/**
 * What every part of the 2D side shares: the GUI scale, the sprites of the session's version, and the contract of a
 * panel. Nothing here needs a browser; ui.ts puts the panels on the page.
 */
import type { GuiFile, GuiSprite } from '../shared/gui-data.js';
import type { Icons } from './icons.js';
import type { BotInfo } from './panels/cards.js';
import type { Painter, Bitmap } from './raster.js';
import type { PanelState } from './state.js';
import type { Switches } from './switches.js';
import type { Fonts } from './text.js';

/**
 * Screen pixels per GUI pixel, as the game's "auto": the largest that leaves 320 × 240. `wanted`: a fixed scale, which
 * is made smaller where it does not fit; 0: auto.
 */
export function guiScale(width: number, height: number, wanted = 0): number {
  const fits = Math.max(1, Math.floor(Math.min(width / 320, height / 240)));
  return wanted > 0 ? Math.min(wanted, fits) : fits;
}

/** A rectangle in GUI pixels. */
export interface Box { x: number; y: number; w: number; h: number }

/** The sprites by name. A name the version has no picture for draws nothing. */
export class Sprites {
  /** `atlas`: its pixels, or null while it is loaded (asking for it loads it). */
  constructor(private readonly file: Pick<GuiFile, 'sprites'>, private readonly atlas: (n: number) => Bitmap | null) {}

  get(name: string): GuiSprite | undefined { return Object.hasOwn(this.file.sprites, name) ? this.file.sprites[name] : undefined; }
  has(name: string): boolean { return this.get(name) !== undefined; }

  /** Its picture and the rectangle in it, for text (sprites in components). */
  picture(name: string): { image: Bitmap; x: number; y: number; w: number; h: number } | null {
    const s = this.get(name), image = s && this.atlas(s.atlas ?? 0);
    return s && image ? { image, x: s.x, y: s.y, w: s.w, h: s.h } : null;
  }

  /** A sprite in a rectangle (default: its own size), scaled the way it says; `tick`: for the animated ones. */
  draw(p: Painter, name: string, x: number, y: number, w?: number, h?: number, argb = 0xffffffff, tick = 0): void {
    const s = this.get(name), image = s && this.atlas(s.atlas ?? 0);
    if (!s || !image) return;
    const W = w ?? s.nine?.size[0] ?? s.w, H = h ?? s.nine?.size[1] ?? s.h, top = s.y + frameAt(s, tick) * s.h;
    if (s.nine) nineSlice(p, image, s, top, x, y, W, H, argb);
    else if (s.tile) tiled(p, image, s.x, top, s.w, s.h, x, y, W, H, s.tile[0], s.tile[1], argb);
    else p.blit(image, s.x, top, s.w, s.h, x, y, W, H, argb);
  }

  /** Of a sprite drawn `fullW` × `fullH` large with its corner at (x, y), only the rectangle (sx, sy, w, h) in it. */
  part(p: Painter, name: string, fullW: number, fullH: number, x: number, y: number, sx: number, sy: number, w: number, h: number): void {
    if (w > 0 && h > 0) this.draw(p.clip(x + sx, y + sy, w, h), name, x, y, fullW, fullH);
  }
}

/** The frame an animation shows in a client tick. */
export function frameAt(s: { frames?: ReadonlyArray<readonly [frame: number, ticks: number]> }, tick: number): number {
  if (!s.frames?.length) return 0;
  let at = tick % s.frames.reduce((n, [, t]) => n + t, 0);
  for (const [frame, ticks] of s.frames) { if (at < ticks) return frame; at -= ticks; }
  return 0;
}

/** Pieces of `tw` × `th` GUI pixels beside each other, the last ones cut off. */
function tiled(p: Painter, image: Bitmap, sx: number, sy: number, sw: number, sh: number, x: number, y: number, w: number, h: number, tw: number, th: number, argb: number): void {
  if (tw <= 0 || th <= 0) return;
  const inside = p.clip(x, y, w, h);
  for (let dy = 0; dy < h; dy += th) for (let dx = 0; dx < w; dx += tw) inside.blit(image, sx, sy, sw, sh, x + dx, y + dy, tw, th, argb);
}

function nineSlice(p: Painter, image: Bitmap, s: GuiSprite, top: number, x: number, y: number, w: number, h: number, argb: number): void {
  const { border, size: [nw, nh], stretch } = s.nine!, kx = s.w / nw, ky = s.h / nh;
  const l = Math.min(border[0], Math.floor(w / 2)), t = Math.min(border[1], Math.floor(h / 2));
  const r = Math.min(border[2], Math.floor(w / 2)), b = Math.min(border[3], Math.floor(h / 2));
  // [from, length in the sprite, to, length on the screen] of the three columns and rows
  const xs = [[0, l, x, l], [l, nw - l - r, x + l, w - l - r], [nw - r, r, x + w - r, r]];
  const ys = [[0, t, y, t], [t, nh - t - b, y + t, h - t - b], [nh - b, b, y + h - b, b]];
  for (const [v, vh, Y, H] of ys) {
    for (const [u, uw, X, W] of xs) {
      if (W <= 0 || H <= 0 || uw <= 0 || vh <= 0) continue;
      const at = [s.x + u * kx, top + v * ky, uw * kx, vh * ky] as const;
      if (stretch || (W === uw && H === vh)) p.blit(image, ...at, X, Y, W, H, argb); else tiled(p, image, ...at, X, Y, W, H, uw, vh, argb);
    }
  }
}

/**
 * Whether the ticks are counted anew: another session begins at 0, a recording can go back. A few ticks back are only the
 * page's idea of the server's clock, which is put right all the time.
 */
export const countsAnew = (tick: number, last: number): boolean => last - tick > 20;

/** Everything a panel looks at. One object, filled again when something may have changed. */
export interface View {
  state: PanelState;
  fonts: Fonts;
  sprites: Sprites;
  icons: Icons;
  switches: Switches;
  /** The bot's client tick. */
  tick: number;
  /** The screen in GUI pixels, and screen pixels per GUI pixel. */
  w: number; h: number; scale: number;
  /** What stands at the bottom of the screen stands on this line: `h`, or above the replay's controls. */
  bottom: number;
  /** The page's own text and buttons in the upper corners: what stands at the top goes below one it would touch. */
  corners: readonly Box[];
  /** The game version: the minor of 1.x, else the major (8, 12, 16, 26); and the look that belongs to it. */
  version: number; family: 'legacy' | 'classic' | 'modern';
  /** The picture is taken through the bot's eyes. */
  firstPerson: boolean;
  /** The bot's name. */
  account: string;
  /** How far the attack has recovered, 0..1. */
  attack: number;
  /** What the person at the page has open. */
  open: { chat: boolean; players: boolean; screen: boolean };
  /** For the cards of panels/cards.ts, null: neither is shown, or nothing is known. */
  info: BotInfo | null;
  /** The pointer in GUI pixels, null: not over the page. */
  pointer: { x: number; y: number } | null;
  /** A player's skin: its pixels (64 wide), the default one while it is loaded; null: none at all yet. */
  skin(path: string | undefined, id: string): Bitmap | null;
  /** Another number when a skin has been loaded. */
  skins: number;
}

/**
 * How far a box at the top of the screen has to go down to stand clear of the page's own corners. It stays in the upper
 * third: on a phone with all extras open there is nothing free above the hotbar, and there it does not belong.
 */
export function below(v: View, x: number, y: number, w: number, h: number): number {
  let down = 0;
  // (clear of one it may touch the next one below)
  for (let i = 0; i <= v.corners.length; i++) {
    const c = v.corners.find(b => x < b.x + b.w && x + w > b.x && y + down < b.y + b.h && y + down + h > b.y);
    if (!c) break;
    const next = Math.ceil(c.y + c.h) + 1 - y;
    if (y + next + h > v.h / 3) break;
    down = next;
  }
  return down;
}

/** The part of a panel's box that is on the screen, null: none of it. However long a text is, its picture is not larger than that. */
export function onScreen(b: Box | null, v: Pick<View, 'w' | 'h'>): Box | null {
  if (!b) return null;
  const x = Math.max(0, b.x), y = Math.max(0, b.y), w = Math.min(v.w, b.x + b.w) - x, h = Math.min(v.h, b.y + b.h) - y;
  return w > 0 && h > 0 ? { x, y, w, h } : null;
}

/** The last value made, kept while its key is the same. */
export class Memo<T> {
  private key: string | null = null;
  private value!: T;
  get(key: string, make: () => T): T {
    if (key !== this.key) { this.value = make(); this.key = key; }
    return this.value;
  }
}

/**
 * A part of the 2D side with a canvas of its own. ui.ts asks once per client tick and after every change; the picture is
 * made again when `key` or the box is another one, so a panel that stands still costs a comparison.
 */
export interface Panel {
  readonly name: string;
  /** Steps what it animates itself, once per client tick. */
  tick?(v: View): void;
  /** The rectangle it draws in, null: there is nothing to show. */
  box(v: View): Box | null;
  /** Another text whenever the picture would be another one. */
  key(v: View): string;
  /** (0, 0) of the painter is the screen's top left corner. */
  draw(p: Painter, v: View): void;
  /** 0..1 of the whole picture (default 1): changing it does not draw it again. */
  opacity?(v: View): number;
}
