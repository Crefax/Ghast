/**
 * The world border at a moment. The server tells it once per change (`BORDER`); where a moving one is goes by the bot's
 * client ticks, as in the game. No GL and no DOM.
 */
import type { BorderInfo } from './shared/protocol2.js';

/** So far out a side is at most when the server says nothing of it. */
const MAX = 29_999_984;

/**
 * Its sides (world coordinates), how wide it would be without the limit that may cut each of them, what it does (−1 shrinks,
 * 0 stands, 1 grows) and by how many blocks of that width a tick.
 */
export interface Sides { x0: number; z0: number; x1: number; z1: number; size: number; way: -1 | 0 | 1; speed: number }

export const sides = (): Sides => ({ x0: 0, z0: 0, x1: 0, z1: 0, size: 0, way: 0, speed: 0 });

/** The game's colours for one that shrinks, stands and grows. */
const COLORS = [0xff3030, 0x20a0ff, 0x40ff80] as const;
export const borderColor = (way: Sides['way']): number => COLORS[way + 1];

/** Where it is at a client tick (with its fraction); fills `out`. */
export function borderAt(b: BorderInfo, tick: number, out: Sides): Sides {
  const { x, z, size, to = size, left = 0, at = 0, max = MAX } = b, ticks = left / 50, t = ticks > 0 ? Math.max(0, Math.min(1, (tick - at) / ticks)) : 1;
  const half = (out.size = t < 1 ? size + (to - size) * t : to) / 2, cut = (v: number): number => Math.max(-max, Math.min(max, v));
  out.x0 = cut(x - half); out.x1 = cut(x + half); out.z0 = cut(z - half); out.z1 = cut(z + half);
  out.way = t < 1 ? (Math.sign(to - size) as Sides['way']) : 0;
  out.speed = t < 1 ? Math.abs(to - size) / ticks : 0;
  return out;
}

/** Blocks from a place to the nearest side, less than 0 outside. */
export const inside = (s: Sides, x: number, z: number): number => Math.min(x - s.x0, s.x1 - x, z - s.z0, s.z1 - z);

/**
 * How red the edges of the bot's picture get, 0..1: it is nearer to the border than the warning distance, or than a moving
 * one comes in the warning time (which 26.x counts in ticks, versions before in seconds), but no farther than it will go.
 */
export function warning(b: BorderInfo, s: Sides, x: number, z: number, inTicks: boolean): number {
  const goes = s.way ? Math.abs((b.to ?? b.size) - s.size) : 0;
  const within = Math.max(b.warnBlocks, Math.min(s.speed * b.warnTime * (inTicks ? 1 : 20), goes)), d = inside(s, x, z);
  return d < within ? Math.max(0, Math.min(1, 1 - d / within)) : 0;
}
