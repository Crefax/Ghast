/// <reference lib="dom" />
/**
 * The outline around what glows: its shape in one flat colour goes into a picture of its own, and where that picture has
 * an edge it is laid over the scene, also where walls are in between. Costs nothing while nobody glows.
 */
import { compile, uniforms, type Uniforms } from '../gl.js';

const VS = `#version 300 es
void main() { gl_Position = vec4(vec2(gl_VertexID & 1, gl_VertexID >> 1) * 4.0 - 1.0, 0.0, 1.0); }`;
/** How much of a small disc around a point is covered: at an edge it is half of it, inside all, outside nothing. */
const FS = `#version 300 es
precision highp float;
uniform sampler2D u_shape;
uniform vec2 u_corner;
out vec4 o;
void main() {
  vec4 sum = vec4(0.0);
  float n = 0.0;
  ivec2 at = ivec2(gl_FragCoord.xy - u_corner), size = textureSize(u_shape, 0);
  for (int y = -2; y <= 2; y++) for (int x = -2; x <= 2; x++) {
    if (x * x + y * y > 5) continue;
    vec4 t = texelFetch(u_shape, clamp(at + ivec2(x, y), ivec2(0), size - 1), 0);
    sum += vec4(t.rgb * t.a, t.a); n += 1.0;
  }
  if (sum.a == 0.0 || sum.a == n) discard;
  float part = sum.a / n;
  o = vec4(sum.rgb / sum.a, min(1.0, 5.0 * part * (1.0 - part)));
}`;

export class Outlines {
  private readonly program: WebGLProgram;
  private readonly u: Uniforms;
  private readonly vao: WebGLVertexArrayObject;
  private readonly shape: WebGLTexture;
  private readonly buffer: WebGLFramebuffer;
  private w = 0; private h = 0;

  constructor(private readonly gl: WebGL2RenderingContext) {
    this.program = compile(gl, VS, FS);
    this.u = uniforms(gl, this.program, ['u_shape', 'u_corner']);
    this.vao = gl.createVertexArray()!; this.shape = gl.createTexture()!; this.buffer = gl.createFramebuffer()!;
  }

  /** `paint` draws the shapes, every one in its colour with full alpha. Into the viewport that is set. */
  draw(paint: () => void): void {
    const { gl } = this, into = gl.getParameter(gl.FRAMEBUFFER_BINDING) as WebGLFramebuffer | null, [x, y, w, h] = gl.getParameter(gl.VIEWPORT) as Int32Array, cut = gl.isEnabled(gl.SCISSOR_TEST);
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, this.shape);
    if (w !== this.w || h !== this.h) {
      this.w = w; this.h = h;
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, w, h, 0, gl.RGBA, gl.UNSIGNED_BYTE, null);
      for (const p of [gl.TEXTURE_MIN_FILTER, gl.TEXTURE_MAG_FILTER]) gl.texParameteri(gl.TEXTURE_2D, p, gl.NEAREST);
      gl.bindFramebuffer(gl.FRAMEBUFFER, this.buffer);
      gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, this.shape, 0);
    }
    gl.bindFramebuffer(gl.FRAMEBUFFER, this.buffer);
    gl.viewport(0, 0, w, h); gl.disable(gl.SCISSOR_TEST);
    gl.clearBufferfv(gl.COLOR, 0, [0, 0, 0, 0]);
    paint();
    gl.bindFramebuffer(gl.FRAMEBUFFER, into);
    gl.viewport(x, y, w, h); if (cut) gl.enable(gl.SCISSOR_TEST);
    gl.useProgram(this.program);
    gl.uniform1i(this.u.u_shape, 0); gl.uniform2f(this.u.u_corner, x, y);
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, this.shape);
    gl.bindVertexArray(this.vao);
    gl.enable(gl.BLEND); gl.blendFuncSeparate(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA, gl.ZERO, gl.ONE);
    gl.disable(gl.DEPTH_TEST); gl.depthMask(false);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
    gl.disable(gl.BLEND); gl.enable(gl.DEPTH_TEST); gl.depthMask(true);
    gl.bindVertexArray(null);
    gl.bindTexture(gl.TEXTURE_2D, null);
  }

  dispose(): void { const { gl } = this; gl.deleteProgram(this.program); gl.deleteVertexArray(this.vao); gl.deleteTexture(this.shape); gl.deleteFramebuffer(this.buffer); }
}
