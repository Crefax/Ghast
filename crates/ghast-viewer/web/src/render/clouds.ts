/// <reference lib="dom" />
/**
 * Clouds: every texel of clouds.png that is not empty is a cell of 12 x 12 blocks, four thick, with sides where the next
 * one is empty. The texture repeats, so its faces are made once, in 8 x 8 tiles of 32 cells, and the tiles in the picture
 * are drawn wherever they repeat. They drift east with the world's time.
 */
import type { Mat4 } from '../math.js';
import { AIR_FRAGMENT, joinAir } from './air.js';
import type { Frame, Renderer } from './frame.js';
import { compile, uniforms, type Uniforms } from './gl.js';
import type { Pictures } from './pictures.js';

/** Texels of clouds.png along each side, cells along a tile, tiles along the texture. */
const SIZE = 256, TILE = 32, TILES = SIZE / TILE;
const THICK = 4;
/** How far there are clouds before 26, blocks: the game draws a square of 64 cells. */
const OLD_REACH = 384;

/**
 * The faces of all cells: four vertices each, `x | z << 6 | top << 12 | side << 13` in cells from the tile's corner; sides are
 * 0 down, 1 up, 2 north, 3 south, 4 west, 5 east. In a tile the undersides come first, then the sides, then the tops.
 * `first`: by tile, where these three begin and where the tile ends, in faces.
 */
export interface CloudFaces { vertices: Uint32Array; first: Uint32Array }

/** `full`: 1 for the cells with a cloud, by `x + 256 * z`. */
export function cloudFaces(full: ArrayLike<number>): CloudFaces {
  const vertices: number[] = [], first = new Uint32Array(TILES * TILES * 4);
  const at = (x: number, z: number): number => full[(x & (SIZE - 1)) + SIZE * (z & (SIZE - 1))];
  // corners in turn, counter-clockwise from outside
  const CORNERS = [
    [[0, 0, 0], [1, 0, 0], [1, 0, 1], [0, 0, 1]], [[0, 1, 0], [0, 1, 1], [1, 1, 1], [1, 1, 0]], [[1, 0, 0], [0, 0, 0], [0, 1, 0], [1, 1, 0]],
    [[0, 0, 1], [1, 0, 1], [1, 1, 1], [0, 1, 1]], [[0, 0, 0], [0, 0, 1], [0, 1, 1], [0, 1, 0]], [[1, 0, 1], [1, 0, 0], [1, 1, 0], [1, 1, 1]],
  ];
  const NEXT = [[0, 0], [0, 0], [0, -1], [0, 1], [-1, 0], [1, 0]];
  const faces = (tx: number, tz: number, side: number): void => {
    for (let z = 0; z < TILE; z++) for (let x = 0; x < TILE; x++) {
      const wx = tx * TILE + x, wz = tz * TILE + z;
      if (!at(wx, wz) || (side > 1 && at(wx + NEXT[side][0], wz + NEXT[side][1]))) continue;
      for (const [cx, cy, cz] of CORNERS[side]) vertices.push((x + cx) | (z + cz) << 6 | cy << 12 | side << 13);
    }
  };
  for (let tz = 0; tz < TILES; tz++) for (let tx = 0; tx < TILES; tx++) {
    const t = (tx + TILES * tz) * 4;
    [[0], [2, 3, 4, 5], [1]].forEach((sides, k) => { first[t + k] = vertices.length / 4; for (const s of sides) faces(tx, tz, s); });
    first[t + 3] = vertices.length / 4;
  }
  return { vertices: Uint32Array.from(vertices), first };
}

const VS = `#version 300 es
precision highp float;
precision highp int;
layout(location=0) in uint a_vertex;
uniform mat4 u_viewProj;
uniform vec3 u_tile;
uniform vec2 u_cell; // width and height of a cell, blocks
uniform bool u_flat;
out float v_shade;
out vec3 v_pos;
void main() {
  uint side = a_vertex >> 13;
  vec3 p = vec3(float(a_vertex & 63u), float(a_vertex >> 12 & 1u), float(a_vertex >> 6 & 63u)) * u_cell.xyx + u_tile;
  v_shade = u_flat || side == 1u ? 1.0 : side == 0u ? 0.7 : side < 4u ? 0.8 : 0.9;
  v_pos = p;
  gl_Position = u_viewProj * vec4(p, 1.0);
  // behind the end of the picture's depth: at its end
  gl_Position.z = min(gl_Position.z, gl_Position.w * 0.99999);
}`;

const FS = `#version 300 es
precision highp float;
${AIR_FRAGMENT}
uniform vec4 u_color;
uniform float u_end;
in float v_shade;
in vec3 v_pos;
out vec4 o_color;
void main() {
  float d = length(v_pos);
  vec3 c = u_color.rgb * v_shade;
  o_color = u_end > 0.0 ? vec4(c, u_color.a * (1.0 - min(1.0, d / u_end))) : vec4(inAir(c, vec2(d)), u_color.a);
}`;

/** Which texels of the image have a cloud. */
function readCells(img: ImageBitmap): Uint8Array | null {
  const canvas = document.createElement('canvas');
  canvas.width = canvas.height = SIZE;
  const ctx = canvas.getContext('2d', { willReadFrequently: true });
  if (!ctx) return null;
  ctx.drawImage(img, 0, 0);
  const { data } = ctx.getImageData(0, 0, SIZE, SIZE);
  return Uint8Array.from({ length: SIZE * SIZE }, (_, i) => (data[i * 4 + 3] >= 10 ? 1 : 0));
}

/** False when a box (relative to the camera) is beside, above, below or behind the picture; the depth's end does not count. */
function inPicture(planes: Float32Array, x0: number, y0: number, z0: number, x1: number, y1: number, z1: number): boolean {
  for (let i = 0; i < 20; i += 4) {
    const a = planes[i], b = planes[i + 1], c = planes[i + 2];
    if (a * (a > 0 ? x1 : x0) + b * (b > 0 ? y1 : y0) + c * (c > 0 ? z1 : z0) + planes[i + 3] < 0) return false;
  }
  return true;
}

export class Clouds implements Renderer {
  private readonly program: WebGLProgram;
  private readonly u: Uniforms;
  private readonly vao: WebGLVertexArrayObject;
  private buffers: WebGLBuffer[] = [];
  private first: Uint32Array | null = null;
  /** Faces of the last picture. */
  drawn = 0;

  /** (There are none before {@link use}.) */
  constructor(private readonly gl: WebGL2RenderingContext) {
    this.program = compile(gl, VS, FS);
    joinAir(gl, this.program);
    this.u = uniforms(gl, this.program, ['u_viewProj', 'u_tile', 'u_cell', 'u_flat', 'u_color', 'u_end']);
    this.vao = gl.createVertexArray()!;
  }

  /** The clouds of a version, instead of the ones before. */
  use(p: Pictures): void {
    const { gl } = this, cells = p.clouds && readCells(p.clouds);
    for (const b of this.buffers) gl.deleteBuffer(b);
    this.buffers = [];
    this.first = null;
    if (!cells) return;
    const faces = cloudFaces(cells), n = faces.vertices.length / 4, index = new Uint32Array(n * 6);
    for (let i = 0; i < n; i++) index.set([i * 4, i * 4 + 1, i * 4 + 2, i * 4, i * 4 + 2, i * 4 + 3], i * 6);
    this.first = faces.first;
    gl.bindVertexArray(this.vao);
    for (const [target, data] of [[gl.ARRAY_BUFFER, faces.vertices], [gl.ELEMENT_ARRAY_BUFFER, index]] as const) {
      const b = gl.createBuffer()!;
      this.buffers.push(b);
      gl.bindBuffer(target, b);
      gl.bufferData(target, data, gl.STATIC_DRAW);
    }
    gl.enableVertexAttribArray(0);
    gl.vertexAttribIPointer(0, 1, gl.UNSIGNED_INT, 4, 0);
    gl.bindVertexArray(null);
  }

  prepare(): void { /* all of it is in the frame's env */ }

  draw(f: Frame): void {
    const { gl, u, first } = this, { clouds: c } = f.env;
    this.drawn = 0;
    if (!first || c.mode === 'off') return;
    const flat = c.mode === 'fast', inside = c.above <= 0 && c.above + THICK >= 0;
    gl.useProgram(this.program);
    gl.uniformMatrix4fv(u.u_viewProj, false, f.viewProj as Mat4);
    gl.uniform2f(u.u_cell, c.cell, THICK);
    gl.uniform1i(u.u_flat, flat ? 1 : 0);
    gl.uniform4f(u.u_color, c.color[0], c.color[1], c.color[2], c.color[3]);
    gl.uniform1f(u.u_end, c.end);
    gl.bindVertexArray(this.vao);
    if (flat || inside) gl.disable(gl.CULL_FACE); else gl.enable(gl.CULL_FACE);
    if (!flat) {
      // only the nearest face of a cloud is seen: first the depths, then the colours
      gl.colorMask(false, false, false, false);
      this.tiles(f, flat);
      gl.colorMask(true, true, true, true);
    }
    gl.enable(gl.BLEND);
    gl.blendFunc(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA);
    this.tiles(f, flat);
    gl.disable(gl.BLEND);
    gl.bindVertexArray(null);
  }

  private tiles(f: Frame, flat: boolean): void {
    const { gl, u } = this, first = this.first!, { clouds: c } = f.env, wide = TILE * c.cell, reach = c.end > 0 ? c.end : OLD_REACH;
    // the camera in the texture, blocks
    const x = f.cam.x + c.shiftX, z = f.cam.z + c.shiftZ, top = c.above + (flat ? 0 : THICK);
    for (let tz = Math.floor((z - reach) / wide); tz * wide < z + reach; tz++) for (let tx = Math.floor((x - reach) / wide); tx * wide < x + reach; tx++) {
      const ox = tx * wide - x, oz = tz * wide - z, dx = Math.max(0, ox, -ox - wide), dz = Math.max(0, oz, -oz - wide);
      if (dx * dx + dz * dz > reach * reach || !inPicture(f.planes, ox, c.above, oz, ox + wide, top, oz + wide)) continue;
      const t = ((tx & (TILES - 1)) + TILES * (tz & (TILES - 1))) * 4;
      // from below no tops, from above no undersides
      const from = first[!flat && top < 0 ? t + 1 : t], to = first[flat ? t + 1 : c.above > 0 ? t + 2 : t + 3];
      if (from === to) continue;
      gl.uniform3f(u.u_tile, ox, c.above, oz);
      gl.drawElements(gl.TRIANGLES, (to - from) * 6, gl.UNSIGNED_INT, from * 24);
      this.drawn += to - from;
    }
  }

  dispose(): void {
    this.gl.deleteProgram(this.program);
    this.gl.deleteVertexArray(this.vao);
    for (const b of this.buffers) this.gl.deleteBuffer(b);
  }
}
