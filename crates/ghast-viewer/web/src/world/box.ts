/**
 * The world around the camera, for what the page has to know every frame without asking: light and shapes for
 * particles, the block in the crosshair, and how far the third-person camera can go back. The worker fills a box
 * from its columns and sends it when something in it changed; the page reads it through {@link WorldBox}.
 */
import { StateFlag } from '../shared/data.js';
import { AIR, type States } from './states.js';
import { cellOf, type Store } from './store.js';

/** Size in blocks, around the camera or the middle the page asked for. */
export const BOX_X = 40, BOX_Y = 24, BOX_Z = 40;
const CELLS = BOX_X * BOX_Y * BOX_Z;

/** Particle shapes: 0 open, 1..16 filled from the floor up to n / 16, water, lava. */
export const WATER = 17, LAVA = 18;
/** Bit of {@link BoxMessage.outline}: the block is an opaque full cube. */
export const OPAQUE = 0x4000;
const OUTLINE = 0x3fff;

/** Arrays by `x + BOX_X * (z + BOX_Z * y)` from the corner. */
export interface BoxMessage {
  type: 'box';
  ox: number; oy: number; oz: number;
  /** sky << 4 | block. */
  light: Uint8Array;
  /** What a particle meets. */
  shape: Uint8Array;
  /** Index into `BlocksFile.shapes`, and {@link OPAQUE}. */
  outline: Uint16Array;
  /** What stops the camera behind the bot: an index into the same. */
  camera: Uint16Array;
  /** Blocks whose shapes stand off their place: index, and the shift in blocks on the three axes. */
  shifts: Float32Array;
  /** The server's states, for what blocks give off (render/particles/ambient.ts) and what flies off them. */
  states: Uint16Array;
}

/** Per state what the box needs, worked out once. */
export class BoxFacts {
  /** Particle shape, or 255 when not known yet. */
  private readonly shapes = new Uint8Array(65536).fill(255);

  constructor(private readonly facts: States) {}

  shape(state: number): number {
    const s = this.shapes[state];
    if (s !== 255) return s;
    const { facts } = this, fluid = facts.fluid[state];
    let top = 0;
    // the height of what stands in the middle of the block
    if (facts.stopsBodies(state)) for (const b of boxes(facts.data.shapes[facts.outline[state]] ?? [])) if (b[0] <= 8 && b[3] >= 8 && b[2] <= 8 && b[5] >= 8) top = Math.max(top, b[4]);
    return (this.shapes[state] = top ? Math.max(1, Math.min(16, Math.round(top))) : fluid ? (fluid >> 5 === 1 ? WATER : LAVA) : 0);
  }
}

/** The box around a camera position. */
export function fillBox(store: Store, facts: BoxFacts, x: number, y: number, z: number): BoxMessage {
  const { states } = store, ox = Math.floor(x) - BOX_X / 2, oy = Math.floor(y) - BOX_Y / 2, oz = Math.floor(z) - BOX_Z / 2;
  const light = new Uint8Array(CELLS), shape = new Uint8Array(CELLS), outline = new Uint16Array(CELLS), camera = new Uint16Array(CELLS), shifts: number[] = [], own = new Uint16Array(CELLS);
  const top = store.minY + store.rows * 16, open = store.sky ? 0xf0 : 0;
  for (let bz = 0; bz < BOX_Z; bz++) for (let bx = 0; bx < BOX_X; bx++) {
    const wx = ox + bx, wz = oz + bz, slot = store.column(wx >> 4, wz >> 4);
    for (let by = 0; by < BOX_Y; by++) {
      const wy = oy + by, i = bx + BOX_X * (bz + BOX_Z * by);
      if (slot < 0 || wy < store.minY || wy >= top) { light[i] = slot < 0 || wy >= top ? open : 0; continue; }
      const s = slot * store.rows + (wy - store.minY >> 4), c = cellOf(wx, wy - store.minY, wz), state = store.palette[s][store.cells[s][c]];
      light[i] = store.light[s][c];
      if (state === AIR) continue;
      own[i] = states.native[state];
      shape[i] = facts.shape(state);
      outline[i] = states.outline[state] & OUTLINE | (states.flags[state] & StateFlag.Opaque ? OPAQUE : 0);
      camera[i] = states.camera[state];
      // (the outlines of 1.8.9 stay where the block is)
      if (states.offset[state] && !states.rules.offsetByHeight) shifts.push(i, ...states.offsetAt(state, wx, 0, wz));
    }
  }
  return { type: 'box', ox, oy, oz, light, shape, outline, camera, shifts: Float32Array.from(shifts), states: own };
}

function boxes(shape: number[]): number[][] {
  const out: number[][] = [];
  for (let i = 0; i + 6 <= shape.length; i += 6) out.push(shape.slice(i, i + 6));
  return out;
}

/** What a ray met: the block, the side (down, up, north, south, west, east; -1 from within) and how far. */
export interface Hit { x: number; y: number; z: number; side: number; t: number }

const NEIGHBOURS = [[1, 0, 0], [-1, 0, 0], [0, 1, 0], [0, -1, 0], [0, 0, 1], [0, 0, -1]];

/** The page's view of the box the worker last sent. */
export class WorldBox {
  private box: BoxMessage | null = null;
  private readonly shifts = new Map<number, [number, number, number]>();

  /** `shapes`: `BlocksFile.shapes`. */
  constructor(private readonly shapes: ReadonlyArray<number[]>) {}

  set(box: BoxMessage | null): void {
    this.box = box;
    this.shifts.clear();
    if (box) for (let i = 0; i < box.shifts.length; i += 4) this.shifts.set(box.shifts[i], [box.shifts[i + 1], box.shifts[i + 2], box.shifts[i + 3]]);
  }

  private index(x: number, y: number, z: number): number {
    const b = this.box;
    if (!b) return -1;
    const bx = Math.floor(x) - b.ox, by = Math.floor(y) - b.oy, bz = Math.floor(z) - b.oz;
    return bx < 0 || by < 0 || bz < 0 || bx >= BOX_X || by >= BOX_Y || bz >= BOX_Z ? -1 : bx + BOX_X * (bz + BOX_Z * by);
  }

  /** A block the page knows to be gone before the worker says so. */
  clear(x: number, y: number, z: number): void {
    const i = this.index(x, y, z);
    if (i >= 0) this.box!.shape[i] = this.box!.outline[i] = this.box!.camera[i] = this.box!.states[i] = 0;
  }

  /** The server's state of the block at a point, 0 for air; -1 outside the box. */
  stateAt(x: number, y: number, z: number): number {
    const i = this.index(x, y, z);
    return i < 0 ? -1 : this.box!.states[i];
  }

  /** What a particle meets in the block at a point; 0 outside the box. */
  shapeAt(x: number, y: number, z: number): number {
    const i = this.index(x, y, z);
    return i < 0 ? 0 : this.box!.shape[i];
  }

  /** A point is inside an opaque full cube; false outside the box. */
  opaqueAt(x: number, y: number, z: number): boolean {
    const i = this.index(x, y, z);
    return i >= 0 && (this.box!.outline[i] & OPAQUE) !== 0;
  }

  /** A point is inside something a particle cannot be in. */
  blocked(x: number, y: number, z: number): boolean {
    const s = this.shapeAt(x, y, z);
    return s > 0 && s <= 16 && y - Math.floor(y) < s / 16;
  }

  /** Light at a point as sky << 4 | block, `sky` outside the box. In a solid block, the brightest beside it. */
  lightAt(x: number, y: number, z: number, sky = 15): number {
    const i = this.index(x, y, z);
    if (i < 0) return sky << 4;
    const { light, shape } = this.box!;
    if (shape[i] !== 16 && light[i]) return light[i];
    let s = 0, b = 0;
    for (const [dx, dy, dz] of NEIGHBOURS) {
      const j = this.index(x + dx, y + dy, z + dz), v = j < 0 ? sky << 4 : light[j];
      s = Math.max(s, v >> 4); b = Math.max(b, v & 15);
    }
    return s << 4 | b;
  }

  /** The outline of a block as boxes in blocks from its corner (x0, y0, z0, x1, y1, z1), for the frame around it. */
  outlineOf(x: number, y: number, z: number): number[][] {
    const i = this.index(x, y, z);
    return i < 0 ? [] : this.boxesAt(i, this.box!.outline[i] & OUTLINE);
  }

  private boxesAt(i: number, shape: number): number[][] {
    const [dx, dy, dz] = this.shifts.get(i) ?? [0, 0, 0];
    return boxes(this.shapes[shape] ?? []).map(b => [b[0] / 16 + dx, b[1] / 16 + dy, b[2] / 16 + dz, b[3] / 16 + dx, b[4] / 16 + dy, b[5] / 16 + dz]);
  }

  /**
   * The first block a ray meets within `reach` blocks: by its outline, or with `camera` by what stops the camera.
   * The direction need not be of length one; `t` and `reach` are in its lengths.
   */
  cast(ox: number, oy: number, oz: number, dx: number, dy: number, dz: number, reach: number, camera = false): Hit | null {
    let x = Math.floor(ox), y = Math.floor(oy), z = Math.floor(oz);
    const sx = Math.sign(dx), sy = Math.sign(dy), sz = Math.sign(dz);
    const next = (o: number, d: number, c: number): number => (d > 0 ? (c + 1 - o) / d : d < 0 ? (c - o) / d : Infinity);
    let tx = next(ox, dx, x), ty = next(oy, dy, y), tz = next(oz, dz, z);
    for (let t = 0; t <= reach;) {
      const i = this.index(x, y, z);
      if (i < 0) return null;
      const shape = camera ? this.box!.camera[i] : this.box!.outline[i] & OUTLINE;
      if (shape) {
        let best: Hit | null = null;
        for (const b of this.boxesAt(i, shape)) {
          const h = enter(b, ox - x, oy - y, oz - z, dx, dy, dz);
          if (h && h.t <= reach && (!best || h.t < best.t)) best = { x, y, z, side: h.side, t: h.t };
        }
        if (best) return best;
      }
      if (tx <= ty && tx <= tz) { t = tx; x += sx; tx = next(ox, dx, x); } else if (ty <= tz) { t = ty; y += sy; ty = next(oy, dy, y); } else { t = tz; z += sz; tz = next(oz, dz, z); }
    }
    return null;
  }
}

/** Where a ray enters a box; from within at once, through no side. */
function enter(b: number[], ox: number, oy: number, oz: number, dx: number, dy: number, dz: number): { t: number; side: number } | null {
  let from = -Infinity, to = Infinity, side = -1;
  const o = [ox, oy, oz], d = [dx, dy, dz], SIDES = [[4, 5], [0, 1], [2, 3]];
  for (let a = 0; a < 3; a++) {
    if (d[a] === 0) { if (o[a] < b[a] || o[a] > b[a + 3]) return null; continue; }
    const p = (b[a] - o[a]) / d[a], q = (b[a + 3] - o[a]) / d[a], near = Math.min(p, q);
    if (near > from) { from = near; side = SIDES[a][d[a] > 0 ? 0 : 1]; }
    to = Math.min(to, Math.max(p, q));
  }
  if (from > to || to < 0) return null;
  return from < 0 ? { t: 0, side: -1 } : { t: from, side };
}
