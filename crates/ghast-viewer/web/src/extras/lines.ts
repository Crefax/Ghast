/// <reference lib="dom" />
/**
 * Coloured lines in the world, as many pixels wide wherever they are: the trail, chunk borders, hitboxes, what the bot's
 * app wants to show. A `LineSet` is plain numbers; the renderer keeps a buffer for each and fills it when the set changed.
 */
import { AIR_FRAGMENT, joinAir } from '../render/air.js';
import type { Frame } from '../render/frame.js';
import { compile, uniforms, type Uniforms } from '../render/gl.js';

/** Two ends of three floats, two colours. */
const WORDS = 8;

/** Lines with a colour (0xRRGGBB) at each end. Coordinates are the page's; the numbers kept are from `origin` on, so that they stay exact far out. */
export class LineSet {
  readonly origin = { x: 0, y: 0, z: 0 };
  count = 0;
  /** Another number after every change. */
  version = 0;
  floats = new Float32Array(64 * WORDS);
  words = new Uint32Array(this.floats.buffer);

  /** Empty, around another place. */
  begin(x: number, y: number, z: number): this {
    this.origin.x = Math.floor(x); this.origin.y = Math.floor(y); this.origin.z = Math.floor(z);
    this.count = 0;
    this.version++;
    return this;
  }

  add(x0: number, y0: number, z0: number, x1: number, y1: number, z1: number, color: number, color1 = color): void {
    const { origin: o } = this, at = this.count++ * WORDS;
    if (at + WORDS > this.floats.length) {
      const old = this.floats;
      this.floats = new Float32Array(old.length * 2);
      this.words = new Uint32Array(this.floats.buffer);
      // (as words: a colour is not always a number a float register keeps)
      this.words.set(new Uint32Array(old.buffer));
    }
    const f = this.floats;
    f[at] = x0 - o.x; f[at + 1] = y0 - o.y; f[at + 2] = z0 - o.z; f[at + 3] = x1 - o.x; f[at + 4] = y1 - o.y; f[at + 5] = z1 - o.z;
    this.words[at + 6] = color; this.words[at + 7] = color1;
  }

  /** The twelve edges of a box. */
  box(x0: number, y0: number, z0: number, x1: number, y1: number, z1: number, color: number): void {
    for (const y of [y0, y1]) { this.add(x0, y, z0, x1, y, z0, color); this.add(x0, y, z1, x1, y, z1, color); this.add(x0, y, z0, x0, y, z1, color); this.add(x1, y, z0, x1, y, z1, color); }
    for (const x of [x0, x1]) for (const z of [z0, z1]) this.add(x, y0, z, x, y1, z, color);
  }
}

const VS = `#version 300 es
precision highp float;
precision highp int;
layout(location=0) in vec3 a_from;
layout(location=1) in vec3 a_to;
layout(location=2) in uvec2 a_color;
uniform mat4 u_viewProj;
uniform vec3 u_origin;   // from the camera
uniform vec3 u_screen;   // pixels, and half the width of a line in pixels
out vec3 v_pos;
out vec3 v_color;
vec3 rgb(uint c) { return vec3(uvec3(c >> 16, c >> 8, c) & 255u) / 255.0; }
void main() {
  bool end = gl_VertexID >= 2;
  vec3 from = a_from + u_origin, to = a_to + u_origin, first = rgb(a_color.x), last = rgb(a_color.y);
  vec4 a = u_viewProj * vec4(from, 1.0), b = u_viewProj * vec4(to, 1.0);
  // what is behind the eye has no place on the screen: the line ends before it
  const float NEAR = 0.05;
  v_pos = from; v_color = first;
  if (a.w < NEAR && b.w < NEAR) { gl_Position = vec4(2.0, 2.0, 2.0, 1.0); return; }
  float t0 = a.w < NEAR ? (NEAR - a.w) / (b.w - a.w) : 0.0, t1 = b.w < NEAR ? (NEAR - a.w) / (b.w - a.w) : 1.0, t = end ? t1 : t0;
  v_pos = mix(from, to, t); v_color = mix(first, last, t);
  vec4 near = mix(a, b, t0), far = mix(a, b, t1);
  a = near; b = far;
  vec2 way = (b.xy / b.w - a.xy / a.w) * u_screen.xy;
  way = length(way) > 1e-6 ? normalize(way) : vec2(1.0, 0.0);
  vec4 p = end ? b : a;
  p.xy += vec2(-way.y, way.x) * ((gl_VertexID & 1) == 0 ? 1.0 : -1.0) * u_screen.z * 2.0 / u_screen.xy * p.w;
  // (a little towards the eye, so that a line on a block lies over it)
  p.z -= 2e-4 * p.w;
  gl_Position = p;
}`;
const FS = `#version 300 es
precision highp float;
in vec3 v_pos;
in vec3 v_color;
uniform float u_alpha;
out vec4 o_color;
${AIR_FRAGMENT}
void main() {
  // (by the place itself: the ends of a line can be far away when its middle is near)
  float d = length(v_pos);
  o_color = vec4(inAir(v_color, vec2(d, air_shape.z > 0.5 ? max(length(v_pos.xz), abs(v_pos.y)) : d)), u_alpha);
}`;

export interface LineStyle {
  /** CSS pixels. */
  width: number;
  /** How much of a line still shows behind blocks, 0..1. */
  through?: number;
  alpha?: number;
}

interface Uploaded { vao: WebGLVertexArrayObject; buffer: WebGLBuffer; version: number; size: number }

export class LineRenderer {
  private readonly program: WebGLProgram;
  private readonly u: Uniforms;
  private readonly sets = new Map<LineSet, Uploaded>();

  constructor(private readonly gl: WebGL2RenderingContext) {
    this.program = compile(gl, VS, FS);
    joinAir(gl, this.program);
    this.u = uniforms(gl, this.program, ['u_viewProj', 'u_origin', 'u_screen', 'u_alpha']);
  }

  private upload(set: LineSet): Uploaded {
    const { gl } = this;
    let up = this.sets.get(set);
    if (!up) {
      up = { vao: gl.createVertexArray()!, buffer: gl.createBuffer()!, version: -1, size: 0 };
      this.sets.set(set, up);
      gl.bindVertexArray(up.vao);
      gl.bindBuffer(gl.ARRAY_BUFFER, up.buffer);
      for (const at of [0, 1, 2]) { gl.enableVertexAttribArray(at); gl.vertexAttribDivisor(at, 1); }
      gl.vertexAttribPointer(0, 3, gl.FLOAT, false, WORDS * 4, 0);
      gl.vertexAttribPointer(1, 3, gl.FLOAT, false, WORDS * 4, 12);
      gl.vertexAttribIPointer(2, 2, gl.UNSIGNED_INT, WORDS * 4, 24);
      gl.bindVertexArray(null);
    }
    if (up.version === set.version) return up;
    up.version = set.version;
    gl.bindBuffer(gl.ARRAY_BUFFER, up.buffer);
    if (up.size < set.count) { up.size = set.floats.length / WORDS; gl.bufferData(gl.ARRAY_BUFFER, set.floats, gl.DYNAMIC_DRAW); }
    else gl.bufferSubData(gl.ARRAY_BUFFER, 0, set.floats, 0, set.count * WORDS);
    return up;
  }

  /** After everything solid. */
  draw(f: Frame, set: LineSet, { width, through = 0, alpha = 1 }: LineStyle): void {
    if (!set.count) return;
    const { gl, u } = this, up = this.upload(set), { origin: o } = set;
    gl.useProgram(this.program);
    gl.uniformMatrix4fv(u.u_viewProj, false, f.viewProj);
    gl.uniform3f(u.u_origin, o.x - f.cam.x, o.y - f.cam.y, o.z - f.cam.z);
    gl.uniform3f(u.u_screen, f.width, f.height, Math.max(1, width * (f.height / window.innerHeight)) / 2);
    gl.enable(gl.BLEND);
    gl.blendFunc(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA);
    gl.depthMask(false);
    gl.disable(gl.CULL_FACE);
    gl.bindVertexArray(up.vao);
    if (through) { gl.disable(gl.DEPTH_TEST); gl.uniform1f(u.u_alpha, alpha * through); gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, 4, set.count); gl.enable(gl.DEPTH_TEST); }
    gl.uniform1f(u.u_alpha, alpha);
    gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, 4, set.count);
    gl.bindVertexArray(null);
    gl.depthMask(true);
    gl.disable(gl.BLEND);
  }

  /** Its buffer goes. */
  forget(set: LineSet): void {
    const up = this.sets.get(set);
    if (!up) return;
    this.gl.deleteVertexArray(up.vao); this.gl.deleteBuffer(up.buffer);
    this.sets.delete(set);
  }

  dispose(): void { for (const s of [...this.sets.keys()]) this.forget(s); this.gl.deleteProgram(this.program); }
}
