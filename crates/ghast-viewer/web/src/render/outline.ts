/// <reference lib="dom" />
/**
 * The black lines around the block the bot looks at, in the first person: the edges of its outline shape, a little nearer
 * than the block so that they lie on it.
 */
import { forward } from '../math.js';
import type { Hit } from '../world/box.js';
import { AIR_FRAGMENT, AIR_VERTEX, joinAir } from './air.js';
import type { Frame, Renderer } from './frame.js';
import { compile, uniforms, type Uniforms } from './gl.js';

/** The blocks around the bot; `WorldBox` (world/box.ts) is one. */
export interface Targets {
  cast(ox: number, oy: number, oz: number, dx: number, dy: number, dz: number, reach: number): Hit | null;
  /** Boxes (x0, y0, z0, x1, y1, z1) in blocks from the block's corner. */
  outlineOf(x: number, y: number, z: number): number[][];
}

/** How far the bot reaches, blocks. */
export const reachOf = (creative: boolean): number => (creative ? 5 : 4.5);

/**
 * The edges of the body some boxes make together, x0, y0, z0, x1, y1, z1 each: where two boxes meet in a flat side
 * there is none.
 */
export function shapeEdges(boxes: readonly number[][]): number[] {
  const cuts = [0, 1, 2].map(a => [...new Set(boxes.flatMap(b => [b[a], b[a + 3]]))].sort((p, q) => p - q)), out: number[] = [];
  const size = cuts.map(c => c.length - 1);
  const full = new Set<number>(), key = (c: readonly number[]): number => c[0] + 64 * (c[1] + 64 * c[2]);
  for (const b of boxes) {
    const [from, to] = [0, 3].map(k => cuts.map((c, a) => c.indexOf(b[a + k])));
    for (let x = from[0]; x < to[0]; x++) for (let y = from[1]; y < to[1]; y++) for (let z = from[2]; z < to[2]; z++) full.add(key([x, y, z]));
  }
  const cell = [0, 0, 0];
  for (let along = 0; along < 3; along++) {
    const p = (along + 1) % 3, q = (along + 2) % 3;
    for (let i = 0; i <= size[p]; i++) for (let j = 0; j <= size[q]; j++) {
      let begun = -1;
      for (let k = 0; k <= size[along]; k++) {
        // the four cells around this piece of the line: an edge unless none, all, or two side by side are full
        let n = 0, across = 0;
        for (let c = 0; c < 4; c++) {
          const di = c & 1, dj = c >> 1;
          cell[along] = k; cell[p] = i - di; cell[q] = j - dj;
          if (k < size[along] && cell[p] >= 0 && cell[q] >= 0 && full.has(key(cell))) { n++; across ^= di ^ dj; }
        }
        const edge = n === 1 || n === 3 || (n === 2 && across === 0);
        if (edge && begun < 0) begun = k;
        if (edge || begun < 0) continue;
        const line = [0, 0, 0, 0, 0, 0];
        line[along] = cuts[along][begun]; line[along + 3] = cuts[along][k];
        line[p] = line[p + 3] = cuts[p][i]; line[q] = line[q + 3] = cuts[q][j];
        out.push(...line);
        begun = -1;
      }
    }
  }
  return out;
}

const VS = `#version 300 es
precision highp float;
layout(location=0) in vec3 a_from;
layout(location=1) in vec3 a_to;
uniform mat4 u_viewProj;
uniform vec3 u_block;   // its corner, from the camera
uniform vec3 u_grow;    // blocks it is bigger by, factor towards the camera, half the width in pixels
uniform vec2 u_screen;
out vec2 v_air;
${AIR_VERTEX}
vec4 place(vec3 p) { return u_viewProj * vec4((p + (step(0.5, p) * 2.0 - 1.0) * u_grow.x + u_block) * u_grow.y, 1.0); }
void main() {
  vec4 a = place(a_from), b = place(a_to);
  // what is behind the eye has no place on the screen: the line ends before it
  const float NEAR = 0.05;
  if (a.w < NEAR && b.w < NEAR) { gl_Position = vec4(2.0, 2.0, 2.0, 1.0); return; }
  if (a.w < NEAR) a = mix(a, b, (NEAR - a.w) / (b.w - a.w)); else if (b.w < NEAR) b = mix(b, a, (NEAR - b.w) / (a.w - b.w));
  vec2 way = (b.xy / b.w - a.xy / a.w) * u_screen;
  way = length(way) > 1e-6 ? normalize(way) : vec2(1.0, 0.0);
  vec4 p = gl_VertexID < 2 ? a : b;
  p.xy += vec2(-way.y, way.x) * ((gl_VertexID & 1) == 0 ? 1.0 : -1.0) * u_grow.z * 2.0 / u_screen * p.w;
  v_air = airDistance((gl_VertexID < 2 ? a_from : a_to) + u_block);
  gl_Position = p;
}`;
const FS = `#version 300 es
precision highp float;
in vec2 v_air;
out vec4 o_color;
${AIR_FRAGMENT}
void main() { o_color = vec4(inAir(vec3(0.0), v_air), 0.4); }`;

export class Outline implements Renderer {
  private readonly program: WebGLProgram;
  private readonly u: Uniforms;
  private readonly vao: WebGLVertexArrayObject;
  private readonly buffer: WebGLBuffer;
  /** The block that is looked at; null: none in reach. */
  target: Hit | null = null;
  private block = '';
  private lines = 0;

  /** `targets`: null while there is no world. `reach`: how far the bot does, blocks; 0: no outline is wanted. */
  constructor(private readonly gl: WebGL2RenderingContext, private readonly targets: () => Targets | null, private readonly reach: () => number) {
    this.program = compile(gl, VS, FS);
    joinAir(gl, this.program);
    this.u = uniforms(gl, this.program, ['u_viewProj', 'u_block', 'u_grow', 'u_screen']);
    this.vao = gl.createVertexArray()!;
    this.buffer = gl.createBuffer()!;
    gl.bindVertexArray(this.vao);
    gl.bindBuffer(gl.ARRAY_BUFFER, this.buffer);
    for (const at of [0, 1]) { gl.enableVertexAttribArray(at); gl.vertexAttribPointer(at, 3, gl.FLOAT, false, 24, at * 12); gl.vertexAttribDivisor(at, 1); }
    gl.bindVertexArray(null);
  }

  prepare(f: Frame): void {
    const targets = this.targets(), reach = this.reach();
    this.target = null;
    if (!targets || reach <= 0 || f.mode !== 'fp' || !f.self) return;
    const { x, y, z, yaw, pitch } = f.cam, [dx, dy, dz] = forward(yaw, pitch), hit = targets.cast(x, y, z, dx, dy, dz, reach);
    if (!hit) return;
    this.target = hit;
    // (a block can change its shape where it is: a door)
    const boxes = targets.outlineOf(hit.x, hit.y, hit.z), block = boxes.join();
    if (block === this.block) return;
    this.block = block;
    const edges = shapeEdges(boxes), { gl } = this;
    this.lines = edges.length / 6;
    gl.bindBuffer(gl.ARRAY_BUFFER, this.buffer);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(edges), gl.DYNAMIC_DRAW);
  }

  /** After the solid blocks and the entities. */
  draw(f: Frame): void {
    const { gl, u, target } = this, { profile } = f.env.look;
    if (!target || !this.lines) return;
    gl.useProgram(this.program);
    gl.uniformMatrix4fv(u.u_viewProj, false, f.viewProj);
    gl.uniform3f(u.u_block, target.x - f.cam.x, target.y - f.cam.y, target.z - f.cam.z);
    if (profile.family === 'legacy') gl.uniform3f(u.u_grow, 0.002, 1, profile.outlineWidth(f.width) / 2);
    else gl.uniform3f(u.u_grow, 0, profile.family === 'classic' ? 0.99975586 : 255 / 256, profile.outlineWidth(f.width) / 2);
    gl.uniform2f(u.u_screen, f.width, f.height);
    gl.enable(gl.BLEND);
    gl.blendFunc(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA);
    gl.depthMask(false);
    gl.disable(gl.CULL_FACE);
    gl.bindVertexArray(this.vao);
    gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, 4, this.lines);
    gl.bindVertexArray(null);
    gl.depthMask(true);
    gl.disable(gl.BLEND);
  }

  dispose(): void { this.gl.deleteProgram(this.program); this.gl.deleteVertexArray(this.vao); this.gl.deleteBuffer(this.buffer); }
}
