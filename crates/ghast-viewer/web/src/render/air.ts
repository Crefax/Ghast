/// <reference lib="dom" />
/**
 * The fog for every shader. Its numbers (env.ts `AirLook`) are in one uniform block that all programs share: written once
 * per picture, and nobody sets fog uniforms of their own.
 *
 *   vertex:   out vec2 v_air;  v_air = airDistance(p);          p: relative to the camera
 *   fragment: in vec2 v_air;   color = inAir(color, v_air);     blocks: inAirOverSky(color, v_air)
 *
 * `joinAir(gl, program)` once for each program; the sky, which is drawn first, writes the numbers of the picture. Programs
 * with `inAirOverSky` also give `u_sky` a texture unit and bind the picture of the sky to it (sky.ts).
 */
import type { Env } from './env.js';

const BLOCK = `
layout(std140) uniform Air {
  vec4 air_color;   // rgb, 1: far blocks fade into the sky behind them
  vec4 air_ends;    // start and end of the air's own fog, start and end at the end of the view
  vec4 air_shape;   // density of the exponential kind (0: not so), 1: squared, 1: the view ends as a cylinder
};
`;

/** For vertex shaders: the two distances the fog goes by. */
export const AIR_VERTEX = `${BLOCK}
vec2 airDistance(vec3 p) {
  float d = length(p);
  return vec2(d, air_shape.z > 0.5 ? max(length(p.xz), abs(p.y)) : d);
}
`;

/** For fragment shaders: `airAmount` is how much the fog hides, `inAir` the colour with it. */
export const AIR_FRAGMENT = `${BLOCK}
vec2 airParts(vec2 d) { return clamp((d - air_ends.xz) / max(air_ends.yw - air_ends.xz, vec2(1e-4)), 0.0, 1.0); }
float airAmount(vec2 d) {
  if (air_shape.x > 0.0) { float e = d.x * air_shape.x; return 1.0 - exp(air_shape.y > 0.5 ? -e * e : -e); }
  vec2 part = airParts(d);
  return max(part.x, part.y);
}
vec3 inAir(vec3 color, vec2 d) { return mix(color, air_color.rgb, airAmount(d)); }
`;

/** Behind {@link AIR_FRAGMENT}, for the blocks: at the end of the view they are not fog but the sky that is behind them. */
export const AIR_OVER_SKY = `
uniform sampler2D u_sky;
vec3 inAirOverSky(vec3 color, vec2 d) {
  float amount = airAmount(d);
  if (air_color.a < 0.5 || amount <= 0.0) return mix(color, air_color.rgb, amount);
  vec2 part = airParts(d);
  float gone = max(smoothstep(0.9, 1.0, part.x), part.y);
  vec3 far = gone > 0.0 ? mix(air_color.rgb, texelFetch(u_sky, ivec2(gl_FragCoord.xy), 0).rgb, gone) : air_color.rgb;
  return mix(color, far, amount);
}
`;

/** The block's binding point; no other uniform block uses it. */
const POINT = 0;

/** The twelve numbers of the block. */
export function airBlock({ air }: Pick<Env, 'air'>, out: Float32Array): Float32Array {
  out[0] = air.color[0]; out[1] = air.color[1]; out[2] = air.color[2]; out[3] = air.overSky ? 1 : 0;
  out[4] = air.start; out[5] = air.end; out[6] = air.viewStart; out[7] = air.viewEnd;
  out[8] = air.density; out[9] = air.squared ? 1 : 0; out[10] = air.cylinder ? 1 : 0; out[11] = 0;
  return out;
}

/** Connects a program whose shaders have the block; one without it is left alone. */
export function joinAir(gl: WebGL2RenderingContext, program: WebGLProgram): void {
  const index = gl.getUniformBlockIndex(program, 'Air');
  if (index !== gl.INVALID_INDEX) gl.uniformBlockBinding(program, index, POINT);
}

/** The numbers on the GPU; there is one (sky.ts). */
export class Air {
  private buffer: WebGLBuffer | null = null;
  private readonly data = new Float32Array(12);

  constructor(private gl: WebGL2RenderingContext) { this.restore(gl); }

  /** The fog of this picture, before anything is drawn. */
  update(env: Pick<Env, 'air'>): void {
    const { gl } = this;
    gl.bindBufferBase(gl.UNIFORM_BUFFER, POINT, this.buffer);
    gl.bufferSubData(gl.UNIFORM_BUFFER, 0, airBlock(env, this.data));
  }

  restore(gl: WebGL2RenderingContext): void {
    this.gl = gl;
    this.buffer = gl.createBuffer();
    gl.bindBuffer(gl.UNIFORM_BUFFER, this.buffer);
    gl.bufferData(gl.UNIFORM_BUFFER, 48, gl.DYNAMIC_DRAW);
  }

  dispose(): void { this.gl.deleteBuffer(this.buffer); }
}
