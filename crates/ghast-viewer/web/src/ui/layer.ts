/// <reference lib="dom" />
/**
 * A panel's canvas on the page. Each panel has its own, only as large as it is: a heart that shakes draws the hearts
 * again and not the whole screen, and what stands still costs nothing at all.
 */
import { onScreen, type Box, type Panel, type View } from './gui.js';
import { Painter, type Bitmap } from './raster.js';

/**
 * A panel rests this many times as long as its last picture took: one that is cheap (up to 2.5 ms) can change in every
 * tick, one that a server fills with letters that change all the time takes a twentieth of the page's time at most.
 */
const RATE = 20;

export class Layer {
  readonly canvas = document.createElement('canvas');
  private readonly ctx = this.canvas.getContext('2d')!;
  private image: ImageData | null = null;
  private key: string | null = null;
  private at = '';
  private alpha = 1;
  private shown = false;
  /** Pictures made, and the time that took (ms), for the statistics. */
  draws = 0; ms = 0;
  /** When the last picture was made, and how long that took. */
  private last = 0; private cost = 0;
  /** It has changed, but its picture is made later (see `RATE`): ask again in the next frame. */
  late = false;

  constructor(readonly panel: Panel) {
    this.canvas.dataset.panel = panel.name;
    this.canvas.hidden = true;
  }

  /** Brings the canvas up to date; `common`: what every panel's picture depends on. Returns whether it was drawn again. */
  update(v: View, common: string, visible: boolean): boolean {
    const box = visible ? onScreen(this.panel.box(v), v) : null;
    if (!box) { this.hide(); return false; }
    const alpha = this.panel.opacity?.(v) ?? 1;
    if (alpha !== this.alpha) { this.alpha = alpha; this.canvas.style.opacity = alpha < 1 ? alpha.toFixed(3) : ''; }
    this.place(box, v);
    const key = `${common}|${box.w}x${box.h}|${this.panel.key(v)}`;
    const again = key !== this.key && (this.key === null || performance.now() - this.last >= this.cost * RATE);
    this.late = key !== this.key && !again;
    if (again) { this.key = key; this.draw(box, v); }
    if (!this.shown) { this.shown = true; this.canvas.hidden = false; }
    return again;
  }

  private place(b: Box, v: View): void {
    const css = v.scale / (window.devicePixelRatio || 1), at = `${b.x * css},${b.y * css},${b.w * css},${b.h * css}`;
    if (at === this.at) return;
    this.at = at;
    const { style } = this.canvas;
    style.left = `${b.x * css}px`; style.top = `${b.y * css}px`; style.width = `${b.w * css}px`; style.height = `${b.h * css}px`;
  }

  private draw(b: Box, v: View): void {
    const start = performance.now(), w = Math.round(b.w * v.scale), h = Math.round(b.h * v.scale);
    if (this.image?.width !== w || this.image.height !== h) { this.image = new ImageData(w, h); this.canvas.width = w; this.canvas.height = h; } else this.image.data.fill(0);
    this.panel.draw(new Painter(this.image as unknown as Bitmap, v.scale, -b.x * v.scale, -b.y * v.scale), v);
    this.ctx.putImageData(this.image, 0, 0);
    this.last = performance.now();
    this.cost = this.last - start;
    this.draws++; this.ms += this.cost;
  }

  private hide(): void {
    this.late = false;
    if (!this.shown) return;
    this.shown = false;
    this.canvas.hidden = true;
    // its memory goes too: a player list is only there for seconds
    this.key = null; this.image = null;
    this.canvas.width = this.canvas.height = 0;
  }
}
