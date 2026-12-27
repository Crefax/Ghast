/**
 * What the bot's own steps do to its view, tick by tick, as the game counts it (no GL, so the tests check it): the walked
 * distance and the bobbing that comes of it, the tilt of a hit and of a fall, how long an item has been in use, and the
 * height of the eyes. The arms in the picture are firsthand.ts.
 */
import { mat4, multiply, type Mat4 } from '../../math.js';

const PI = Math.PI;
const DEG = PI / 180;

/** Ticks the view is tilted after a hit, and ticks a death takes. */
export const HURT_TICKS = 10, DEATH_TICKS = 20;

// ---- matrices with the game's semantics (post-multiplied, degrees) ---------------------------------------------

export function translate(m: Mat4, x: number, y: number, z: number): Mat4 {
  m[12] += m[0] * x + m[4] * y + m[8] * z; m[13] += m[1] * x + m[5] * y + m[9] * z;
  m[14] += m[2] * x + m[6] * y + m[10] * z; m[15] += m[3] * x + m[7] * y + m[11] * z;
  return m;
}
export function rotate(m: Mat4, deg: number, ax: number, ay: number, az: number): Mat4 {
  if (!deg) return m;
  const r = mat4(), c = Math.cos(deg * DEG), s = Math.sin(deg * DEG), t = 1 - c;
  r[0] = t * ax * ax + c; r[1] = t * ax * ay + s * az; r[2] = t * ax * az - s * ay;
  r[4] = t * ax * ay - s * az; r[5] = t * ay * ay + c; r[6] = t * ay * az + s * ax;
  r[8] = t * ax * az + s * ay; r[9] = t * ay * az - s * ax; r[10] = t * az * az + c;
  return multiply(m, m, r);
}

// ---- first person ---------------------------------------------------------------------------------------------

/** The bot's view state: walked distance, bob and tilt, this tick and the last. */
export interface FirstPerson {
  acc: number; x: number; y: number; z: number; init: boolean;
  walked: number; prevWalked: number;
  bob: number; prevBob: number; tilt: number; prevTilt: number;
  /** Ticks left of the last hit (the camera tilt). */
  hurt: number;
  /** Ticks the held item has been used (eating, blocking, the bow), −1 when not. */
  use: number;
}

export function firstPerson(): FirstPerson {
  return { acc: 0, x: 0, y: 0, z: 0, init: false, walked: 0, prevWalked: 0, bob: 0, prevBob: 0, tilt: 0, prevTilt: 0, hurt: 0, use: -1 };
}

/** One game tick at a position; `using`: the held item is in use. */
export function stepFirstPerson(f: FirstPerson, x: number, y: number, z: number, onGround: boolean, using: boolean): void {
  if (!f.init) { f.init = true; f.x = x; f.y = y; f.z = z; }
  const dx = x - f.x, dy = y - f.y, dz = z - f.z;
  f.x = x; f.y = y; f.z = z;
  const moved = Math.sqrt(dx * dx + dz * dz);
  if (moved > 4) return; // a teleport
  f.prevWalked = f.walked; f.walked += moved * 0.6;
  // the bob from the horizontal motion (after ground friction), the tilt from falling
  let b = Math.min(0.1, moved * 0.546), t = Math.atan(-dy * 0.2) * 15;
  if (!onGround) b = 0; else t = 0;
  f.prevBob = f.bob; f.bob += (b - f.bob) * 0.4;
  f.prevTilt = f.tilt; f.tilt += (t - f.tilt) * 0.8;
  if (f.hurt > 0) f.hurt--;
  f.use = using ? f.use + 1 : -1;
}

/** Steps whole ticks for `dtMs` of page time; returns the partial tick (0..1) to draw at. */
export function advanceFirstPerson(f: FirstPerson, dtMs: number, step: () => void): number {
  f.acc += dtMs;
  // a page that was away does not replay minutes of ticks
  if (f.acc > 500) f.acc = 50;
  while (f.acc >= 50) { f.acc -= 50; step(); }
  return f.acc / 50;
}

/** The eye height the camera has (Camera.updateEyeHeight), this tick and the last. */
export interface EyeHeight { now: number; prev: number }

/** One tick towards the pose's eye height: half the way when it eases (1.14 on), else there at once. */
export function stepEye(e: EyeHeight, target: number, eases: boolean): void {
  if (eases) { e.prev = e.now; e.now += (target - e.now) * 0.5; }
  else e.prev = e.now = target;
}
export const eyeAt = (e: EyeHeight, pt: number): number => e.prev + (e.now - e.prev) * pt;

/** GameRenderer.bobViewWhenHurt + bobView: a view-space matrix to put before the camera's rotation. */
export function bobMatrix(out: Mat4, f: FirstPerson, pt: number, bobbing = true): Mat4 {
  out.set(mat4());
  if (f.hurt > 0) {
    const h = Math.sin(((f.hurt - pt) / HURT_TICKS) ** 4 * PI);
    rotate(out, -h * 14, 0, 0, 1);
  }
  if (!bobbing) return out;
  const d = f.walked - f.prevWalked;
  const w = -(f.walked + d * pt);
  const b = f.prevBob + (f.bob - f.prevBob) * pt, t = f.prevTilt + (f.tilt - f.prevTilt) * pt;
  translate(out, Math.sin(w * PI) * b * 0.5, -Math.abs(Math.cos(w * PI) * b), 0);
  rotate(out, Math.sin(w * PI) * b * 3, 0, 0, 1);
  rotate(out, Math.abs(Math.cos(w * PI - 0.2) * b) * 5, 1, 0, 0);
  rotate(out, t, 1, 0, 0);
  return out;
}
