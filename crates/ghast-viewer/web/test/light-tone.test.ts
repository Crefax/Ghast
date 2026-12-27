/** The lightmap of the three families against numbers worked out from the game's formulas apart from this code. */
import { describe, expect, it } from 'vitest';
import { fillLightmap, lightInput, toneAt, type LightInput } from '../src/render/light-tone.js';

/** The colour of a pair of light levels, 0..255. */
function tone(sky: number, block: number, light: Partial<LightInput>): number[] {
  const out = new Uint8Array(1024), i = (sky * 16 + block) * 4;
  fillLightmap({ light: { ...lightInput(), ...light } } as never, out);
  return [...out.subarray(i, i + 3)];
}
const near = (got: number[], want: number[]): void => got.forEach((v, i) => expect(Math.abs(v - want[i]), `${got} for ${want}`).toBeLessThanOrEqual(1));

const NIGHT = 0.2, NETHER = { ambient: 0.1, sun: NIGHT }, WHITE = [1, 1, 1] as never, BLUE = [0x7a / 255, 0x7a / 255, 1] as never;
const gray = (v: number): never => [v / 255, v / 255, v / 255] as never;

describe('lightmap', () => {
  it('is that of 1.8.9', () => {
    near(tone(8, 0, {}), [67, 67, 67]); // in the shade at noon
    near(tone(15, 0, { sun: NIGHT }), [42, 42, 71]); // outside at midnight
    near(tone(0, 0, {}), [14, 14, 14]);
    near(tone(0, 10, {}), [132, 111, 79]); // a torch
    near(tone(0, 7, {}), [78, 61, 43]);
    near(tone(15, 0, {}), [250, 250, 250]);
    near(tone(15, 0, { sun: 0.75 }), [165, 165, 194]); // rain at noon
    near(tone(0, 0, NETHER), [52, 42, 35]);
    near(tone(0, 10, NETHER), [158, 138, 107]);
    near(tone(0, 0, { end: true }), [61, 76, 68]);
    near(tone(0, 10, { end: true }), [153, 151, 119]);
    near(tone(0, 0, { sun: NIGHT, nightVision: 1 }), [252, 252, 252]);
    near(tone(0, 4, { sun: NIGHT, brightness: 1 }), [124, 100, 76]);
    near(tone(15, 0, { sun: NIGHT, flash: true }), [127, 127, 250]);
  });

  it('is that of 1.16.5, which differs in the End', () => {
    const formula = 'classic';
    near(tone(8, 0, { formula }), [67, 67, 67]);
    near(tone(0, 10, { formula }), [132, 111, 79]);
    near(tone(15, 0, { formula, sun: NIGHT }), [42, 42, 71]);
    near(tone(0, 10, { formula, ...NETHER }), [158, 138, 107]);
    near(tone(0, 0, { formula, end: true }), [68, 76, 68]);
    near(tone(0, 10, { formula, end: true }), [160, 151, 119]);
    near(tone(0, 0, { formula, sun: NIGHT, nightVision: 1 }), [252, 252, 252]);
  });

  it('is that of 26.x', () => {
    const over: Partial<LightInput> = { formula: 'modern', brightness: 0.5, blockTint: [1, 0xd8 / 255, 0x8c / 255], ambientColor: gray(10), skyColor: WHITE };
    near(tone(8, 0, over), [123, 123, 123]);
    near(tone(15, 0, { ...over, skyFactor: 0.24, skyColor: BLUE }), [71, 71, 129]);
    near(tone(0, 0, over), [24, 24, 24]);
    near(tone(0, 10, over), [184, 161, 115]);
    near(tone(0, 7, over), [132, 115, 81]);
    near(tone(0, 7, { ...over, brightness: 0 }), [74, 64, 45]);
    near(tone(15, 0, { ...over, boss: 1 }), [220, 188, 188]);
    near(tone(0, 0, { ...over, nightVision: 1 }), [201, 201, 201]);
    near(tone(0, 0, { ...over, skyFactor: 0, ambientColor: [0x30 / 255, 0x28 / 255, 0x21 / 255] }), [96, 80, 66]);
    near(tone(0, 10, { ...over, skyFactor: 0, ambientColor: [0x30 / 255, 0x28 / 255, 0x21 / 255] }), [209, 179, 130]);
    near(tone(15, 0, { ...over, skyFactor: 0, ambientColor: [0x3f / 255, 0x47 / 255, 0x3f / 255] }), [114, 128, 114]);
    // the darkness effect can take everything
    expect(tone(3, 0, { ...over, gloom: 0.45 })).toEqual([0, 0, 0]);
  });

  it('gives a colour for what is lit without a shader', () => {
    const table = new Uint8Array(1024);
    fillLightmap({ light: lightInput() } as never, table);
    expect(toneAt(table, 15, 0, [0, 0, 0]).map(v => Math.round(v * 255))).toEqual([250, 250, 250]);
    expect(toneAt(table, 99, -4, [0, 0, 0])).toEqual(toneAt(table, 15, 0, [0, 0, 0]));
  });
});
