/** Meshes no model file has: flat pictures, beams, threads, the arrows of the older versions. Lengths are blocks. */
import type { Batch, Mesh } from './batch.js';
import { VertexWriter } from './rig.js';

type V3 = readonly [number, number, number];
type V2 = readonly [number, number];

/** Texels of the picture along a ray. */
export const RAY = 64;

export class Handmade {
  private readonly made = new Map<string, Mesh>();

  constructor(private readonly batch: Batch) {}

  private once(key: string, write: (w: VertexWriter) => void): Mesh {
    let m = this.made.get(key);
    if (!m) { const w = new VertexWriter(); write(w); this.made.set(key, m = this.batch.mesh(w)); }
    return m;
  }

  /**
   * A picture that looks to +z, from x0, y0 to x1, y1; `uv`: left, top, right, bottom of it. Lit as if it looked up, as
   * the game does with all that turns to the camera. `layer`: of the block textures.
   */
  sprite(uv: readonly [number, number, number, number] = [0, 0, 1, 1], at: readonly [number, number, number, number] = [-0.5, -0.5, 0.5, 0.5], layer = 0, normal: V3 = [0, 1, 0]): Mesh {
    const [x0, y0, x1, y1] = at, [u0, v0, u1, v1] = uv;
    return this.once(`s ${uv} ${at} ${layer} ${normal}`, (w) => quad(w, [[x0, y1, 0], [x0, y0, 0], [x1, y0, 0], [x1, y1, 0]], [[u0, v0], [u0, v1], [u1, v1], [u1, v0]], normal, layer));
  }

  /** The unit square with its picture, y down: for text, counted in pixels of the font. */
  page(): Mesh { return this.once('page', (w) => quad(w, [[0, 0, 0], [0, 1, 0], [1, 1, 0], [1, 0, 0]], [[0, 0], [0, 1], [1, 1], [1, 0]], [0, 0, 1])); }

  /** The unit square on the ground, seen from above; `uv` as x and z. */
  ground(): Mesh { return this.once('ground', (w) => quad(w, [[0, 0, 0], [0, 0, 1], [1, 0, 1], [1, 0, 0]], [[0, 0], [0, 1], [1, 1], [1, 0]], [0, 1, 0])); }

  /** Four sides around the y axis from 0 to 1, without ends: with corners on the axes, or (`square`) sides across them. */
  shaft(square: boolean): Mesh {
    const c: V2[] = square ? [[-1, -1], [1, -1], [1, 1], [-1, 1]] : [[0, 1], [1, 0], [0, -1], [-1, 0]];
    return this.once(`shaft ${square}`, (w) => c.forEach(([x, z], i) => { const [a, b] = c[(i + 1) % 4]; quad(w, [[x, 1, z], [x, 0, z], [a, 0, b], [a, 1, b]], [[1, 1], [1, 0], [0, 0], [0, 1]], [0, 1, 0]); }));
  }

  /** A part of a crystal's beam: along z from `a` to `b` (0..1), wider as it goes. v runs along it. */
  cone(a: number, b: number): Mesh {
    const n = 8, r = (t: number): number => 0.75 * (0.2 + 0.8 * t), p = (i: number, t: number): V3 => [Math.sin(i / n * 2 * Math.PI) * r(t), Math.cos(i / n * 2 * Math.PI) * r(t), t];
    return this.once(`cone ${a} ${b}`, (w) => { for (let i = 0; i < n; i++) quad(w, [p(i, a), p(i, b), p(i + 1, b), p(i + 1, a)], [[i / n, a], [i / n, b], [(i + 1) / n, b], [(i + 1) / n, a]], [0, 1, 0]); });
  }

  /** A ray of light from the origin up to y 1, three-sided; the picture's left end is at its start. */
  ray(): Mesh {
    return this.once('ray', (w) => {
      const c: V3[] = [[-0.8660254, 1, -0.5], [0.8660254, 1, -0.5], [0, 1, 1]], o: V3 = [0, 0, 0], a = 0.5 / RAY, b = 1 - a;
      for (let i = 0; i < 3; i++) quad(w, [o, o, c[i], c[(i + 1) % 3]], [[a, 0.5], [a, 0.5], [b, 0.5], [b, 0.5]], [0, 1, 0]);
    });
  }

  /** A guardian's beam: two bands across each other up the y axis, with the left half of the picture. */
  bands(): Mesh {
    return this.once('bands', (w) => {
      for (const [x, z] of [[0.2, 0], [0, 0.2]]) quad(w, [[-x, 1, -z], [-x, 0, -z], [x, 0, z], [x, 1, z]], [[0.4999, 1], [0.4999, 0], [0, 0], [0, 1]], [0, 1, 0]);
    });
  }

  /** An arrow before 26.1: two pictures across each other and a square behind the feathers, each with both its sides, along x; blocks. */
  arrow(): Mesh {
    return this.once('arrow', (w) => {
      const k = 0.05625, at = (x: number, y: number, z: number, turn: number): V3 => {
        const a = Math.PI / 4 + turn * Math.PI / 2, c = Math.cos(a), s = Math.sin(a);
        return [(x - 4) * k, (y * c - z * s) * k, (y * s + z * c) * k];
      };
      for (const s of [1, -1]) quad(w, [at(-7, -2, -2 * s, 0), at(-7, -2, 2 * s, 0), at(-7, 2, 2 * s, 0), at(-7, 2, -2 * s, 0)], [[0, 5 / 32], [5 / 32, 5 / 32], [5 / 32, 10 / 32], [0, 10 / 32]], [-s, 0, 0]);
      for (let i = 1; i <= 4; i++) {
        const a = Math.PI / 4 + i * Math.PI / 2;
        quad(w, [at(-8, -2, 0, i), at(8, -2, 0, i), at(8, 2, 0, i), at(-8, 2, 0, i)], [[0, 0], [0.5, 0], [0.5, 5 / 32], [0, 5 / 32]], [0, -Math.sin(a), Math.cos(a)]);
      }
    });
  }

  /** A painting of w × h blocks, looking to -z: the front, or its back and edges. */
  painting(w: number, h: number, front: boolean, [u0, v0, u1, v1]: readonly [number, number, number, number]): Mesh {
    const x = w / 2, y = h / 2, d = 1 / 32;
    return this.once(`painting ${w} ${h} ${front} ${u0} ${v0} ${u1} ${v1}`, (out) => {
      if (front) { quad(out, [[x, y, -d], [x, -y, -d], [-x, -y, -d], [-x, y, -d]], [[u0, v0], [u0, v1], [u1, v1], [u1, v0]], [0, 0, -1]); return; }
      const du = (u1 - u0) / 16, dv = (v1 - v0) / 16;
      for (let i = 0; i < w; i++) {
        const a = i - x, b = a + 1;
        for (let k = 0; k < h; k++) { const c = k - y; quad(out, [[a, c + 1, d], [a, c, d], [b, c, d], [b, c + 1, d]], [[u0, v0], [u0, v1], [u1, v1], [u1, v0]], [0, 0, 1]); }
        quad(out, [[a, y, -d], [a, y, d], [b, y, d], [b, y, -d]], [[u0, v0], [u0, v0 + dv], [u1, v0 + dv], [u1, v0]], [0, 1, 0]);
        quad(out, [[a, -y, d], [a, -y, -d], [b, -y, -d], [b, -y, d]], [[u0, v0], [u0, v0 + dv], [u1, v0 + dv], [u1, v0]], [0, -1, 0]);
      }
      for (let k = 0; k < h; k++) {
        const c = k - y;
        quad(out, [[-x, c + 1, -d], [-x, c, -d], [-x, c, d], [-x, c + 1, d]], [[u0, v0], [u0, v1], [u0 + du, v1], [u0 + du, v0]], [-1, 0, 0]);
        quad(out, [[x, c + 1, d], [x, c, d], [x, c, -d], [x, c + 1, -d]], [[u0, v0], [u0, v1], [u0 + du, v1], [u0 + du, v0]], [1, 0, 0]);
      }
    });
  }

  /** A box from 0 to 1, every side with the whole picture. */
  box(): Mesh {
    return this.once('box', (w) => {
      const uv: V2[] = [[0, 0], [0, 1], [1, 1], [1, 0]];
      quad(w, [[0, 1, 1], [0, 0, 1], [1, 0, 1], [1, 1, 1]], uv, [0, 0, 1]); quad(w, [[1, 1, 0], [1, 0, 0], [0, 0, 0], [0, 1, 0]], uv, [0, 0, -1]);
      quad(w, [[0, 1, 0], [0, 0, 0], [0, 0, 1], [0, 1, 1]], uv, [-1, 0, 0]); quad(w, [[1, 1, 1], [1, 0, 1], [1, 0, 0], [1, 1, 0]], uv, [1, 0, 0]);
      quad(w, [[0, 1, 0], [0, 1, 1], [1, 1, 1], [1, 1, 0]], uv, [0, 1, 0]); quad(w, [[0, 0, 1], [0, 0, 0], [1, 0, 0], [1, 0, 1]], uv, [0, -1, 0]);
    });
  }
}

/** Two triangles; the corners against the clock seen from the front. */
function quad(w: VertexWriter, p: readonly V3[], uv: readonly V2[], n: V3, layer = 0): void {
  for (const i of [0, 1, 2, 0, 2, 3]) w.vertex(...p[i], ...uv[i], ...n, 0, layer);
}
