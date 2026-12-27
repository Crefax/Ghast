import { describe, expect, it } from 'vitest';
import type { ItemNode, ItemsFile } from '../../src/shared/item-data.js';
import type { Item } from '../../src/shared/protocol2.js';
import { Being } from '../../src/render/entity/being.js';
import { lay } from '../../src/render/entity/cloths.js';
import { Displays, between, slerp, standOf } from '../../src/render/entity/displays.js';
import { FirstHand, sameItem } from '../../src/render/entity/firsthand.js';
import type { Batch } from '../../src/render/entity/batch.js';
import { identity, mat34, translate } from '../../src/render/entity/m34.js';
import { Print } from '../../src/render/entity/print.js';
import { lie } from '../../src/render/entity/rails.js';
import type { Tex } from '../../src/render/entity/sheets.js';
import { sit } from '../../src/render/entity/seats.js';
import { flatFaces } from '../../src/render/entity/shapes.js';
import { glitters, moves } from '../../src/render/entity/stacks.js';
import { heap, orbPicture } from '../../src/render/entity/things.js';

const being = (type: string, more: Partial<Being> = {}, id = 7, w = 0.6, h = 1.8): Being => Object.assign(new Being(id, type === 'player' ? 1 : 3, `minecraft:${type}`, 26, w, h), more);
const item = (id: string, more: Partial<Item> = {}): Item => ({ id: `minecraft:${id}`, ...more }) as Item;

describe('flat items', () => {
  it('have edges only where the picture ends', () => {
    // one texel: two faces of the whole picture, and four edges around the texel
    const one = flatFaces((x, y) => x === 3 && y === 5, 16);
    expect(one).toHaveLength(6);
    const top = one.find((f) => f.normal[1] === 1)!;
    expect(top.pos.map((p) => p[1])).toEqual(Array(4).fill(1 - 5 / 16)); expect([top.pos[0][0], top.pos[2][0]]).toEqual([3 / 16, 4 / 16]);
    expect([...new Set(top.pos.map((p) => p[2]))]).toEqual([7.5 / 16, 8.5 / 16]);
    // a full square: one run along each side
    expect(flatFaces(() => true, 16)).toHaveLength(6);
    // a hole has edges inside
    expect(flatFaces((x, y) => !(x === 8 && y === 8), 16)).toHaveLength(10);
  });
});

describe('stacks', () => {
  const node = (n: unknown): ItemNode => n as ItemNode;
  it('know whether they change with their holder or by themselves', () => {
    expect(moves(4)).toBe(0);
    expect(moves(node({ type: 'range_dispatch', property: 'time', entries: [], fallback: 1 }))).toBe(2);
    expect(moves(node({ type: 'composite', models: [1, node({ type: 'condition', property: 'using_item', on_true: 1, on_false: 2 })] }))).toBe(1);
    expect(moves(node({ type: 'select', property: 'charge_type', cases: [{ when: ['arrow'], model: 3 }], fallback: 1 }))).toBe(0);
  });
  it('shine if they are enchanted, by the server\'s word or by what they are', () => {
    const items = { foil: ['enchanted_golden_apple'], potionFoil: true, items: {} } as unknown as ItemsFile;
    expect(glitters(items, item('iron_sword'))).toBe(false); expect(glitters(items, item('iron_sword', { glint: true }))).toBe(true);
    expect(glitters(items, item('enchanted_golden_apple'))).toBe(true); expect(glitters(items, item('enchanted_golden_apple', { glint: false }))).toBe(false);
    expect(glitters(items, item('potion', { brew: 'minecraft:strength' }))).toBe(true); expect(glitters(items, item('potion', { brew: 'minecraft:water' }))).toBe(false);
  });
  it('lie in a heap by their number', () => {
    expect([1, 2, 16, 17, 32, 33, 48, 49, 64].map(heap)).toEqual([1, 2, 2, 3, 3, 4, 4, 5, 5]);
    expect([0, 2, 3, 7, 2476, 2477].map(orbPicture)).toEqual([0, 0, 1, 2, 9, 10]);
  });
  it('are the same to the hand when only their wear or number changes', () => {
    expect(sameItem(item('iron_pickaxe', { damage: 1, max: 250 }), item('iron_pickaxe', { damage: 2, max: 250 }))).toBe(true);
    expect(sameItem(item('stone', { count: 3 }), item('stone'))).toBe(true);
    expect(sameItem(item('iron_pickaxe'), item('iron_pickaxe', { glint: true }))).toBe(false);
    expect([sameItem(undefined, undefined), sameItem(undefined, item('stone'))]).toEqual([true, false]);
  });
  it('that need two hands hide the other one', () => {
    const v = { using: true, useLeft: false, leftHanded: false }, bow = item('bow'), loaded = item('crossbow', { charged: 'minecraft:arrow' }), torch = item('torch');
    expect(FirstHand.shown(bow, torch, v)).toEqual([true, false]);
    expect(FirstHand.shown(bow, torch, { ...v, using: false })).toEqual([true, true]);
    expect(FirstHand.shown(torch, bow, { ...v, useLeft: true })).toEqual([false, true]);
    expect(FirstHand.shown(loaded, torch, { ...v, using: false })).toEqual([true, false]);
    expect(FirstHand.shown(torch, item('shield'), { ...v, useLeft: true })).toEqual([true, true]);
  });
});

describe('cloth', () => {
  it('takes a pattern in its colour', () => {
    const ground = Uint8ClampedArray.of(100, 100, 100, 255, 100, 100, 100, 255, 0, 0, 0, 0), over = Uint8ClampedArray.of(255, 255, 255, 255, 255, 255, 255, 0, 255, 255, 255, 51);
    lay(ground, over, 0xff8000);
    expect([...ground.slice(0, 8)]).toEqual([255, 128, 0, 255, 100, 100, 100, 255]);
    expect(ground[11]).toBe(51);
  });
  it('before 1.15 a pattern is a mask: its red is how much, the colour lies on the cloth', () => {
    const cloth = Uint8ClampedArray.of(200, 200, 200, 255), ground = cloth.slice();
    lay(ground, Uint8ClampedArray.of(0, 0, 0, 255), 0x000000, cloth);
    expect([...ground]).toEqual([200, 200, 200, 255]);
    lay(ground, Uint8ClampedArray.of(255, 255, 255, 255), 0xff0000, cloth); lay(ground, Uint8ClampedArray.of(255, 0, 0, 0), 0x00ff00, cloth);
    expect([...ground]).toEqual([200, 0, 0, 255]);
  });
});

describe('displays', () => {
  it('go from one state to the next in their time', () => {
    const b = being('block_display', { ticks: 10 }), d = new Displays();
    b.meta = { scale: [1, 1, 1] };
    expect(d.at(b, 0).size).toEqual([1, 1, 1]);
    b.meta = { scale: [3, 1, 1], translation: [0, 2, 0], transformation_interpolation_duration: 10 }; b.changes++;
    expect(d.at(b, 0).size).toEqual([1, 1, 1]);
    b.ticks = 15;
    expect([d.at(b, 0).size[0], d.at(b, 0).move[1]]).toEqual([2, 1]);
    b.ticks = 30;
    expect(d.at(b, 0).size).toEqual([3, 1, 1]);
  });
  it('turn the short way', () => {
    const half = slerp(0.5, [0, 0, 0, 1], [0, 0, 0, -1]);
    expect(Math.abs(half[3])).toBeCloseTo(1, 9);
    const q = slerp(0.5, [0, 0, 0, 1], [0, Math.SQRT1_2, 0, Math.SQRT1_2]);
    expect(q[1]).toBeCloseTo(Math.sin(Math.PI / 8), 9);
    const a = standOf({ meta: {} }), b = standOf({ meta: { shadow_radius: 2, left_rotation: 'nonsense' } });
    expect(between(0.25, a, b).radius).toBe(0.5); expect(b.left).toEqual([0, 0, 0, 1]);
  });
});

describe('a print', () => {
  const tex = (ready: boolean): Tex => ({ ready }) as Tex, mesh = { id: 1, first: 0, count: 3 };
  it('puts what it took on the batch again, moved and in the light of its place', () => {
    const print = new Print(), put: unknown[] = [], out = new Float32Array(48);
    print.block = 7; print.tint = 0xff112233;
    print.put(mesh, print.at(translate(identity(mat34()), 0.5, 1, 0.25)), tex(true), 'solid', 2);
    print.plain(); print.block = 0;
    print.putBlocks(mesh, print.at(identity(mat34())), 6, 'cutout');
    expect(print.good).toBe(true);
    const batch = { matrices: out, room: () => 2, plain: () => { /* nothing */ }, put(_m: unknown, base: number, _t: unknown, look: string, order: number) { put.push([base, look, order, this.block, this.sky, this.tint]); }, putBlocks(_m: unknown, base: number, sheet: number) { put.push([base, sheet, this.block]); }, block: 0, sky: 0, tint: 0 };
    print.replay(batch as unknown as Batch, 10, 20, 30, 3, 12);
    expect(put).toEqual([[2, 'solid', 2, 7, 12, 0xff112233], [3, 6, 3]]);
    expect([out[24 + 3], out[24 + 7], out[24 + 11]]).toEqual([10.5, 21, 30.25]); expect([out[36 + 3], out[36], out[36 + 5]]).toEqual([10, 1, 1]);
  });
  it('is not the last word while a picture is missing', () => {
    const print = new Print(), late = tex(false);
    print.put(mesh, 0, late, 'solid');
    expect(print.good).toBe(false);
    late.ready = true;
    // (what could not be known while it loaded is worked out again)
    expect(print.good).toBe(false);
    const gone = tex(true), other = new Print();
    other.put(mesh, 0, gone, 'solid'); expect(other.good).toBe(true);
    gone.ready = false; expect(other.good).toBe(false);
  });
});

describe('carts and boats', () => {
  it('TNT on a cart burns once it is lit', () => {
    const cart = being('tnt_minecart');
    cart.tick(); expect(cart.at(0).fuse).toBe(-1);
    cart.event(10); cart.tick(); cart.tick();
    expect(cart.at(0.5).fuse).toBe(78.5);
  });
  it('a cart lies along its rail', () => {
    const flat = lie({ shape: 'east_west', x: 3, y: 64, z: 5 }, 3.25, 5.9)!;
    expect([flat.x, flat.y, flat.z]).toEqual([3.25, 64.0625, 5.5]); expect(flat.pitch).toBeCloseTo(0, 9);
    const up = lie({ shape: 'ascending_east', x: 0, y: 64, z: 0 }, 0.5, 0.5)!;
    expect(up.y).toBeCloseTo(64.5625, 6); expect(Math.abs(up.pitch)).toBeGreaterThan(40);
    const bend = lie({ shape: 'south_east', x: 0, y: 64, z: 0 }, 0.5, 0.5)!;
    expect(Math.abs(Math.abs(bend.yaw % 90) - 45)).toBeCloseTo(0, 6);
    expect(lie({ shape: 'straight', x: 0, y: 0, z: 0 }, 0, 0)).toBeNull();
  });
  it('two in a boat face where it goes, animals stand across it', () => {
    const boat = being('oak_boat', { x: 10, y: 64, z: 10, yaw: 0 }, 1, 1.375, 0.5625), man = being('player', { yaw: Math.PI, headYaw: Math.PI }, 2), pig = being('pig', {}, 4, 0.9, 0.9);
    for (const b of [man, pig]) b.mount = boat;
    sit(man, boat, 0, 2); sit(pig, boat, 1, 2);
    // the boat goes to -z: the first one sits before the second
    expect(man.z).toBeCloseTo(10 - 0.2, 6); expect(pig.z).toBeCloseTo(10 + 0.4, 6);
    const v = man.at(0);
    // who looks back turns the head as far as it goes
    expect(v.bodyYaw).toBeCloseTo(Math.PI, 6); expect(Math.abs(v.headY)).toBeCloseTo(105 * Math.PI / 180, 6);
    expect(pig.at(0).bodyYaw).toBeCloseTo(Math.PI * 1.5, 6);
    sit(pig, boat, 0, 1); expect(pig.at(0).bodyYaw).toBeCloseTo(Math.PI, 6);
  });
});
