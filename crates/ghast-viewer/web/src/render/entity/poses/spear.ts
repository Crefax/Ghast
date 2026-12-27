/** Spears: held level and thrust forward while they are used, and the stab. */
import type { Joint } from '../rig.js';
import type { View } from '../view.js';
import { DEG, PI, clamp, cos, sin } from './kit.js';

/** Ticks until it is raised, and from the start until the rider is no longer thrown, no longer pushed back, no longer hurt. */
const TIMES: Record<string, [delay: number, dismount: number, knockback: number, damage: number]> = {
  wooden: [15, 100, 200, 300], stone: [14, 90, 180, 275], copper: [13, 80, 165, 250], golden: [14, 70, 170, 275], iron: [12, 50, 135, 225],
  diamond: [10, 60, 130, 200], netherite: [8, 50, 110, 175],
};
/** How far a used spear goes forward, blocks. */
export const FORWARD = 0.38;

export const part = (t: number, from: number, to: number): number => clamp((t - from) / (to - from), 0, 1);
const inOutSine = (x: number): number => -(cos(PI * x) - 1) / 2;
const outQuart = (x: number): number => 1 - (1 - x) ** 4;
const outCubic = (x: number): number => 1 - (1 - x) ** 3;
export const inQuad = (x: number): number => x * x;
export const outBack = (x: number): number => 1 + 2.70158 * (x - 1) ** 3 + 1.70158 * (x - 1) ** 2;
export const inOutBack = (x: number): number => (x < 0.5 ? (4 * x * x * (7.189819 * x - 2.5949095)) / 2 : ((2 * x - 2) ** 2 * (3.5949095 * (x * 2 - 2) + 2.5949095) + 2) / 2);
export const inOutExpo = (x: number): number => (x <= 0 ? 0 : x >= 1 ? 1 : x < 0.5 ? 2 ** (20 * x - 10) / 2 : (2 - 2 ** (-20 * x + 10)) / 2);
const inOutElastic = (x: number): number => {
  if (x <= 0) return 0;
  if (x >= 1) return 1;
  const s = sin((20 * x - 11.125) * (2 * PI / 4.5));
  return x < 0.5 ? -(2 ** (20 * x - 10) * s) / 2 : (2 ** (-20 * x + 10) * s) / 2 + 1;
};
const outCirc = (x: number): number => Math.sqrt(1 - (x - 1) ** 2);
const inCirc = (x: number): number => 1 - Math.sqrt(1 - x * x);

/** Where a spear is in its use after `t` ticks; every number 0..1 but the last two (a swaying that grows). */
export interface Thrust { raise: number; raise1: number; raise2: number; raise3: number; sway: number; lower: number; back: number; swing: number; slow: number; fast: number }

export function thrust(item: string | undefined, t: number): Thrust {
  const [delay, dismount, knockback, damage] = TIMES[item?.replace(/^minecraft:/, '').replace(/_spear$/, '') ?? ''] ?? TIMES.iron;
  const raise = part(t, 0, delay), tired = dismount + delay, sinking = knockback + delay, over = damage + delay;
  const sway = part(t, tired - 20, tired), back = part(t, over - 5, over);
  const swing = 2 * outCirc(sway) - 2 * inCirc(back);
  return {
    raise, raise1: part(raise, 0, 0.5), raise2: part(raise, 0.5, 0.8), raise3: part(raise, 0.8, 1),
    sway, lower: outCubic(inOutElastic(part(t - 20, sinking - 40, sinking))), back, swing,
    slow: sin(t * 19 * DEG) * swing, fast: sin(t * 30 * DEG) * swing,
  };
}

/** The arm that holds one. `side`: 1 the right one. */
export function spearArm(arm: Joint, head: Joint, v: View, side: 1 | -1): void {
  arm.ry = clamp(-0.1 * side + head.ry, -60 * DEG, 60 * DEG);
  arm.rx = clamp(-PI / 2 + head.rx + 0.8 - (v.gliding || v.swim > 0 ? 0.9599311 : 0), -120 * DEG, 30 * DEG);
  const item = side > 0 ? v.rightItem : v.leftItem;
  if (v.useTicks <= 0 || !item || !v.using || v.useLeft !== side < 0) return;
  const t = thrust(item.id, v.useTicks);
  arm.ry -= side * t.fast * DEG * t.swing;
  arm.rz -= side * t.slow * DEG * t.swing * 0.5;
  arm.rx += DEG * (-40 * t.raise1 + 30 * t.raise2 - 20 * t.raise3 + 20 * t.lower + 10 * t.back + 0.6 * t.slow * t.swing);
}

/** A stab: the arm goes back, forward and slowly down again; the body's turn leaves the arms alone. */
export function spearBlow(b: { body: Joint; rightArm: Joint; leftArm: Joint }, t: number, arm: Joint): void {
  b.rightArm.ry -= b.body.ry; b.leftArm.ry -= b.body.ry; b.leftArm.rx -= b.body.ry;
  arm.rx += (90 * inOutSine(part(t, 0, 0.05)) - 120 * inQuad(part(t, 0.05, 0.2)) + 30 * inOutExpo(part(t, 0.4, 1))) * DEG;
}

/** How much a hit shakes a used spear, `t` ticks after it. */
export const hitShake = (t: number): number => 0.4 * (outQuart(part(t, 1, 3)) - inOutSine(part(t, 3, 10)));
export { inOutSine };
