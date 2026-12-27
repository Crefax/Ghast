/**
 * The vertex of the terrain: 16 bytes as four u32, read by the shader as one `uvec4` attribute
 * (`vertexAttribIPointer(loc, 4, UNSIGNED_INT, 16, offset)`). Four vertices make a quad, drawn as the triangles
 * 0 1 2 and 0 2 3, counter-clockwise seen from the front.
 *
 * | Word | Bits |
 * |---|---|
 * | 0 | x 0..14, y 15..29: position in the section, `(p + 8) * 1024`; bit 30: {@link NO_MIPS}; bit 31 free |
 * | 1 | z 0..14; sky light 15..20, block light 21..26: the sum of four levels, 0..60; 27..31 the high bits of the texture |
 * | 2 | u 0..11, v 12..23: `4064 * uv`, 0..1 over the texture; 24..31 the section in its region ({@link sectionInRegion}) |
 * | 3 | r 0..7, g 8..15, b 16..23: tint * shade * ambient occlusion; 24..31 the low bits of the texture |
 *
 * 4064 = 254 * 16, so every texel edge of textures up to 32 pixels wide is exact.
 */

export const VERTEX_WORDS = 4, QUAD_WORDS = 16;
export const VERTEX_BYTES = 16, QUAD_BYTES = 64;

export const POS_SCALE = 1024, POS_BIAS = 8;
export const UV_SCALE = 4064;
/** Bit of word 0: sample the full-size texture, whatever the distance (a cut-out layer of the versions before 26.x). */
export const NO_MIPS = 1 << 30;

/** Regions share one buffer: 8 x 4 x 8 sections. */
export const REGION_X = 8, REGION_Y = 4, REGION_Z = 8;
/** The section's number in its region; `sy` counts rows from the bottom of the world. */
export const sectionInRegion = (cx: number, sy: number, cz: number): number => (cx & 7) | (cz & 7) << 3 | (sy & 3) << 6;

const quantise = (v: number): number => Math.max(0, Math.min(32767, Math.round((v + POS_BIAS) * POS_SCALE)));
export const packXY = (x: number, y: number): number => quantise(x) | quantise(y) << 15;
export const packZ = (z: number): number => quantise(z);
const quantiseUv = (v: number): number => Math.max(0, Math.min(4095, Math.round(v * UV_SCALE)));
export const packUv = (u: number, v: number): number => quantiseUv(u) | quantiseUv(v) << 12;

/** Both light levels as sums of four (0..60 each), in their place in word 1. */
export const packLight = (sky: number, block: number): number => sky << 15 | block << 21;

/** One vertex unpacked, for tests and tools. */
export interface VertexView {
  x: number; y: number; z: number; u: number; v: number; texture: number;
  r: number; g: number; b: number; sky: number; block: number; section: number; noMips: boolean;
}

export function readVertex(words: Uint32Array, vertex: number): VertexView {
  const a = words[vertex * 4], b = words[vertex * 4 + 1], c = words[vertex * 4 + 2], d = words[vertex * 4 + 3];
  return {
    x: (a & 32767) / POS_SCALE - POS_BIAS, y: (a >>> 15 & 32767) / POS_SCALE - POS_BIAS, z: (b & 32767) / POS_SCALE - POS_BIAS,
    u: (c & 4095) / UV_SCALE, v: (c >>> 12 & 4095) / UV_SCALE, texture: d >>> 24 | b >>> 27 << 8,
    r: d & 255, g: d >>> 8 & 255, b: d >>> 16 & 255, sky: (b >>> 15 & 63) / 4, block: (b >>> 21 & 63) / 4,
    section: c >>> 24, noMips: (a & NO_MIPS) !== 0,
  };
}

/**
 * GLSL ES 3.00: unpacks the attribute. `terrainLight` gives (block, sky) in 0..1 for level 0..15;
 * `terrainSection` the section's corner in blocks from its region's corner.
 */
export const VERTEX_GLSL = `
vec3 terrainPosition(uvec4 w) {
  return vec3(float(w.x & 32767u), float(w.x >> 15 & 32767u), float(w.y & 32767u)) * ${1 / POS_SCALE} - ${POS_BIAS}.0;
}
vec2 terrainLight(uvec4 w) { return vec2(float(w.y >> 21 & 63u), float(w.y >> 15 & 63u)) / 60.0; }
vec2 terrainUv(uvec4 w) { return vec2(float(w.z & 4095u), float(w.z >> 12 & 4095u)) / ${UV_SCALE}.0; }
uint terrainTexture(uvec4 w) { return w.w >> 24 | w.y >> 27 << 8; }
vec3 terrainColor(uvec4 w) { return vec3(float(w.w & 255u), float(w.w >> 8 & 255u), float(w.w >> 16 & 255u)) / 255.0; }
vec3 terrainSection(uvec4 w) {
  uint s = w.z >> 24;
  return vec3(float(s & 7u), float(s >> 6), float(s >> 3 & 7u)) * 16.0;
}
bool terrainNoMips(uvec4 w) { return (w.x & ${NO_MIPS}u) != 0u; }
`;
