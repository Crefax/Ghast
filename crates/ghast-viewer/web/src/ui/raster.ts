/**
 * Pictures drawn in script memory: rectangles and nearest-neighbour copies, as the game draws its 2D side. No canvas and
 * no GL: a part of the HUD (panels/), the text on a sign and an item icon are all drawn with it, and the tests look
 * at the pixels.
 *
 * Colours are 0xAARRGGBB as in the game's code. Pixels are straight-alpha RGBA bytes, what `ImageData` and WebGL take;
 * read as a `Uint32Array` (little endian, like every browser) that is 0xAABBGGRR.
 */

export interface Bitmap { width: number; height: number; data: Uint8ClampedArray<ArrayBuffer> }

export function bitmap(width: number, height: number): Bitmap {
  return { width, height, data: new Uint8ClampedArray(width * height * 4) };
}

/** The pixels of a bitmap as 0xAABBGGRR. */
export function pixels(b: Bitmap): Uint32Array {
  return new Uint32Array(b.data.buffer, b.data.byteOffset, b.width * b.height);
}

/** 0xAARRGGBB ↔ 0xAABBGGRR. */
export function swap(c: number): number { return ((c & 0xff00ff00) | ((c >>> 16) & 0xff) | ((c & 0xff) << 16)) >>> 0; }

/** `rgb` with an alpha of 0..1. */
export function withAlpha(rgb: number, alpha: number): number {
  return ((Math.round(Math.max(0, Math.min(1, alpha)) * 255) << 24) | (rgb & 0xffffff)) >>> 0;
}

/** Colour `s` over `d`, both 0xAABBGGRR with straight alpha. */
export function over(d: number, s: number): number {
  const sa = s >>> 24;
  if (sa === 255) return s;
  if (sa === 0) return d;
  const da = d >>> 24;
  if (da === 0) return s;
  const ks = sa * 255, kd = da * (255 - sa), sum = ks + kd, half = sum >> 1;
  const r = (((s & 255) * ks + (d & 255) * kd + half) / sum) | 0;
  const g = ((((s >>> 8) & 255) * ks + ((d >>> 8) & 255) * kd + half) / sum) | 0;
  const b = ((((s >>> 16) & 255) * ks + ((d >>> 16) & 255) * kd + half) / sum) | 0;
  return ((((sum + 127) / 255) << 24) | (b << 16) | (g << 8) | r) >>> 0;
}

/** Product of two colours, channel by channel (the game tints a texture so). */
export function times(a: number, b: number): number {
  const m = (shift: number) => Math.round((((a >>> shift) & 255) * ((b >>> shift) & 255)) / 255) << shift;
  return (m(24) | m(16) | m(8) | m(0)) >>> 0;
}

/** For each target pixel of a copy the source column (reused by every copy). */
let columns = new Int32Array(2048);

/**
 * Draws into a bitmap in GUI pixels, `scale` target pixels each. `x`, `y`: where the painter's origin is in the target.
 */
export class Painter {
  readonly px: Uint32Array;
  /** Nothing is drawn outside, in target pixels. */
  x0 = 0; y0 = 0; x1: number; y1: number;

  constructor(readonly target: Bitmap, readonly scale: number, readonly x = 0, readonly y = 0) {
    this.px = pixels(target);
    this.x1 = target.width; this.y1 = target.height;
  }

  /** A painter whose origin is at (x, y) of this one and whose pixels are `k` times as large. */
  at(x: number, y: number, k = 1): Painter {
    const p = new Painter(this.target, this.scale * k, this.x + x * this.scale, this.y + y * this.scale);
    p.x0 = this.x0; p.y0 = this.y0; p.x1 = this.x1; p.y1 = this.y1;
    return p;
  }

  /** The same painter, drawing only inside the rectangle. */
  clip(x: number, y: number, w: number, h: number): Painter {
    const p = this.at(0, 0);
    p.x0 = Math.max(p.x0, this.devX(x)); p.y0 = Math.max(p.y0, this.devY(y));
    p.x1 = Math.min(p.x1, this.devX(x + w)); p.y1 = Math.min(p.y1, this.devY(y + h));
    return p;
  }

  /** The first target pixel whose centre is not before a place: what a rectangle on the GPU covers. */
  devX(x: number): number { return Math.ceil(this.x + x * this.scale - 0.5); }
  devY(y: number): number { return Math.ceil(this.y + y * this.scale - 0.5); }

  clear(): void { this.px.fill(0); }

  /** A rectangle from (x0, y0) to (x1, y1). */
  fill(x0: number, y0: number, x1: number, y1: number, argb: number): void {
    const s = swap(argb), alpha = s >>> 24;
    if (!alpha) return;
    const X0 = Math.max(this.x0, this.devX(Math.min(x0, x1))), X1 = Math.min(this.x1, this.devX(Math.max(x0, x1)));
    const Y0 = Math.max(this.y0, this.devY(Math.min(y0, y1))), Y1 = Math.min(this.y1, this.devY(Math.max(y0, y1)));
    const { px } = this, W = this.target.width;
    for (let Y = Y0; Y < Y1; Y++) {
      if (alpha === 255) { if (X1 > X0) px.fill(s, Y * W + X0, Y * W + X1); continue; }
      for (let i = Y * W + X0, end = Y * W + X1; i < end; i++) px[i] = over(px[i], s);
    }
  }

  /**
   * The part (sx, sy, sw, sh) of a picture on the rectangle (x, y, w, h), nearest neighbour, times `argb`. A negative
   * `sw` or `sh` mirrors it (the part then goes left or up from sx, sy).
   */
  blit(src: Bitmap, sx: number, sy: number, sw: number, sh: number, x: number, y: number, w = Math.abs(sw), h = Math.abs(sh), argb = 0xffffffff): void {
    const X0 = this.devX(x), X1 = this.devX(x + w), Y0 = this.devY(y), Y1 = this.devY(y + h);
    const a = Math.max(X0, this.x0), b = Math.min(X1, this.x1), c = Math.max(Y0, this.y0), d = Math.min(Y1, this.y1);
    if (b <= a || d <= c) return;
    const tint = swap(argb), plain = tint === 0xffffffff, from = pixels(src), { px } = this, W = this.target.width;
    if (!(tint >>> 24)) return;
    if (columns.length < b - a) columns = new Int32Array(b - a);
    for (let X = a; X < b; X++) columns[X - a] = clampTo(Math.floor(sx + ((X + 0.5 - X0) * sw) / (X1 - X0)), src.width);
    for (let Y = c; Y < d; Y++) {
      const row = clampTo(Math.floor(sy + ((Y + 0.5 - Y0) * sh) / (Y1 - Y0)), src.height) * src.width;
      for (let k = 0, i = Y * W + a; k < b - a; k++, i++) {
        const s = from[row + columns[k]];
        if (s >>> 24) px[i] = over(px[i], plain ? s : times(s, tint));
      }
    }
  }
}

function clampTo(i: number, n: number): number { return i < 0 ? 0 : i >= n ? n - 1 : i; }
