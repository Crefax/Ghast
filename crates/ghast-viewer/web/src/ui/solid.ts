/**
 * Models drawn in script memory: the items in slots and the player in the inventory. A slot is 16 GUI pixels wide and its
 * picture is kept, so this costs next to nothing, needs no second GL context and gives the texels where the game has them.
 *
 * The view is the game's for the GUI: no perspective, x to the right, y up, z to the viewer; two lights, and a picture's
 * nearest texel.
 */
import { mat4, multiply, type Mat4 } from '../math.js';
import type { Cube, PartTree } from '../shared/entity-data.js';
import { FACE_CORNERS } from '../world/geometry.js';
import { bitmap, over, pixels, swap, times, type Bitmap } from './raster.js';

export type V3 = readonly [number, number, number];

/** One frame of a texture: 0xAABBGGRR, `w * h`. */
export interface Texels { px: Uint32Array; w: number; h: number }

/** A flat four-sided face: corners against the clock seen from outside, the texture's place at each (0..1). */
export interface Quad {
  pos: readonly V3[];
  uv: ReadonlyArray<readonly [number, number]>;
  tex: Texels;
  /** 0xRRGGBB the texture is multiplied with. */
  tint: number;
  /** Not seen from behind. */
  cull: boolean;
  /** Mixed with what is behind it; else a texel is there or not. */
  blend: boolean;
}

// ---- matrices ----------------------------------------------------------------------------------------

export const product = (...m: Mat4[]): Mat4 => m.reduce((a, b) => multiply(mat4(), a, b));
export function moved(x: number, y: number, z: number): Mat4 { const m = mat4(); m[12] = x; m[13] = y; m[14] = z; return m; }
export function scaled(x: number, y = x, z = x): Mat4 { const m = mat4(); m[0] = x; m[5] = y; m[10] = z; return m; }
/** About the axis 0 x, 1 y, 2 z, radians. */
export function turned(axis: 0 | 1 | 2, angle: number): Mat4 {
  const m = mat4(), a = (axis + 1) % 3, b = (axis + 2) % 3, c = Math.cos(angle), s = Math.sin(angle);
  m[a * 4 + a] = c; m[a * 4 + b] = s; m[b * 4 + a] = -s; m[b * 4 + b] = c;
  return m;
}
export function apply(m: Mat4, [x, y, z]: V3): [number, number, number] {
  return [m[0] * x + m[4] * y + m[8] * z + m[12], m[1] * x + m[5] * y + m[9] * z + m[13], m[2] * x + m[6] * y + m[10] * z + m[14]];
}

// ---- light -------------------------------------------------------------------------------------------

const unit = ([x, y, z]: V3): [number, number, number] => { const n = Math.hypot(x, y, z) || 1; return [x / n, y / n, z / n]; };
const dot = (a: V3, b: V3): number => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
const L0 = unit([0.2, 1, -0.7]), L1 = unit([-0.2, 1, 0.7]), PI = Math.PI;

/** The two lights' directions as the game sets them, y up. */
export const LIGHTS = {
  /** Things with volume (blocks). */
  side: [L0, L1].map(l => apply(product(turned(1, 1.0821041), turned(0, 3.2375858), turned(1, -PI / 8), turned(0, (PI * 3) / 4)), l)),
  /** Flat things. (the game turns the lights upside down here: its y looks down) */
  front: [L0, L1].map((l) => { const [x, y, z] = apply(product(turned(1, -PI / 8), turned(0, (PI * 3) / 4)), l); return [x, -y, z] as V3; }),
  /** A figure in a window. */
  figure: [unit([0.2, 1, 1]), unit([-0.2, 1, 0])],
} as const satisfies Record<string, readonly V3[]>;
export type Light = keyof typeof LIGHTS;

// ---- the picture -------------------------------------------------------------------------------------

interface Face { q: Quad; p: Array<[number, number, number]>; shade: number; z: number }

/**
 * The quads in a picture of `w` × `h` pixels. `m` takes them to pixels, from the picture's middle and with y up. Whole
 * texels hide by depth; those that are mixed come after them, from the back to the front.
 */
export function render(quads: readonly Quad[], m: Mat4, w: number, h: number, light: Light): Bitmap {
  const out = bitmap(w, h), px = pixels(out), depth = new Float32Array(w * h).fill(-Infinity), lights = LIGHTS[light];
  // a matrix that mirrors turns every face inside out
  const mirrored = m[0] * (m[5] * m[10] - m[9] * m[6]) - m[4] * (m[1] * m[10] - m[9] * m[2]) + m[8] * (m[1] * m[6] - m[5] * m[2]) < 0;
  const solid: Face[] = [], mixed: Face[] = [];
  for (const q of quads) {
    const p = q.pos.map(c => apply(m, c));
    const a = [p[1][0] - p[0][0], p[1][1] - p[0][1], p[1][2] - p[0][2]], b = [p[2][0] - p[1][0], p[2][1] - p[1][1], p[2][2] - p[1][2]];
    let n = unit([a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]);
    if (mirrored) n = [-n[0], -n[1], -n[2]];
    if (Math.abs(n[2]) < 1e-5 || (q.cull && n[2] < 0)) continue;
    const shade = Math.min(1, (Math.max(0, dot(lights[0], n)) + Math.max(0, dot(lights[1], n))) * 0.6 + 0.4);
    (q.blend ? mixed : solid).push({ q, p, shade, z: (p[0][2] + p[2][2]) / 2 });
  }
  mixed.sort((a, b) => a.z - b.z);
  for (const f of solid) fill(f, px, depth, w, h);
  for (const f of mixed) fill(f, px, depth, w, h);
  return out;
}

function fill({ q, p, shade }: Face, px: Uint32Array, depth: Float32Array, w: number, h: number): void {
  // from corner 0: along the texture's v to corner 1, along its u to corner 3
  const X = (c: V3) => c[0] + w / 2, Y = (c: V3) => h / 2 - c[1];
  const x0 = X(p[0]), y0 = Y(p[0]), ax = X(p[3]) - x0, ay = Y(p[3]) - y0, bx = X(p[1]) - x0, by = Y(p[1]) - y0, det = ax * by - bx * ay;
  if (Math.abs(det) < 1e-9) return;
  const [uv0, uv1, , uv3] = q.uv, { tex, blend } = q;
  const xs = p.map(X), ys = p.map(Y);
  const x1 = Math.max(0, Math.floor(Math.min(...xs))), x2 = Math.min(w, Math.ceil(Math.max(...xs)));
  const y1 = Math.max(0, Math.floor(Math.min(...ys))), y2 = Math.min(h, Math.ceil(Math.max(...ys)));
  const k = Math.round(shade * 255), tint = times(swap((0xff000000 | q.tint) >>> 0), (0xff000000 | (k << 16) | (k << 8) | k) >>> 0);
  for (let y = y1; y < y2; y++) {
    for (let x = x1; x < x2; x++) {
      const dx = x + 0.5 - x0, dy = y + 0.5 - y0, s = (dx * by - dy * bx) / det, t = (dy * ax - dx * ay) / det;
      // (a hair more than the face: two that meet must not leave a gap)
      if (s < -EDGE || t < -EDGE || s > 1 + EDGE || t > 1 + EDGE) continue;
      const z = p[0][2] + s * (p[3][2] - p[0][2]) + t * (p[1][2] - p[0][2]), i = y * w + x;
      if (z < depth[i]) continue;
      const u = uv0[0] + s * (uv3[0] - uv0[0]) + t * (uv1[0] - uv0[0]), v = uv0[1] + s * (uv3[1] - uv0[1]) + t * (uv1[1] - uv0[1]);
      const c = tex.px[inside(Math.floor(v * tex.h), tex.h) * tex.w + inside(Math.floor(u * tex.w), tex.w)];
      if (c >>> 24 < 26) continue; // (a tenth: the game's alpha test)
      const lit = times(c, tint);
      if (blend) px[i] = over(px[i], lit);
      else { px[i] = (lit | 0xff000000) >>> 0; depth[i] = z; }
    }
  }
}

const EDGE = 1e-5;
const inside = (i: number, n: number): number => (i < 0 ? 0 : i >= n ? n - 1 : i);

// ---- models made of parts ----------------------------------------------------------------------------

/** Per side of a cube, in the order of FACE_CORNERS: the axis its u and v run along, and whether against it. */
const RUN: ReadonlyArray<readonly [u: 0 | 1 | 2, back: boolean, v: 0 | 1 | 2, back: boolean]> = [
  [0, false, 2, true], [0, false, 2, true], [0, false, 1, false], [0, true, 1, false], [2, true, 1, false], [2, false, 1, false],
];

/** What moves parts away from their rest: by name, radians and pixels; `hide` leaves them out. */
export interface PartPose { rot?: V3; at?: V3; hide?: boolean }

/**
 * The quads of a part tree in its own space (pixels, y down). `look` of the texture: its size may be a multiple of the
 * tree's.
 */
export function treeQuads(tree: PartTree, tex: Texels, o: { tint?: number; cull?: boolean; blend?: boolean; pose?: Record<string, PartPose> } = {}): Quad[] {
  const out: Quad[] = [], at = partPlaces(tree, o.pose), hidden: boolean[] = [];
  tree.parts.forEach((part, i) => {
    const pose = o.pose && Object.hasOwn(o.pose, part.name) ? o.pose[part.name] : undefined;
    hidden[i] = pose?.hide ?? (!!part.hidden || (part.parent !== undefined && hidden[part.parent]));
    if (!hidden[i]) for (const c of part.cubes ?? []) cubeQuads(c, tree.size, at[i], tex, o, out);
  });
  return out;
}

/** What takes each part's own space to the tree's. */
export function partPlaces(tree: PartTree, poses: Record<string, PartPose> = {}): Mat4[] {
  const at: Mat4[] = [];
  tree.parts.forEach((part, i) => {
    const pose = Object.hasOwn(poses, part.name) ? poses[part.name] : undefined;
    const [x, y, z] = pose?.at ?? part.at ?? [0, 0, 0], [rx, ry, rz] = pose?.rot ?? part.rot ?? [0, 0, 0], own = [moved(x, y, z)];
    if (rz) own.push(turned(2, rz));
    if (ry) own.push(turned(1, ry));
    if (rx) own.push(turned(0, rx));
    if (part.scale) own.push(scaled(...part.scale));
    at[i] = part.parent === undefined ? product(...own) : product(at[part.parent], ...own);
  });
  return at;
}

/** A texel's four sides: where the next one is, and the side's ends, so that it faces outwards. */
const EDGES = [[1, 0, 1, 0, 1, 1], [-1, 0, 0, 1, 0, 0], [0, -1, 0, 0, 1, 0], [0, 1, 1, 1, 0, 1]] as const;

/** A flat picture as thick as it is in a hand, 1/16 block: front, back, and an edge wherever a texel ends at nothing. */
export function slab(tex: Texels, tint: number): Quad[] {
  const { px, w, h } = tex, front = 8.5 / 16, back = 7.5 / 16, look = { tex, tint, cull: true, blend: false };
  const there = (x: number, y: number): boolean => x >= 0 && y >= 0 && x < w && y < h && px[y * w + x] >>> 24 >= 26;
  const out: Quad[] = [
    { ...look, pos: [[0, 1, front], [0, 0, front], [1, 0, front], [1, 1, front]], uv: [[0, 0], [0, 1], [1, 1], [1, 0]] },
    { ...look, pos: [[1, 1, back], [1, 0, back], [0, 0, back], [0, 1, back]], uv: [[1, 0], [1, 1], [0, 1], [0, 0]] },
  ];
  for (let y = 0; y < h; y++) {
    for (let x = 0; x < w; x++) {
      if (!there(x, y)) continue;
      const uv = [(x + 0.5) / w, (y + 0.5) / h] as const;
      for (const [dx, dy, ax, ay, bx, by] of EDGES) {
        if (there(x + dx, y + dy)) continue;
        const a = [(x + ax) / w, 1 - (y + ay) / h] as const, b = [(x + bx) / w, 1 - (y + by) / h] as const;
        out.push({ ...look, pos: [[...a, front], [...b, front], [...b, back], [...a, back]], uv: [uv, uv, uv, uv] });
      }
    }
  }
  return out;
}

function cubeQuads(c: Cube, [tw, th]: readonly [number, number], m: Mat4, tex: Texels, o: { tint?: number; cull?: boolean; blend?: boolean }, out: Quad[]): void {
  const [w, h, d] = c.size, [u, v] = c.uv, grow = c.grow ?? [0, 0, 0], [kx, ky] = c.uvScale ?? [1, 1];
  const low = c.from.map((f, i) => f - grow[i]), high = c.from.map((f, i) => f + c.size[i] + grow[i]);
  /** Each side's rectangle in the texture: left, top, width, height. */
  const rects = [[u + d, v, w, d], [u + d + w, v, w, d], [u + d, v + d, w, h], [u + 2 * d + w, v + d, w, h], [u, v + d, d, h], [u + d + w, v + d, d, h]];
  for (let side = 0; side < 6; side++) {
    if (c.sides !== undefined && !(c.sides & (1 << side))) continue;
    const [left, top, width, height] = rects[side], [ua, uBack, va, vBack] = RUN[side];
    const corners = FACE_CORNERS[side].map((k) => {
      const p = [0, 1, 2].map(a => (k[a] ? high[a] : low[a])) as [number, number, number];
      if (c.mirror) p[0] = low[0] + high[0] - p[0];
      const s = (k[ua] === 1) !== uBack ? 1 : 0, t = (k[va] === 1) !== vBack ? 1 : 0;
      return { pos: apply(m, p), uv: [(left + s * width) / (tw * kx), (top + t * height) / (th * ky)] as const };
    });
    if (c.mirror) corners.reverse();
    out.push({ pos: corners.map(k => k.pos), uv: corners.map(k => k.uv), tex, tint: o.tint ?? 0xffffff, cull: o.cull ?? false, blend: o.blend ?? false });
  }
}
