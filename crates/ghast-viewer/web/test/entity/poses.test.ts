/** Poses, joints, boxes and keyframes against numbers worked out by hand (oracle.test.ts has the real client's). */
import { describe, expect, it } from 'vitest';
import type { Clip, Part } from '../../src/shared/entity-data.js';
import { NOTHING, player, sample } from '../../src/render/entity/clips.js';
import { apply, identity, mat34, multiply, rotateX, rotateY, rotateZ, scale, translate } from '../../src/render/entity/m34.js';
import { POSES, poseName } from '../../src/render/entity/poses/index.js';
import { HIDDEN, Joint, M34, Rig, VERTEX, VertexWriter } from '../../src/render/entity/rig.js';
import { View } from '../../src/render/entity/view.js';

/** A model of parts `name`, `name<parent` or with their place `name@x,y,z`. */
function rig(...names: string[]): Rig {
  const parts: Part[] = [{ name: '' }];
  for (const n of names) {
    const [, name, parent, at] = /^(\w+)(?:<(\w+))?(?:@(.*))?$/.exec(n)!;
    parts.push({ name, parent: parent ? parts.findIndex((p) => p.name === parent) : 0, ...(at ? { at: at.split(',').map(Number) as Part['at'] } : {}) });
  }
  return new Rig({ size: [64, 64], parts });
}
function posed(pose: string, parts: string[], view: Partial<View>): Record<string, Joint> {
  const r = rig(...parts);
  r.reset();
  POSES[pose](r, () => NOTHING)(Object.assign(new View(), view));
  return Object.fromEntries(r.joints.map((j) => [j.name, j]));
}
const HUMAN = ['head', 'body', 'right_arm@-5,2,0', 'left_arm@5,2,0', 'right_leg@-1.9,12,0', 'left_leg@1.9,12,0'];
const LEGS = ['head', 'body', 'right_hind_leg', 'left_hind_leg', 'right_front_leg', 'left_front_leg'];
/** The walk at 0.6662 · pos = π / 3: its cosine is ½. */
const POS = Math.PI / 3 / 0.6662;

describe('poses', () => {
  it('a human walks: legs 1.4 times the arms, all in turn', () => {
    const p = posed('humanoid', HUMAN, { pos: POS, speed: 0.8, age: 0 });
    expect(p.right_leg.rx).toBeCloseTo(0.56, 4); expect(p.left_leg.rx).toBeCloseTo(-0.56, 4);
    // at age 0 the arms hang out by 0.1 and do not sway to the front
    expect(p.right_arm.rx).toBeCloseTo(-0.4, 4); expect(p.right_arm.rz).toBeCloseTo(0.1, 4); expect(p.left_arm.rz).toBeCloseTo(-0.1, 4);
  });

  it('a sneaking one bends, and an item lowers its arm by 18°', () => {
    const p = posed('humanoid', HUMAN, { crouching: true, right: 'item' });
    expect(p.body.rx).toBe(0.5); expect(p.head.y).toBeCloseTo(4.2, 4); expect(p.right_leg.z).toBe(4);
    expect(p.right_arm.rx).toBeCloseTo(-0.31416 + 0.4, 4); expect(p.right_arm.y).toBeCloseTo(5.2, 4);
  });

  it('a bow takes both arms to where the head looks', () => {
    const p = posed('humanoid', HUMAN, { right: 'bow', headX: 0.2, headY: 0.3 });
    expect(p.right_arm.rx).toBeCloseTo(-1.3708, 4); expect(p.left_arm.rx).toBeCloseTo(-1.3708, 4);
    expect(p.right_arm.ry).toBeCloseTo(0.2, 4); expect(p.left_arm.ry).toBeCloseTo(0.8, 4);
  });

  it('half a blow turns the body by nothing and brings the arm down', () => {
    // sin(√¼ · 2π) = 0; 1 - (¾)⁴ = 0.68359, its sine with π 0.83817; sin(π / 4) · 0.7 · 0.75 = 0.37123
    const p = posed('humanoid', HUMAN, { swing: 0.25 });
    expect(p.body.ry).toBeCloseTo(0, 6);
    expect(p.right_arm.rx).toBeCloseTo(-(0.83817 * 1.2 + 0.37123), 3);
    expect(p.right_arm.rz).toBeCloseTo(0.1 - 0.28284, 4); expect(p.left_arm.rx).toBeCloseTo(0, 4);
  });

  it('zombies hold their arms at 80°, hunting at 120°, and in 1.8.9 always at 90°', () => {
    expect(posed('zombie', HUMAN, {}).right_arm.rx).toBeCloseTo(-1.39626, 4);
    expect(posed('zombie', HUMAN, { aggressive: true }).left_arm.rx).toBeCloseTo(-2.0944, 4);
    expect(posed('zombie', HUMAN, { era: 8 }).left_arm.rx).toBeCloseTo(-1.5708, 4);
  });

  it('a swimmer looks ahead and kicks', () => {
    const p = posed('humanoid', HUMAN, { swim: 1, pos: 3 * Math.PI, headX: 0.5 });
    expect(p.head.rx).toBeCloseTo(-0.7854, 4);
    expect(p.right_leg.rx).toBeCloseTo(-0.3, 4); expect(p.left_leg.rx).toBeCloseTo(0.3, 4);
  });

  it('a second skin that hangs on the root goes where the first is, one on the part stays', () => {
    const loose = posed('humanoid', [...HUMAN, 'hat'], { headY: 0.7 }), hung = posed('humanoid', [...HUMAN, 'hat<head'], { headY: 0.7 });
    expect(loose.hat.ry).toBeCloseTo(0.7, 6); expect(hung.hat.ry).toBe(0);
  });

  it('beasts trot, creepers of 26.x with the other foot', () => {
    const cow = posed('cow', LEGS, { pos: POS, speed: 1 }), creeper = posed('creeper', LEGS, { pos: POS, speed: 1 });
    expect(cow.right_hind_leg.rx).toBeCloseTo(0.7, 4); expect(cow.left_front_leg.rx).toBeCloseTo(0.7, 4); expect(cow.right_front_leg.rx).toBeCloseTo(-0.7, 4);
    expect(creeper.right_hind_leg.rx).toBeCloseTo(-0.7, 4);
    expect(posed('creeper', LEGS, { pos: POS, speed: 1, era: 16 }).right_hind_leg.rx).toBeCloseTo(0.7, 4);
  });

  it('a chicken flaps, a slime cube does not', () => {
    const p = posed('chicken', ['head', 'right_wing', 'left_wing', 'right_leg', 'left_leg'], { flap: Math.PI / 2, flapSpeed: 0.5 });
    expect(p.right_wing.rz).toBeCloseTo(1, 6); expect(p.left_wing.rz).toBeCloseTo(-1, 6);
    expect(posed('magma_cube', ['cube0', 'cube1'], { squish: 1 }).cube1.y).toBeCloseTo(-5.1, 5);
  });

  it('an enderman walks with small steps, holds its block and opens its mouth', () => {
    const p = posed('enderman', [...HUMAN, 'hat<head'], { pos: 0, speed: 1, carrying: true, screaming: true });
    expect(p.right_leg.rx).toBeCloseTo(0.4, 6); expect(p.left_arm.rx).toBe(-0.5); expect(p.right_arm.rz).toBe(0.05);
    expect(p.head.y).toBe(-5); expect(p.hat.y).toBe(5);
  });

  it('a horse on its hind legs', () => {
    const p = posed('horse', ['body', 'head_parts@0,4,-12', 'tail<body', 'right_hind_leg@-4,14,7', 'left_hind_leg@4,14,7', 'right_front_leg@-4,14,-10', 'left_front_leg@4,14,-10'], { rear: 1, age: 0 });
    expect(p.body.rx).toBeCloseTo(-0.7854, 4); expect(p.left_front_leg.y).toBe(2); expect(p.left_front_leg.z).toBe(-6);
    // -60° and the paw's beat at age 0: cos π = -1
    expect(p.left_front_leg.rx).toBeCloseTo(-2.0472, 4); expect(p.right_front_leg.rx).toBeCloseTo(-0.0472, 4); expect(p.right_hind_leg.rx).toBeCloseTo(0.2618, 4);
    expect(p.head_parts.y).toBe(-4); expect(p.head_parts.z).toBe(-4);
  });

  it('spiders of the older versions spread their legs in the pose', () => {
    const names = ['hind', 'middle_hind', 'middle_front', 'front'].flatMap((n) => [`right_${n}_leg`, `left_${n}_leg`]);
    const p = posed('spider', ['head', ...names], { era: 8 });
    expect(p.right_hind_leg.rz).toBeCloseTo(-0.7854, 4); expect(p.left_middle_front_leg.rz).toBeCloseTo(0.5812, 4); expect(p.right_front_leg.ry).toBeCloseTo(-0.7854, 4);
  });

  it('finds the pose of a class it does not know by what it extends', () => {
    expect(poseName('adult_wolf', {})).toBe('wolf');
    expect(poseName('frost_cow', { frost_cow: { base: 'cow' } })).toBe('cow');
    expect(poseName('thing', { thing: {} })).toBeUndefined();
  });
});

describe('joints', () => {
  it('writes the matrix of a child behind its parent, and nothing of a hidden one', () => {
    const r = rig('a@0,0,16', 'b<a@16,0,0', 'c<b');
    r.reset();
    r.find('a')!.ry = Math.PI / 2;
    const out = new Float32Array(4 * M34);
    r.matrices(scale(mat34(), 1 / 16), out, 0);
    // b lies on a's x axis, which looks to -z after a quarter turn about y: (0, 0, 16) + (0, 0, -16)
    expect([out[2 * M34 + 3], out[2 * M34 + 7], out[2 * M34 + 11]].map((v) => Math.round(v * 1e5) / 1e5 + 0)).toEqual([0, 0, 0]);
    r.find('b')!.visible = false;
    r.matrices(mat34(), out, 0);
    expect(out[2 * M34 + 3]).toBe(HIDDEN); expect(out[3 * M34 + 3]).toBe(HIDDEN);
    r.find('b')!.visible = true; r.find('b')!.bare = true;
    r.matrices(mat34(), out, 0);
    expect(out[2 * M34 + 3]).toBe(HIDDEN); expect(out[3 * M34 + 3]).not.toBe(HIDDEN);
  });

  it('turns further about its own axes', () => {
    const j = new Joint('x');
    j.rx = 0.3; j.ry = 0.2; j.rz = -0.4;
    j.turn('yx', 0.5, 0.7);
    const want = rotateX(rotateY(rotateX(rotateY(rotateZ(mat34(), -0.4), 0.2), 0.3), 0.5), 0.7), got = rotateX(rotateY(rotateZ(mat34(), j.rz), j.ry), j.rx);
    got.forEach((v, i) => expect(v).toBeCloseTo(want[i], 5));
  });

  it('a name that is there twice is the part nearest to the root', () => {
    const r = new Rig({ size: [1, 1], parts: [{ name: '' }, { name: 'baby_head', parent: 0 }, { name: 'head', parent: 1 }, { name: 'head', parent: 0 }] });
    expect(r.joint('head').index).toBe(3);
  });
});

describe('matrices', () => {
  it('puts each step before the ones that are there', () => {
    const m = translate(rotateY(translate(mat34(), 1, 2, 3), Math.PI / 2), 0, 0, 5);
    const at = apply(m, 0, 0, 0);
    expect(at.map((v) => Math.round(v * 1e5) / 1e5)).toEqual([6, 2, 3]);
    const n = rotateZ(scale(mat34(), 2), 0.3), p = multiply(mat34(), m, n);
    const [x, y, z] = apply(n, 1, 2, 3);
    apply(p, 1, 2, 3).forEach((v, i) => expect(v).toBeCloseTo(apply(m, x, y, z)[i], 5));
    expect([...identity(p)]).toEqual([1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0]);
  });
});

/** The vertices of a box: place, uv in texels, normal. */
function box(c: Parameters<VertexWriter['cube']>[0]): Array<{ p: number[]; uv: number[]; n: number[] }> {
  const w = new VertexWriter();
  w.cube(c, 0, [64, 32]);
  const d = w.data(), f = new Float32Array(d.buffer, d.byteOffset, d.length / 4), i8 = new Int8Array(d.buffer, d.byteOffset, d.length);
  return Array.from({ length: w.count }, (_, i) => ({ p: [...f.subarray(i * 7, i * 7 + 3)], uv: [f[i * 7 + 3] * 64, f[i * 7 + 4] * 32], n: [0, 1, 2].map((k) => Math.round(i8[i * VERTEX + 20 + k] / 127)) }));
}

describe('boxes', () => {
  const c = { uv: [10, 4] as [number, number], from: [0, 0, 0] as [number, number, number], size: [4, 6, 2] as [number, number, number] };
  const corner = (v: ReturnType<typeof box>, n: number[], p: number[]): number[] => v.find((x) => x.n.join() === n.join() && x.p.join() === p.join())!.uv;

  it('unfolds a box as the game does', () => {
    const v = box(c);
    expect(v).toHaveLength(36);
    // front (north): behind the west side's 2 texels, below the top's 2
    expect(corner(v, [0, 0, -1], [0, 0, 0])).toEqual([12, 6]); expect(corner(v, [0, 0, -1], [4, 6, 0])).toEqual([16, 12]);
    // west: from the back to the front; east the other way; the back from right to left
    expect(corner(v, [-1, 0, 0], [0, 0, 2])).toEqual([10, 6]); expect(corner(v, [1, 0, 0], [4, 0, 2])).toEqual([18, 6]); expect(corner(v, [0, 0, 1], [4, 0, 2])).toEqual([18, 6]);
    // top and bottom side by side above the front
    expect(corner(v, [0, -1, 0], [0, 0, 2])).toEqual([12, 4]); expect(corner(v, [0, 1, 0], [0, 6, 2])).toEqual([16, 4]);
  });

  it('every side runs counterclockwise seen from outside, mirrored or not', () => {
    for (const v of [box(c), box({ ...c, mirror: true }), box({ ...c, grow: [0.5, 0.5, 0.5] })]) for (let i = 0; i < v.length; i += 3) {
      const [a, b, d] = v.slice(i, i + 3).map((x) => x.p), e = b.map((x, k) => x - a[k]), f = d.map((x, k) => x - a[k]);
      const cross = [e[1] * f[2] - e[2] * f[1], e[2] * f[0] - e[0] * f[2], e[0] * f[1] - e[1] * f[0]];
      expect(cross.reduce((s, x, k) => s + x * v[i].n[k], 0)).toBeGreaterThan(0);
    }
  });

  it('mirrors in x, grows to all sides, and leaves sides out', () => {
    expect(corner(box({ ...c, mirror: true }), [0, 0, -1], [4, 0, 0])).toEqual([12, 6]);
    expect(Math.min(...box({ ...c, grow: [1, 0, 0] }).map((v) => v.p[0]))).toBe(-1);
    expect(box({ ...c, sides: 4 | 8 })).toHaveLength(12);
  });
});

describe('keyframes', () => {
  const clip: Clip = { length: 2, loop: true, parts: { a: [{ of: 'rot', frames: [{ t: 0, v: [0, 0, 0] }, { t: 1, v: [1, 0, 0] }, { t: 2, v: [0, 0, 0] }] }], root: [{ of: 'at', frames: [{ t: 0.5, v: [0, 3, 0] }] }] } };

  it('goes straight, or through the points of the four around', () => {
    const frames = clip.parts.a[0].frames, smooth = frames.map((f) => ({ ...f, smooth: true as const }));
    expect(sample(frames, 0.25, 0)).toBeCloseTo(0.25, 6); expect(sample(frames, 9, 0)).toBe(0);
    // ½ (2·0 + (1 - 0)·½ + (0 - 0 + 4 - 0)·¼ + (0 - 0 - 3 + 0)·⅛)
    expect(sample(smooth, 0.5, 0)).toBeCloseTo(0.5625, 6);
    expect(sample([{ t: 0, v: [0, 0, 0] }, { t: 1, v: [5, 0, 0], pre: [1, 0, 0] }], 0.5, 0)).toBeCloseTo(0.5, 6);
  });

  it('adds to the pose, loops, and moves the whole by the name root', () => {
    const r = rig('a'), p = player(clip, r);
    p.at(2.5, 0.5);
    expect(r.joint('a').rx).toBeCloseTo(0.25, 6); expect(r.root.y).toBe(1.5);
    r.reset(); p.since(NaN, 100); expect(r.root.y).toBe(0);
    p.since(90, 100); expect(r.joint('a').rx).toBeCloseTo(0.5, 6);
  });
});
