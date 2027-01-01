/// <reference lib="dom" />
/**
 * A map from above, in a corner and, with M, over the whole page: the colours of the topmost blocks (under a roof, as in
 * the Nether: of the floor around the bot), players and mobs as dots, the bot as an arrow. The colours are asked of the
 * world worker column by column; nothing is asked while the map is not shown.
 */
import { borderColor, type Sides } from '../border.js';
import type { View } from '../camera.js';
import type { WorldInfo } from '../shared/protocol2.js';
import { button, el } from '../ui/dom.js';
import type { Answer, Heights } from '../world/link.js';
import type { BlockBook } from './blocks.js';
import { MapQueue, columnPixels, floors, forget, slices, tops, type Ground } from './mapcolors.js';
import type { Who } from './people.js';

export interface MapParts {
  link: { readonly info: WorldInfo | null; readonly heights: ReadonlyMap<string, Heights>; ask(at: Int32Array): Promise<Answer | null> };
  book(): BlockBook | null;
  people(): Iterable<Who>;
  /** Something in its frame changed its size. */
  resized(): void;
}

/** What the map is drawn for: the bot, the camera when that is somewhere else, columns in view, the world border. */
export interface MapFrame { now: number; bot: View; cam: View | null; view: number; below: number; border?: Sides | null }

/** CSS pixels per block. */
const ZOOMS = [0.5, 1, 2, 3, 4, 6, 8];
/** Columns asked for at the same time; a column is looked at again after this long, ms. */
const ASKED = 3, AGAIN = 8000;
/** Under a roof: columns to each side, how far over the bot it begins, and by how much it may move before all is asked again. */
const CAVE = 4, OVER = 3, MOVED = 3;
/** Two taps so close together are one, ms. */
const TWICE = 300;
const HELP = 'North is up. Drag to move, wheel to zoom, double click for the bot, M or Esc to close.';
const TOUCH_HELP = 'North is up. Drag to move, two fingers to zoom, tap twice for the bot.';

export class MapPanel {
  readonly corner = el('canvas', { className: 'map-corner', title: 'Map: wheel to zoom, click for the large one (M)' });
  private full: { box: HTMLElement; canvas: HTMLCanvasElement; text: HTMLElement } | null = null;
  /** Every column has its place in here, again and again: 16 pixels per column. */
  private readonly sheet = el('canvas');
  private readonly ink: CanvasRenderingContext2D;
  private columns = 0;
  private readonly queue = new MapQueue();
  private asked = 0;
  private restsUntil = 0;
  /** Goes up when all that is under way is about another world. */
  private epoch = 0;
  private of: { info: WorldInfo | null; book: BlockBook | null } = { info: null, book: null };
  /** Under a roof: the height the floors were looked for from. */
  private from = NaN;
  /** Under a roof: the floors that were found, by column. */
  private readonly caves = new Map<string, Ground>();
  private drawnAt = 0;
  private zoom = 2; private fullZoom = 3;
  /** The middle of the large map, blocks from the bot. */
  private readonly pan = { x: 0, z: 0 };
  private pointer: { x: number; y: number } | null = null;
  private last: MapFrame | null = null;
  private readonly help = matchMedia('(pointer: coarse)').matches ? TOUCH_HELP : HELP;

  constructor(private readonly parts: MapParts) {
    this.ink = this.sheet.getContext('2d')!;
    this.corner.addEventListener('wheel', (e) => { e.preventDefault(); this.zoom = step(this.zoom, e.deltaY); this.drawnAt = 0; }, { passive: false });
    this.corner.addEventListener('click', () => this.toggle(true));
  }

  get open(): boolean { return !!this.full; }

  /** The large one. */
  toggle(on = !this.full): void {
    if (on === !!this.full) return;
    if (!on) { this.full!.box.remove(); this.full = null; return; }
    const box = el('div', { id: 'map' }), canvas = el('canvas'), text = el('p'), close = button('✕', 'Close the map (M)', () => this.toggle(false));
    box.setAttribute('role', 'dialog');
    box.setAttribute('aria-label', 'Map');
    close.setAttribute('aria-label', 'Close the map');
    box.append(canvas, text, close);
    document.body.append(box);
    this.pan.x = this.pan.z = 0;
    this.pointer = null;
    let held: { x: number; y: number } | null = null, pinch = 0, tapped = -Infinity;
    const touches = new Map<number, PointerEvent>();
    canvas.addEventListener('wheel', (e) => { e.preventDefault(); this.fullZoom = step(this.fullZoom, e.deltaY); this.drawnAt = 0; }, { passive: false });
    canvas.addEventListener('pointerdown', (e) => { canvas.setPointerCapture(e.pointerId); touches.set(e.pointerId, e); held = { x: e.clientX, y: e.clientY }; pinch = 0;
      // (not every phone makes a double click of two taps)
      if (touches.size === 1 && e.timeStamp - tapped < TWICE) { this.pan.x = this.pan.z = 0; this.drawnAt = 0; }
      tapped = e.timeStamp;
    });
    canvas.addEventListener('pointermove', (e) => {
      this.pointer = { x: e.clientX, y: e.clientY };
      if (!touches.has(e.pointerId)) return;
      touches.set(e.pointerId, e);
      if (touches.size === 2) {
        const [a, b] = [...touches.values()], d = Math.hypot(a.clientX - b.clientX, a.clientY - b.clientY);
        if (!pinch) pinch = d; else if (Math.abs(Math.log2(d / pinch)) > 0.5) { this.fullZoom = step(this.fullZoom, pinch - d); pinch = d; this.drawnAt = 0; }
        return;
      }
      if (held) { this.pan.x -= (e.clientX - held.x) / this.fullZoom; this.pan.z -= (e.clientY - held.y) / this.fullZoom; held = { x: e.clientX, y: e.clientY }; this.drawnAt = 0; }
    });
    for (const end of ['pointerup', 'pointercancel'] as const) canvas.addEventListener(end, (e) => { touches.delete(e.pointerId); held = null; });
    this.full = { box, canvas, text };
    this.drawnAt = 0;
  }

  /** The world is gone. */
  clear(): void {
    this.epoch++;
    this.queue.clear(); this.caves.clear();
    this.from = NaN;
    this.ink.clearRect(0, 0, this.sheet.width, this.sheet.height);
  }

  dispose(): void { this.toggle(false); this.corner.remove(); this.clear(); }

  update(f: MapFrame): void {
    const { link } = this.parts, book = this.parts.book();
    this.last = f;
    if (link.info !== this.of.info || book !== this.of.book) { this.of = { info: link.info, book }; this.clear(); }
    if (!link.info || !book) return;
    this.fit(f.view);
    // (when there was nothing to ask for, not in every picture: it looks through all columns)
    while (f.now >= this.restsUntil && this.asked < ASKED) if (!this.askNext(f, link.info, book)) this.restsUntil = f.now + 250;
    if (f.now - this.drawnAt < (this.full ? 40 : 100)) return;
    this.drawnAt = f.now;
    this.paint(this.corner, f, this.zoom, { x: 0, z: 0 }, false);
    if (this.full) { this.paint(this.full.canvas, f, this.fullZoom, this.pan, true); this.where(f); }
  }

  /** Room for all columns in view, each in its own place. */
  private fit(view: number): void {
    const n = 2 ** Math.ceil(Math.log2(view * 2 + 3));
    if (n === this.columns) return;
    this.columns = n;
    this.sheet.width = this.sheet.height = n * 16;
    this.clear();
  }

  private askNext(f: MapFrame, info: WorldInfo, book: BlockBook): boolean {
    const { link } = this.parts, cx = Math.floor(f.bot.x / 16), cz = Math.floor(f.bot.z / 16), { epoch } = this;
    let from = NaN;
    if (info.hasCeiling) {
      from = Math.floor(f.bot.y) + OVER;
      if (Math.abs(from - this.from) > MOVED || !(this.from === this.from)) { this.queue.clear(); this.caves.clear(); this.from = from; }
      from = this.from;
    }
    const key = this.queue.next(link.heights, cx, cz, info.hasCeiling ? CAVE : f.view + 1, f.now, AGAIN);
    forget(this.caves, link.heights);
    if (!key) return false;
    const ground = link.heights.get(key)!, [x, z] = key.split(',').map(Number);
    this.queue.done(key, ground, f.now);
    this.asked++;
    void link.ask(from === from ? slices(x, z, from) : tops(x, z, ground)).then((a) => {
      this.asked--;
      if (!a || epoch !== this.epoch) return;
      let states: ArrayLike<number> = a.states, own: Ground = ground;
      if (from === from) { const s = floors(a.states, from); states = s.states; own = { top: s.top, biomes: ground.biomes }; this.caves.set(key, own); }
      const north = (from === from ? this.caves : link.heights).get(`${x},${z - 1}`), mask = this.columns - 1;
      this.ink.putImageData(new ImageData(columnPixels(x, z, own, north, states, book, info), 16, 16), (x & mask) * 16, (z & mask) * 16);
    });
    return true;
  }

  // ---- drawing

  private paint(canvas: HTMLCanvasElement, f: MapFrame, zoom: number, pan: { x: number; z: number }, large: boolean): void {
    const dpr = window.devicePixelRatio || 1, w = Math.round(canvas.clientWidth * dpr), h = Math.round(canvas.clientHeight * dpr), ctx = canvas.getContext('2d')!;
    if (canvas.width !== w || canvas.height !== h) { canvas.width = w; canvas.height = h; this.parts.resized(); }
    if (!w || !h) return;
    const k = zoom * dpr, mx = f.bot.x + pan.x, mz = f.bot.z + pan.z;
    const at = (x: number, z: number): [number, number] => [w / 2 + (x - mx) * k, h / 2 + (z - mz) * k];
    ctx.fillStyle = '#10131a';
    ctx.fillRect(0, 0, w, h);
    ctx.imageSmoothingEnabled = k < 1;
    const { columns, sheet } = this, { heights } = this.parts.link, mask = columns - 1, reach = f.view + 1, bx = Math.floor(f.bot.x / 16), bz = Math.floor(f.bot.z / 16);
    const x0 = Math.max(bx - reach, Math.floor((mx - w / 2 / k) / 16)), x1 = Math.min(bx + reach, Math.floor((mx + w / 2 / k) / 16));
    const z0 = Math.max(bz - reach, Math.floor((mz - h / 2 / k) / 16)), z1 = Math.min(bz + reach, Math.floor((mz + h / 2 / k) / 16));
    for (let cz = z0; cz <= z1; cz++) for (let cx = x0; cx <= x1; cx++) {
      if (!heights.has(`${cx},${cz}`)) continue;
      // (whole pixels, or there are lines between the columns)
      const [px, py] = at(cx * 16, cz * 16).map(Math.round), [qx, qy] = at(cx * 16 + 16, cz * 16 + 16).map(Math.round);
      ctx.drawImage(sheet, (cx & mask) * 16, (cz & mask) * 16, 16, 16, px, py, qx - px, qy - py);
    }
    if (f.border) outline(ctx, f.border, at, dpr);
    this.dots(ctx, at, dpr, large);
    const [px, py] = at(f.bot.x, f.bot.z);
    if (f.cam) { const [vx, vy] = at(f.cam.x, f.cam.z); arrow(ctx, vx, vy, f.cam.yaw, 6 * dpr, '#ffffff', 'rgba(0,0,0,.4)'); }
    arrow(ctx, px, py, f.bot.yaw, (large ? 9 : 7) * dpr, '#17130a', '#ffcf4a');
  }

  private dots(ctx: CanvasRenderingContext2D, at: (x: number, z: number) => [number, number], dpr: number, large: boolean): void {
    ctx.lineWidth = dpr;
    ctx.strokeStyle = 'rgba(0, 0, 0, .75)';
    ctx.font = `600 ${11 * dpr}px system-ui, sans-serif`;
    ctx.textAlign = 'center';
    // (players over the others)
    const who = [...this.parts.people()].filter(w => w.alive).sort((a, b) => Number(a.player) - Number(b.player));
    for (const w of who) {
      const [x, y] = at(w.x, w.z), r = (w.player ? 3.5 : 2.5) * dpr;
      if (x < 0 || y < 0 || x > ctx.canvas.width || y > ctx.canvas.height) continue;
      ctx.fillStyle = w.player ? '#6fc3ff' : '#ff8a5c';
      ctx.beginPath(); ctx.arc(x, y, r, 0, Math.PI * 2); ctx.fill(); ctx.stroke();
      if (!large || !w.player) continue;
      ctx.lineWidth = 3 * dpr; ctx.strokeText(w.name, x, y - 7 * dpr); ctx.fillStyle = '#fff'; ctx.fillText(w.name, x, y - 7 * dpr); ctx.lineWidth = dpr;
    }
  }

  /** The place under the pointer. */
  private where(f: MapFrame): void {
    const { canvas, text } = this.full!, p = this.pointer, r = canvas.getBoundingClientRect();
    let s = this.help;
    if (p) {
      const x = Math.floor(f.bot.x + this.pan.x + (p.x - r.left - r.width / 2) / this.fullZoom), z = Math.floor(f.bot.z + this.pan.z + (p.y - r.top - r.height / 2) / this.fullZoom);
      const top = this.parts.link.heights.get(`${x >> 4},${z >> 4}`)?.top[(x & 15) + 16 * (z & 15)];
      if (top !== undefined) s = `x ${x}, z ${z}${this.of.info?.hasCeiling ? '' : `, ground at y ${top - 1 + f.below}`}`;
    }
    if (text.textContent !== s) text.textContent = s;
  }

  /** For tools and tests: how much of the map is there. */
  get stats(): { asked: number; zoom: number } { return { asked: this.asked, zoom: this.zoom }; }
  get frame(): MapFrame | null { return this.last; }
}

function step(zoom: number, wheel: number): number { const i = ZOOMS.indexOf(zoom) - Math.sign(wheel); return ZOOMS[Math.max(0, Math.min(ZOOMS.length - 1, i))]; }

/** The world border: its colour between two dark lines, so that it is seen on snow and on the empty map. What is beyond the picture ends right outside of it. */
function outline(ctx: CanvasRenderingContext2D, s: Sides, at: (x: number, z: number) => [number, number], dpr: number): void {
  const { width, height } = ctx.canvas, off = 8 * dpr, near = (v: number, end: number): number => Math.max(-off, Math.min(end + off, v));
  const [ax, ay] = at(s.x0, s.z0), [bx, by] = at(s.x1, s.z1), x = near(ax, width), y = near(ay, height);
  ctx.lineJoin = 'miter';
  for (const [wide, color] of [[5, 'rgba(0, 0, 0, .7)'], [2.5, `#${borderColor(s.way).toString(16).padStart(6, '0')}`]] as const) {
    ctx.lineWidth = wide * dpr; ctx.strokeStyle = color;
    ctx.strokeRect(x, y, near(bx, width) - x, near(by, height) - y);
  }
}

/** An arrow that points where a yaw of the wire looks (0: north, up). */
function arrow(ctx: CanvasRenderingContext2D, x: number, y: number, yaw: number, size: number, line: string, fill: string): void {
  ctx.save();
  ctx.translate(x, y);
  ctx.rotate(-yaw);
  ctx.beginPath(); ctx.moveTo(0, -size); ctx.lineTo(size * 0.7, size * 0.75); ctx.lineTo(0, size * 0.35); ctx.lineTo(-size * 0.7, size * 0.75); ctx.closePath();
  ctx.fillStyle = fill; ctx.strokeStyle = line; ctx.lineWidth = size / 6;
  ctx.fill(); ctx.stroke();
  ctx.restore();
}
