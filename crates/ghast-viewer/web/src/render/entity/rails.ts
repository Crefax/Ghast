/** How a minecart lies on the rail below it: the client puts it on the middle of the track and along it. */
import type { BlockFacts } from './blockfacts.js';

type End = readonly [x: number, y: number, z: number];
/** The two ends of a track, in blocks from its middle: -1 below where it comes up from. */
const ENDS: Record<string, readonly [End, End]> = {
  north_south: [[0, 0, -1], [0, 0, 1]], east_west: [[-1, 0, 0], [1, 0, 0]],
  ascending_east: [[-1, -1, 0], [1, 0, 0]], ascending_west: [[-1, 0, 0], [1, -1, 0]], ascending_north: [[0, 0, -1], [0, -1, 1]], ascending_south: [[0, -1, -1], [0, 0, 1]],
  south_east: [[0, 0, 1], [1, 0, 0]], south_west: [[0, 0, 1], [-1, 0, 0]], north_west: [[0, 0, -1], [-1, 0, 0]], north_east: [[0, 0, -1], [1, 0, 0]],
};
const SHAPES = Object.keys(ENDS);

/** The shape of a rail, undefined for other blocks. */
export function railShape(facts: BlockFacts, state: number): string | undefined {
  const name = facts.name(state);
  if (!/(^|_)rail$/.test(name)) return undefined;
  if (!facts.legacy) return facts.property(state, 'shape');
  // (only plain rails bend; the others have a switch in the fourth bit)
  return SHAPES[state & (name === 'rail' ? 15 : 7)];
}

export interface Track { shape: string; x: number; y: number; z: number }

/** The point of the track (its block is at `t`) nearest to a place. */
function on({ shape, x: bx, y: by, z: bz }: Track, x: number, z: number): [number, number, number] {
  const [a, b] = ENDS[shape], x0 = bx + 0.5 + a[0] / 2, y0 = by + 0.0625 + a[1] / 2, z0 = bz + 0.5 + a[2] / 2;
  const dx = (b[0] - a[0]) / 2, dy = b[1] - a[1], dz = (b[2] - a[2]) / 2;
  const t = dx === 0 ? z - bz : dz === 0 ? x - bx : ((x - x0) * dx + (z - z0) * dz) * 2;
  return [x0 + dx * t, y0 + dy * t + (dy < 0 ? 1 : dy > 0 ? 0.5 : 0), z0 + dz * t];
}

export interface Lie { x: number; y: number; z: number; yaw: number; pitch: number }

/** Where a cart at x, z goes: its middle, and the angles the game turns it by (degrees; pitch is the game's, a bit less than the slope). */
export function lie(t: Track, x: number, z: number): Lie | null {
  const ends = ENDS[t.shape];
  if (!ends) return null;
  const [a, b] = ends, l = Math.hypot(b[0] - a[0], b[2] - a[2]) / 0.3, dx = (b[0] - a[0]) / l, dz = (b[2] - a[2]) / l;
  const p = on(t, x, z), front = on(t, x + dx, z + dz), back = on(t, x - dx, z - dz), way = back.map((v, i) => v - front[i]), n = Math.hypot(...way) || 1;
  return { x: p[0], y: (front[1] + back[1]) / 2, z: p[2], yaw: Math.atan2(way[2], way[0]) * 180 / Math.PI, pitch: Math.atan(way[1] / n) * 73 };
}
