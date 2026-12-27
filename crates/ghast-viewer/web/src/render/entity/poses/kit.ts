/** What the poses are made of. A pose moves the joints of its rig from their places at rest. */
import type { Player } from '../clips.js';
import type { Joint, Rig } from '../rig.js';
import type { View } from '../view.js';

export type Pose = (v: View) => void;
/** Finds the joints once; `clip` gives the data's keyframe animations by field name (`walk_animation`). */
export type PoseOf = (rig: Rig, clip: (field: string) => Player) => Pose;

export const { sin, cos, abs, min, max, PI, sqrt } = Math;
export const DEG = PI / 180;
/** Steps of the common walk per unit of the walk's way. */
export const STEP = 0.6662;

export const mix = (k: number, a: number, b: number): number => a + (b - a) * k;
export const clamp = (v: number, lo: number, hi: number): number => (v < lo ? lo : v > hi ? hi : v);
export const wrapPi = (a: number): number => { const d = (((a + PI) % (2 * PI)) + 2 * PI) % (2 * PI) - PI; return d; };
/** Between two angles, the short way round. */
export const mixAngle = (k: number, a: number, b: number): number => a + wrapPi(b - a) * k;
/** Up and down between 1 and -1 in straight lines, once in `period`. */
export const triangle = (t: number, period: number): number => (abs((t % period) - period * 0.5) - period * 0.25) / (period * 0.25);

export const look = (head: Joint, v: View): void => { head.rx = v.headX; head.ry = v.headY; };

/** The four legs of a beast. */
export interface Legs { rightHind: Joint; leftHind: Joint; rightFront: Joint; leftFront: Joint }
export const legsOf = (r: Rig): Legs => ({
  rightHind: r.joint('right_hind_leg'), leftHind: r.joint('left_hind_leg'), rightFront: r.joint('right_front_leg'), leftFront: r.joint('left_front_leg'),
});
/** Two and two in turn, across. */
export function trot(l: Legs, v: View, wide = 1.4): void {
  const a = cos(v.pos * STEP) * wide * v.speed;
  l.rightHind.rx = l.leftFront.rx = a;
  l.leftHind.rx = l.rightFront.rx = -a;
}
/** Two legs in turn. */
export function stride(right: Joint, left: Joint, v: View, wide = 1.4): void {
  const a = cos(v.pos * STEP) * wide * v.speed;
  right.rx = a; left.rx = -a;
}

/** Second skins that hang on the root beside the part they cover (before 26.x) go where that one goes. */
export function covers(r: Rig, pairs: ReadonlyArray<readonly [cover: string, part: string]>): () => void {
  const loose: Array<[Joint, Joint]> = [];
  for (const [cover, part] of pairs) {
    const c = r.find(cover), p = r.find(part);
    if (c && p && c.parent !== p.index) loose.push([c, p]);
  }
  return () => { for (const [c, p] of loose) c.copy(p); };
}

/** Runs one pose after another. */
export const also = (a: PoseOf, b: PoseOf): PoseOf => (r, clip) => { const pa = a(r, clip), pb = b(r, clip); return (v) => { pa(v); pb(v); }; };
