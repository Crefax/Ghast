/**
 * What a pair of light levels looks like: the 16 x 16 colours of the lightmap, as each version of the game computes
 * them. Pure; env.ts gathers the input once per picture, lightmap.ts takes the table to the GPU.
 */
import type { Env, Rgb } from './env.js';

export interface LightInput {
  /** 1.8.9 and 1.12.2, 1.16.5, 26.x. */
  formula: 'legacy' | 'classic' | 'modern';
  /** The brightness setting: 0 (Moody) .. 1 (Bright). */
  brightness: number;
  /** What a torch's light wavers by, around 0. */
  flicker: number;
  /** 0..1; more than 0 while the effect lasts. */
  nightVision: number;
  /** A boss bar that darkens the sky: 0..1. */
  boss: number;
  /** Before 26: the sun's part of the sky light (0.2..1), and a strike of lightning. */
  sun: number; flash: boolean;
  /** Before 26: how bright light level 0 is (the dimension's ambient light); `end`: the End's own tone. */
  ambient: number; end: boolean;
  /** 26.x: the attributes of the place; `gloom`: what the darkness effect takes away. */
  skyFactor: number; skyColor: Rgb; blockTint: Rgb; ambientColor: Rgb; nightColor: Rgb; gloom: number;
}

export const lightInput = (): LightInput => ({
  formula: 'legacy', brightness: 0, flicker: 0, nightVision: 0, boss: 0, sun: 1, flash: false, ambient: 0, end: false,
  skyFactor: 1, skyColor: [1, 1, 1], blockTint: [1, 1, 1], ambientColor: [0, 0, 0], nightColor: [0.6, 0.6, 0.6], gloom: 0,
});

/** How bright a level (0..1) is: slow at first, then fast. */
export const lightCurve = (level: number): number => level / (4 - 3 * level);
/** The brightness setting on one channel. */
const lifted = (v: number): number => 1 - (1 - v) ** 4;
const unit = (v: number): number => (v < 0 ? 0 : v > 1 ? 1 : v);
const BOSS: Rgb = [0.7, 0.6, 0.6];

const c: Rgb = [0, 0, 0];

/** Fills `out` with RGBA, 0..255, by `(sky * 16 + block) * 4`. */
export function fillLightmap({ light }: Pick<Env, 'light'>, out: Uint8Array): void {
  const tone = light.formula === 'modern' ? modern : older;
  for (let sky = 0, i = 0; sky < 16; sky++) for (let block = 0; block < 16; block++, i += 4) {
    tone(light, sky / 15, block / 15);
    // 26.x writes to a texture, which rounds; the versions before cut the rest off
    const half = light.formula === 'modern' ? 0.5 : 0;
    for (let k = 0; k < 3; k++) out[i + k] = Math.floor(unit(c[k]) * 255 + half);
    out[i + 3] = 255;
  }
}

/** 1.8.9 to 1.16.5: torches white where they are strong and red where they are weak, the night blue. */
function older(l: LightInput, sky: number, block: number): void {
  const ambient = (v: number): number => lightCurve(v) * (1 - l.ambient) + l.ambient;
  const s = ambient(sky) * (l.flash ? 1 : l.sun * 0.95 + 0.05), b = ambient(block) * (1.5 + l.flicker), daylight = l.sun * 0.65 + 0.35;
  const torch: Rgb = torchlight;
  torch[0] = b; torch[1] = b * ((b * 0.6 + 0.4) * 0.6 + 0.4); torch[2] = b * (b * b * 0.6 + 0.4);
  const classic = l.formula === 'classic';
  for (let k = 0; k < 3; k++) {
    // 1.16.5 goes 4 % towards grey 0.75, before that it was 0.96 v + 0.03: the same
    let v = torch[k];
    if (l.end) v = classic ? v * 0.75 + END_CLASSIC[k] : v * 0.75 + END_LEGACY[k];
    else { v = (v + s * (k < 2 ? daylight : 1)) * 0.96 + 0.03; v *= 1 - l.boss * (1 - BOSS[k]); }
    c[k] = v;
  }
  // (1.16.5 cuts to 0..1 before night vision, so the brightest places stay as they are)
  if (classic) for (let k = 0; k < 3; k++) c[k] = unit(c[k]);
  if (l.nightVision > 0) {
    const most = Math.max(c[0], c[1], c[2]);
    if (most > 0 && (!classic || most < 1)) for (let k = 0; k < 3; k++) c[k] *= 1 - l.nightVision + l.nightVision / most;
  }
  for (let k = 0; k < 3; k++) {
    const v = Math.min(1, c[k]);
    c[k] = (v + (lifted(v) - v) * l.brightness) * 0.96 + 0.03;
  }
}
const torchlight: Rgb = [0, 0, 0];
/** What the End adds: 1.16.5 goes a quarter towards (0.99, 1.12, 1). */
const END_LEGACY: Rgb = [0.22, 0.28, 0.25], END_CLASSIC: Rgb = [0.2475, 0.28, 0.25];

/** 26.x: ambient, sky and block light are added; the brightness setting keeps the hue. */
function modern(l: LightInput, sky: number, block: number): void {
  const s = lightCurve(sky) * l.skyFactor, b = lightCurve(block) * (1.4 + l.flicker), white = 0.9 * (2 * block - 1) ** 2;
  for (let k = 0; k < 3; k++) {
    let v = Math.max(l.ambientColor[k], l.nightColor[k] * l.nightVision);
    v += l.skyColor[k] * s + (l.blockTint[k] + (1 - l.blockTint[k]) * white) * b;
    c[k] = unit(v * (1 - l.boss * (1 - BOSS[k])) - l.gloom);
  }
  const most = Math.max(c[0], c[1], c[2]);
  if (most > 0) for (let k = 0; k < 3; k++) c[k] *= 1 + (lifted(most) / most - 1) * l.brightness;
}

/** The colour of a pair of levels (0..15) in a filled table, 0..1 each. */
export function toneAt(table: Uint8Array, sky: number, block: number, out: Rgb): Rgb {
  const i = (Math.max(0, Math.min(15, sky | 0)) * 16 + Math.max(0, Math.min(15, block | 0))) * 4;
  out[0] = table[i] / 255; out[1] = table[i + 1] / 255; out[2] = table[i + 2] / 255;
  return out;
}
