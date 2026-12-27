/// <reference lib="dom" />
/** Draws the light on the ground (overlays.ts `groundMarks`): a coloured square with its number on every block one can stand on. */
import { AIR_FRAGMENT, AIR_VERTEX, joinAir } from '../render/air.js';
import type { Frame } from '../render/frame.js';
import { compile, uniforms, type Uniforms } from '../render/gl.js';
import type { Spawn } from './blocks.js';
import type { Marks } from './overlays.js';

const COLORS: Record<Spawn, number> = { always: 0xff3b30, night: 0xffc531, never: 0x58d06a };
/** Pixels of a number in the picture of them, 4 × 4. */
const CELL = 64;

const VS = `#version 300 es
precision highp float;
precision highp int;
layout(location=0) in vec3 a_block;
layout(location=1) in uvec2 a_look;  // the number, the colour
uniform mat4 u_viewProj;
uniform vec3 u_origin;
uniform vec4 u_turn;    // the camera's right and forward on the ground: numbers stand upright for it
out float v_number; // (the same at all corners, but not flat: gl.ts, compile)
out vec3 v_color;
out vec2 v_at;
out vec2 v_air;
${AIR_VERTEX}
void main() {
  vec2 c = vec2(gl_VertexID & 1, gl_VertexID >> 1);
  vec3 p = a_block + u_origin + vec3(c.x, 0.015, c.y);
  vec2 m = c - 0.5;
  v_at = vec2(dot(m, u_turn.xy), dot(m, u_turn.zw));
  v_number = float(a_look.x);
  v_color = vec3(uvec3(a_look.y >> 16, a_look.y >> 8, a_look.y) & 255u) / 255.0;
  v_air = airDistance(p);
  gl_Position = u_viewProj * vec4(p, 1.0);
}`;
const FS = `#version 300 es
precision highp float;
precision highp int;
in float v_number;
in vec3 v_color;
in vec2 v_at;
in vec2 v_air;
uniform sampler2D u_numbers;
out vec4 o_color;
${AIR_FRAGMENT}
void main() {
  // (the number takes seven tenths of the block)
  vec2 at = vec2(v_at.x, -v_at.y) / 0.7 + 0.5;
  bool inside = all(greaterThan(at, vec2(0.0))) && all(lessThan(at, vec2(1.0)));
  uint number = uint(v_number + 0.5);
  vec2 cell = vec2(float(number & 3u), float(number >> 2u));
  float ink = textureGrad(u_numbers, (cell + clamp(at, 0.02, 0.98)) / 4.0, dFdx(v_at) / 2.8, dFdy(v_at) / 2.8).a * (inside ? 1.0 : 0.0);
  o_color = vec4(inAir(mix(v_color, vec3(1.0), ink), v_air), mix(0.3, 0.95, ink));
}`;

export class GroundRenderer {
  private readonly program: WebGLProgram;
  private readonly u: Uniforms;
  private readonly vao: WebGLVertexArrayObject;
  private readonly buffer: WebGLBuffer;
  private readonly numbers: WebGLTexture;
  private readonly origin = { x: 0, y: 0, z: 0 };
  private count = 0;

  constructor(private readonly gl: WebGL2RenderingContext) {
    this.program = compile(gl, VS, FS);
    joinAir(gl, this.program);
    this.u = uniforms(gl, this.program, ['u_viewProj', 'u_origin', 'u_turn', 'u_numbers']);
    this.vao = gl.createVertexArray()!;
    this.buffer = gl.createBuffer()!;
    gl.bindVertexArray(this.vao);
    gl.bindBuffer(gl.ARRAY_BUFFER, this.buffer);
    for (const at of [0, 1]) { gl.enableVertexAttribArray(at); gl.vertexAttribDivisor(at, 1); }
    gl.vertexAttribPointer(0, 3, gl.FLOAT, false, 20, 0);
    gl.vertexAttribIPointer(1, 2, gl.UNSIGNED_INT, 20, 12);
    gl.bindVertexArray(null);
    this.numbers = this.write();
  }

  /** The numbers 0 to 15 as a texture. */
  private write(): WebGLTexture {
    const { gl } = this, canvas = document.createElement('canvas'), ctx = canvas.getContext('2d')!;
    canvas.width = canvas.height = CELL * 4;
    ctx.font = `600 ${CELL * 0.72}px system-ui, sans-serif`;
    ctx.textAlign = 'center'; ctx.textBaseline = 'middle'; ctx.fillStyle = '#fff';
    for (let i = 0; i < 16; i++) ctx.fillText(String(i), ((i & 3) + 0.5) * CELL, ((i >> 2) + 0.54) * CELL);
    const t = gl.createTexture()!;
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, t);
    gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, false);
    gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, canvas);
    gl.generateMipmap(gl.TEXTURE_2D);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR_MIPMAP_LINEAR);
    for (const side of [gl.TEXTURE_WRAP_S, gl.TEXTURE_WRAP_T]) gl.texParameteri(gl.TEXTURE_2D, side, gl.CLAMP_TO_EDGE);
    return t;
  }

  /** Block light is the number; the colour says what can come there. */
  set(m: Marks): void {
    const { gl, origin: o } = this, floats = new Float32Array(m.count * 5), words = new Uint32Array(floats.buffer);
    this.count = m.count;
    if (!m.count) return;
    o.x = m.at[0]; o.y = m.at[1]; o.z = m.at[2];
    for (let i = 0; i < m.count; i++) {
      for (const [k, from] of [[0, o.x], [1, o.y], [2, o.z]]) floats[i * 5 + k] = m.at[i * 4 + k] - from;
      words[i * 5 + 3] = m.at[i * 4 + 3] & 15; words[i * 5 + 4] = COLORS[m.spawn[i]];
    }
    gl.bindBuffer(gl.ARRAY_BUFFER, this.buffer);
    gl.bufferData(gl.ARRAY_BUFFER, floats, gl.DYNAMIC_DRAW);
  }

  draw(f: Frame): void {
    if (!this.count) return;
    const { gl, u, origin: o } = this, { cam } = f, c = Math.cos(cam.yaw), s = Math.sin(cam.yaw);
    gl.useProgram(this.program);
    gl.uniformMatrix4fv(u.u_viewProj, false, f.viewProj);
    gl.uniform3f(u.u_origin, o.x - cam.x, o.y - cam.y, o.z - cam.z);
    gl.uniform4f(u.u_turn, c, -s, -s, -c);
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, this.numbers);
    gl.uniform1i(u.u_numbers, 0);
    gl.enable(gl.BLEND);
    gl.blendFunc(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA);
    gl.depthMask(false);
    gl.disable(gl.CULL_FACE);
    gl.bindVertexArray(this.vao);
    gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, 4, this.count);
    gl.bindVertexArray(null);
    gl.depthMask(true);
    gl.disable(gl.BLEND);
  }

  dispose(): void { this.gl.deleteProgram(this.program); this.gl.deleteVertexArray(this.vao); this.gl.deleteBuffer(this.buffer); this.gl.deleteTexture(this.numbers); }
}
