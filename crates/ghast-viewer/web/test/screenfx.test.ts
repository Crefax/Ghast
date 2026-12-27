/** Field of view, shaking view, overlays, the outline of the targeted block and the options for them (screenfx.ts, outline.ts, look-options.ts). */
import { describe, expect, it } from 'vitest';
import { mat4 } from '../src/math.js';
import { profileOf } from '../src/profile.js';
import { bobMatrix, firstPerson } from '../src/render/entity/anim.js';
import { shapeEdges } from '../src/render/outline.js';
import { ViewState, body, fluidAndDeath, fovFactor, frameAt, shake, stripOf, type Body } from '../src/render/screenfx.js';
import { LOOKS, LookOptions } from '../src/ui/look-options.js';

const V8 = profileOf('1.8.9'), V26 = profileOf('26.4.1');
const bot = (over: Partial<Body>): Body => ({ ...body(), ...over });
const speed = (amp: number) => ({ speed: { amp, left: 100 } }), slow = (amp: number) => ({ slowness: { amp, left: 100 } });

describe('field of view', () => {
  it('goes with speed, flight and the bow', () => {
    expect(fovFactor(bot({}))).toBe(1);
    expect(fovFactor(bot({ sprinting: true }))).toBeCloseTo(1.15);
    expect(fovFactor(bot({ flying: true, sprinting: true }))).toBeCloseTo(1.265);
    expect(fovFactor(bot({ effects: speed(1) }))).toBeCloseTo(1.2);
    expect(fovFactor(bot({ effects: slow(0) }))).toBeCloseTo(0.925);
    expect([0, 10, 20, 99].map(t => fovFactor(bot({ drawing: t })))).toEqual([1, 1 - 0.15 * 0.25, 0.85, 0.85]);
  });

  it('eases half the way per tick, and is there at once after a gap', () => {
    const v = new ViewState(), run = bot({ sprinting: true });
    v.advance(10, bot({}), 1);
    v.advance(11, run, 1);
    const at = (partial: number): number => v.fovAt(partial, 70, true, 'air', 0, 'modern');
    expect([at(0), at(1)].map(x => Math.round(x * 100) / 100)).toEqual([70, 75.25]);
    for (let t = 12; t < 30; t++) v.advance(t, run, 1);
    expect(at(1)).toBeCloseTo(80.5, 2);
    v.advance(500, bot({}), 1);
    expect(at(0)).toBe(70);
    v.advance(501, run, 1);
    expect(v.fovAt(1, 70, false, 'water', 0, 'modern')).toBe(70);
  });

  it('is less wide under water, and closes in on a dead bot', () => {
    expect(fluidAndDeath(0, 'water', 0, 'legacy')).toBeCloseTo(6 / 7);
    expect([fluidAndDeath(0, 'lava', 0, 'legacy'), fluidAndDeath(0, 'lava', 0, 'classic')]).toEqual([1, 6 / 7]);
    expect(fluidAndDeath(0, 'air', 20, 'modern')).toBeCloseTo(1 / (1 + 2 * (1 - 500 / 520)));
  });
});

describe('the view', () => {
  it('bobs as it did, on 26.x without the pitch of a fall', () => {
    const f = { ...firstPerson(), walked: 3.3, prevWalked: 3.1, bob: 0.1, prevBob: 0.08, tilt: 5, prevTilt: 2 }, want = bobMatrix(mat4(), f, 0.4);
    const got = shake(mat4(), f, 0.4, { bobbing: true, tilt: true }, body(), V8);
    got.forEach((v, i) => expect(v).toBeCloseTo(want[i], 5));
    const flat = shake(mat4(), f, 0.4, { bobbing: true, tilt: true }, body(), V26), level = bobMatrix(mat4(), { ...f, tilt: 0, prevTilt: 0 }, 0.4);
    flat.forEach((v, i) => expect(v).toBeCloseTo(level[i], 5));
    expect([...shake(mat4(), f, 0.4, { bobbing: false, tilt: true }, body(), V8)]).toEqual([...mat4()]);
  });

  it('tilts with a hit, away from where it came', () => {
    const f = { ...firstPerson(), hurt: 9 }, none = { bobbing: false, tilt: true };
    const front = shake(mat4(), f, 0.5, none, body(), V26), side = shake(mat4(), f, 0.5, none, bot({ hurtFrom: 90 }), V26);
    // from the front the view rolls about its own axis, from the side it nods
    expect(Math.abs(front[1])).toBeGreaterThan(0.1);
    expect(front[10]).toBeCloseTo(1);
    expect(Math.abs(side[1])).toBeLessThan(1e-6);
    expect(Math.abs(side[6])).toBeGreaterThan(0.1);
    expect([...shake(mat4(), f, 0.5, { bobbing: false, tilt: false }, body(), V26)]).toEqual([...mat4()]);
  });

  it('spins in a portal, more and more, and comes back faster', () => {
    const v = new ViewState();
    v.advance(0, bot({}), 1);
    for (let t = 1; t <= 40; t++) v.advance(t, bot({ inPortal: true }), 1);
    expect(v.portalAt(1)).toBeCloseTo(0.5);
    const m = mat4();
    v.spin(m, 40, 0);
    expect([...m]).not.toEqual([...mat4()]);
    for (let t = 41; t <= 53; t++) v.advance(t, bot({}), 1);
    expect(v.portalAt(1)).toBe(0);
    const still = mat4();
    v.spin(still, 60, 0);
    expect([...still]).toEqual([...mat4()]);
  });

  it('gets dark corners slowly', () => {
    const v = new ViewState();
    v.advance(0, bot({}), 1);
    expect(v.vignette).toBe(0);
    for (let t = 1; t <= 100; t++) v.advance(t, bot({}), 0);
    expect(v.vignette).toBeCloseTo(1 - 0.99 ** 100);
  });

  it('shows the frame of an animated texture', () => {
    const t = { frames: [[0, 2], [3, 1], [1, 5]] as Array<[number, number]> };
    expect([0, 1, 2, 3, 7, 8, 10].map(k => frameAt(t, k))).toEqual([0, 0, 3, 1, 1, 0, 3]);
    expect(frameAt({}, 9)).toBe(0);
  });

  it('takes the frames out of the block pack, not their mipmaps', () => {
    // two frames of 2 x 2 texels with their one mipmap, from byte 3 on
    const pack = new Uint8Array(3 + 2 * 20).map((_, i) => i);
    expect([...stripOf({ size: 2, at: 3, count: 2 }, pack)]).toEqual([...pack.subarray(3, 19), ...pack.subarray(23, 39)]);
  });
});

describe('the outline', () => {
  const lines = (boxes: number[][]): string[] => { const e = shapeEdges(boxes), out: string[] = []; for (let i = 0; i < e.length; i += 6) out.push(e.slice(i, i + 6).join()); return out.sort(); };

  it('of a box has twelve edges', () => {
    expect(lines([[0, 0, 0, 1, 1, 1]]).length).toBe(12);
    expect(lines([])).toEqual([]);
  });

  it('has no edges where boxes meet in a flat side', () => {
    // a cube in two halves is a cube; stairs have 21 edges less the ones that run on
    expect(lines([[0, 0, 0, 1, 0.5, 1], [0, 0.5, 0, 1, 1, 1]])).toEqual(lines([[0, 0, 0, 1, 1, 1]]));
    const stairs = lines([[0, 0, 0, 1, 0.5, 1], [0, 0.5, 0, 1, 1, 0.5]]);
    expect(stairs.length).toBe(18);
    expect(stairs).toContain('0,0.5,0.5,1,0.5,0.5'); // the step's inner corner
    expect(stairs).not.toContain('0,0.5,0,1,0.5,0');
  });

  it('keeps the edge two boxes touch in', () => {
    const l = lines([[0, 0, 0, 0.5, 0.5, 1], [0.5, 0.5, 0, 1, 1, 1]]);
    expect(l).toContain('0.5,0.5,0,0.5,0.5,1');
  });
});

describe('options', () => {
  const store = (kept: Record<string, string> = {}) => ({ kept, get: (k: string) => kept[k] ?? null, set: (k: string, v: string) => { kept[k] = v; } });

  it('begin as the game does', () => {
    const o = new LookOptions(store());
    expect(o.air(V26)).toEqual({ brightness: 0.5, clouds: 'fancy', cloudRange: 128, fogOverSky: true });
    expect(o.air(V8).brightness).toBe(0);
    expect(o.value('fov')).toBe(70);
    expect(new LookOptions(store(), undefined, true).air(V26).clouds).toBe('fast');
  });

  it('are kept, and the URL goes before until one is touched', () => {
    const s = store(), o = new LookOptions(s, new URLSearchParams('look=clouds:0,fov:95,brightness:0.3,nonsense:1,vignette:7'));
    expect([o.value('clouds'), o.value('fov'), o.brightness(V26), o.on('vignette')]).toEqual([0, 95, 0.3, true]);
    o.set('clouds', 2);
    o.set('clouds', 9);
    o.set('bobbing', 0);
    expect([o.value('clouds'), o.on('bobbing'), o.version]).toEqual([2, false, 2]);
    const again = new LookOptions(s);
    expect([again.value('clouds'), again.on('bobbing'), again.value('fov')]).toEqual([2, false, 70]);
    expect(new LookOptions(store({ 'viewer-look': 'not json' })).value('clouds')).toBe(2);
  });

  it('each has a value it can be set to', () => {
    for (const l of LOOKS) if ('choices' in l) expect(l.choices.some(c => c[0] === l.initial), l.id).toBe(true);
    expect(new Set(LOOKS.map(l => l.id)).size).toBe(LOOKS.length);
  });
});
