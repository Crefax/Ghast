/**
 * Affine matrices of three rows (rig.ts `Mat34`) that are built up step by step: each function puts one more step
 * before what the matrix does already, m = m · step, as a stack of poses does.
 */
import type { Mat34 } from './rig.js';

export const mat34 = (): Mat34 => { const m = new Float32Array(12); m[0] = m[5] = m[10] = 1; return m; };
export function identity(m: Mat34): Mat34 { m.fill(0); m[0] = m[5] = m[10] = 1; return m; }
export function copy(out: Mat34, m: Mat34): Mat34 { out.set(m); return out; }

export function translate(m: Mat34, x: number, y: number, z: number): Mat34 {
  for (let i = 0; i < 12; i += 4) m[i + 3] += m[i] * x + m[i + 1] * y + m[i + 2] * z;
  return m;
}
export function scale(m: Mat34, x: number, y = x, z = x): Mat34 {
  for (let i = 0; i < 12; i += 4) { m[i] *= x; m[i + 1] *= y; m[i + 2] *= z; }
  return m;
}
export function rotateX(m: Mat34, a: number): Mat34 {
  const c = Math.cos(a), s = Math.sin(a);
  for (let i = 0; i < 12; i += 4) { const y = m[i + 1], z = m[i + 2]; m[i + 1] = y * c + z * s; m[i + 2] = z * c - y * s; }
  return m;
}
export function rotateY(m: Mat34, a: number): Mat34 {
  const c = Math.cos(a), s = Math.sin(a);
  for (let i = 0; i < 12; i += 4) { const x = m[i], z = m[i + 2]; m[i] = x * c - z * s; m[i + 2] = x * s + z * c; }
  return m;
}
export function rotateZ(m: Mat34, a: number): Mat34 {
  const c = Math.cos(a), s = Math.sin(a);
  for (let i = 0; i < 12; i += 4) { const x = m[i], y = m[i + 1]; m[i] = x * c + y * s; m[i + 1] = y * c - x * s; }
  return m;
}
/** A turn given as a quaternion. */
export function rotateQ(m: Mat34, x: number, y: number, z: number, w: number): Mat34 {
  const r = [1 - 2 * (y * y + z * z), 2 * (x * y - z * w), 2 * (x * z + y * w), 2 * (x * y + z * w), 1 - 2 * (x * x + z * z), 2 * (y * z - x * w), 2 * (x * z - y * w), 2 * (y * z + x * w), 1 - 2 * (x * x + y * y)];
  for (let i = 0; i < 12; i += 4) {
    const a = m[i], b = m[i + 1], c = m[i + 2];
    m[i] = a * r[0] + b * r[3] + c * r[6]; m[i + 1] = a * r[1] + b * r[4] + c * r[7]; m[i + 2] = a * r[2] + b * r[5] + c * r[8];
  }
  return m;
}
/** m · n into `out` (which may be one of them). */
export function multiply(out: Mat34, m: Mat34, n: Mat34): Mat34 {
  for (let i = 0; i < 12; i += 4) {
    const a = m[i], b = m[i + 1], c = m[i + 2], d = m[i + 3];
    T[i] = a * n[0] + b * n[4] + c * n[8]; T[i + 1] = a * n[1] + b * n[5] + c * n[9]; T[i + 2] = a * n[2] + b * n[6] + c * n[10];
    T[i + 3] = a * n[3] + b * n[7] + c * n[11] + d;
  }
  out.set(T);
  return out;
}
const T = new Float32Array(12);
/** Where a point goes. */
export function apply(m: Mat34, x: number, y: number, z: number, out: [number, number, number] = [0, 0, 0]): [number, number, number] {
  out[0] = m[0] * x + m[1] * y + m[2] * z + m[3]; out[1] = m[4] * x + m[5] * y + m[6] * z + m[7]; out[2] = m[8] * x + m[9] * y + m[10] * z + m[11];
  return out;
}
