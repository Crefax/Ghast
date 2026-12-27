/** Order of the blended quads of a section: far to near, so that glass and water mix over what is behind them. */
import { POS_BIAS, POS_SCALE, QUAD_WORDS } from './vertex.js';

/** The centre of every quad (x, y, z in the section), or null when any order is right: all quads in one plane. */
export function quadCentres(words: Uint32Array): Float32Array | null {
  const n = words.length / QUAD_WORDS;
  if (n < 2) return null;
  const out = new Float32Array(n * 3);
  // the plane all quads so far lie in, per axis; -1 when there is none
  let px = words[0] & 32767, py = words[0] >>> 15 & 32767, pz = words[1] & 32767;
  for (let q = 0; q < n; q++) {
    let sx = 0, sy = 0, sz = 0;
    for (let v = 0; v < 4; v++) {
      const a = words[q * QUAD_WORDS + v * 4], x = a & 32767, y = a >>> 15 & 32767, z = words[q * QUAD_WORDS + v * 4 + 1] & 32767;
      sx += x; sy += y; sz += z;
      if (x !== px) px = -1;
      if (y !== py) py = -1;
      if (z !== pz) pz = -1;
    }
    out[q * 3] = sx / (4 * POS_SCALE) - POS_BIAS;
    out[q * 3 + 1] = sy / (4 * POS_SCALE) - POS_BIAS;
    out[q * 3 + 2] = sz / (4 * POS_SCALE) - POS_BIAS;
  }
  return px < 0 && py < 0 && pz < 0 ? out : null;
}

let distance = new Float32Array(256);

/** Quad numbers from the farthest to the nearest, seen from a point given relative to the section's corner. */
export function farToNear(centres: Float32Array, x: number, y: number, z: number): Uint16Array {
  const n = centres.length / 3;
  if (distance.length < n) distance = new Float32Array(n * 2);
  const order = new Uint16Array(n);
  for (let q = 0; q < n; q++) {
    const dx = centres[q * 3] - x, dy = centres[q * 3 + 1] - y, dz = centres[q * 3 + 2] - z;
    distance[q] = dx * dx + dy * dy + dz * dz;
    order[q] = q;
  }
  return order.sort((a, b) => distance[b] - distance[a] || a - b);
}
