/**
 * What lies over the world as lines: chunk borders, the boxes entities are hit in. And where the light on the ground lets
 * mobs spawn, as a list of marks (ground.ts draws them). No GL.
 */
import { forward } from '../math.js';
import { blockWords, spawnsAt, type BlockBook, type Spawn, type SpawnRule } from './blocks.js';
import type { LineSet } from './lines.js';
import type { Who } from './people.js';

const HERE = 0xffd84a, AROUND = 0xff5a4a, SECTION = 0x54b8ff;

/** The columns' borders around a place, from `bottom` to `top`: yellow the one it is in, red those beside it, blue every 16 blocks up. */
export function chunkBorders(set: LineSet, x: number, y: number, z: number, bottom: number, top: number): void {
  const x0 = Math.floor(x / 16) * 16, z0 = Math.floor(z / 16) * 16, own = Math.floor((y - bottom) / 16);
  set.begin(x0, y, z0);
  for (let i = -1; i <= 2; i++) for (let k = -1; k <= 2; k++) {
    const mine = i >= 0 && i <= 1 && k >= 0 && k <= 1;
    set.add(x0 + i * 16, bottom, z0 + k * 16, x0 + i * 16, top, z0 + k * 16, mine ? HERE : AROUND);
  }
  const ring = (at: number, color: number): void => {
    set.add(x0, at, z0, x0 + 16, at, z0, color); set.add(x0 + 16, at, z0, x0 + 16, at, z0 + 16, color);
    set.add(x0 + 16, at, z0 + 16, x0, at, z0 + 16, color); set.add(x0, at, z0 + 16, x0, at, z0, color);
  };
  for (let at = bottom; at <= top; at += 16) ring(at, SECTION);
  // a net of four blocks on the sides of the section one is in
  const low = Math.max(bottom, bottom + own * 16), high = Math.min(top, low + 16);
  if (low < bottom || low >= top) return;
  for (let k = 4; k < 16; k += 4) {
    ring(low + k, HERE);
    for (const [px, pz] of [[x0 + k, z0], [x0 + k, z0 + 16], [x0, z0 + k], [x0 + 16, z0 + k]]) set.add(px, low, pz, px, high, pz, HERE);
  }
}

/** The box of every one within `far` blocks, a line at its eyes and one where it looks. `except`: one looks out of this one. */
export function hitboxes(set: LineSet, who: Iterable<Who>, from: { x: number; y: number; z: number }, far: number, except: number | null = null): void {
  set.begin(from.x, from.y, from.z);
  for (const w of who) {
    if (w.id === except || Math.abs(w.x - from.x) > far || Math.abs(w.y - from.y) > far || Math.abs(w.z - from.z) > far) continue;
    const r = w.width / 2, eye = w.y + w.eye;
    set.box(w.x - r, w.y, w.z - r, w.x + r, w.y + w.height, w.z + r, 0xffffff);
    if (!w.alive) continue;
    set.add(w.x - r, eye, w.z - r, w.x + r, eye, w.z - r, 0xff4a4a); set.add(w.x + r, eye, w.z - r, w.x + r, eye, w.z + r, 0xff4a4a);
    set.add(w.x + r, eye, w.z + r, w.x - r, eye, w.z + r, 0xff4a4a); set.add(w.x - r, eye, w.z + r, w.x - r, eye, w.z - r, 0xff4a4a);
    const [dx, dy, dz] = forward(w.yaw, w.pitch);
    set.add(w.x, eye, w.z, w.x + dx * 2, eye + dy * 2, w.z + dz * 2, 0x54b8ff);
  }
}

// ---- light on the ground ---------------------------------------------------------------------------------------------

/** What it asks of the blocks around the camera (world/box.ts `WorldBox`). */
export interface Ground { shapeAt(x: number, y: number, z: number): number; opaqueAt(x: number, y: number, z: number): boolean }
/** Something stands up to the top of the block. */
const FULL = 16;

/** Places one can stand on around a point: x, y, z of the open block over the ground, in turn. `reach`: blocks to each side, `up` over and under it. */
export function footing(g: Ground, x: number, y: number, z: number, reach: number, up: number): Int32Array {
  const out: number[] = [], cx = Math.floor(x), cy = Math.floor(y), cz = Math.floor(z);
  for (let bz = cz - reach; bz <= cz + reach; bz++) for (let bx = cx - reach; bx <= cx + reach; bx++) for (let by = cy - up; by <= cy + up; by++) {
    if (g.shapeAt(bx, by - 1, bz) === FULL && !g.shapeAt(bx, by, bz) && !g.shapeAt(bx, by + 1, bz)) { out.push(bx, by, bz); by++; }
  }
  return Int32Array.from(out);
}

export interface Marks { /** x, y, z and light (sky << 4 | block) in turn. */ at: Int32Array; spawn: Spawn[]; count: number }

/**
 * The places of `footing` with their light and what may come there. `states`: of the ground and of the open block, in turn;
 * `light`: of the open block. `all`: also where nothing spawns.
 */
export function groundMarks(at: Int32Array, light: ArrayLike<number>, states: ArrayLike<number>, book: Pick<BlockBook, 'spawnable'>, rule: SpawnRule, all: boolean): Marks {
  const out: number[] = [], spawn: Spawn[] = [];
  for (let i = 0; i < at.length / 3; i++) {
    const l = light[i], what = book.spawnable(states[i * 2], states[i * 2 + 1]) ? spawnsAt(rule, l) : 'never';
    if (what === 'never' && !all) continue;
    out.push(at[i * 3], at[i * 3 + 1], at[i * 3 + 2], l);
    spawn.push(what);
  }
  return { at: Int32Array.from(out), spawn, count: spawn.length };
}

// ---- one block -------------------------------------------------------------------------------------------------------

/** What the block card says, line by line. */
export function blockCard(book: BlockBook, state: number, light: number, at: { x: number; y: number; z: number }, biome: string | undefined): { title: string; lines: string[] } {
  return {
    title: blockWords(book.name(state)),
    lines: [...book.properties(state), `at ${at.x} ${at.y} ${at.z}`, `light: sky ${light >> 4}, blocks ${light & 15}`, ...(biome ? [`biome: ${blockWords(biome).toLowerCase()}`] : [])],
  };
}
