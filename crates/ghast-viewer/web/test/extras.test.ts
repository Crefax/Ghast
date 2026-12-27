/// <reference lib="dom" />
/** The extras' pure parts (src/extras): lines, trail, overlays, map, marks of a recording, places, plans, who is clicked. */
import { describe, expect, it } from 'vitest';
import { BlockBook, blockWords, spawnRule, spawnsAt } from '../src/extras/blocks.js';
import { fileName } from '../src/extras/capture.js';
import { LineSet } from '../src/extras/lines.js';
import { MapQueue, NOTHING, SLICE, columnPixels, floors, shade, slices, tops, type Ground } from '../src/extras/mapcolors.js';
import { Marks, Playhead } from '../src/extras/marks.js';
import { blockCard, chunkBorders, footing, groundMarks, hitboxes } from '../src/extras/overlays.js';
import { pick, plainName, rayAt, type Who } from '../src/extras/people.js';
import { Places } from '../src/extras/places.js';
import { DRAW, Plans } from '../src/extras/plans.js';
import { Trail, trailColor } from '../src/extras/trail.js';
import { forward } from '../src/math.js';
import { EVENT, Reader, S, SELF, Writer } from '../src/shared/protocol.js';
import { S2, type WorldInfo } from '../src/shared/protocol2.js';
import { BoxFacts, WorldBox, fillBox } from '../src/world/box.js';
import { column, store, world } from './world/fixture.js';

/** The lines of a set in page coordinates. */
const linesOf = (s: LineSet): Array<{ from: number[]; to: number[]; colors: number[] }> => Array.from({ length: s.count }, (_, i) => {
  const at = (k: number): number => +(s.floats[i * 8 + k] + [s.origin.x, s.origin.y, s.origin.z][k % 3]).toFixed(3);
  return { from: [0, 1, 2].map(at), to: [3, 4, 5].map(at), colors: [s.words[i * 8 + 6], s.words[i * 8 + 7]] };
});

describe('lines', () => {
  it('stay exact far from the middle of the world, and keep their colours when the set grows', () => {
    const s = new LineSet().begin(29_999_990.3, 70, -29_999_990.7);
    for (let i = 0; i < 200; i++) s.add(29_999_990.25 + i / 4, 70.5, -29_999_990.5, 29_999_990.5, 71, -29_999_990, 0xff8000 + i, 0xffffff);
    const l = linesOf(s);
    expect(l).toHaveLength(200);
    expect(l[199]).toEqual({ from: [29_999_990.25 + 199 / 4, 70.5, -29_999_990.5], to: [29_999_990.5, 71, -29_999_990], colors: [0xff8000 + 199, 0xffffff] });
    expect(l[0].colors).toEqual([0xff8000, 0xffffff]);
  });
});

describe('the trail', () => {
  const walk = (t: Trail, steps: number, at: (i: number) => [number, number, number], from = 0, keep = 60_000): void => { for (let i = 0; i < steps; i++) t.push(from + i * 50, ...at(i), keep); };
  it('has few points on a straight way, and one at every corner', () => {
    const t = new Trail();
    walk(t, 200, i => (i < 100 ? [i * 0.2, 64, 0] : [100 * 0.2, 64, (i - 99) * 0.2]));
    expect(t.points.length).toBeLessThan(10);
    const xs = t.points.map(p => Math.max(...[p.x])), corner = Math.max(...xs);
    expect(corner).toBeCloseTo(20, 0);
    const s = new LineSet();
    t.lines(s, 10_000, 60_000, { x: 20, y: 64, z: 20 });
    const l = linesOf(s);
    for (let i = 1; i < l.length; i++) expect(l[i].from).toEqual(l[i - 1].to); // one line
    expect(l[0].from[0]).toBe(0);
    expect(l[l.length - 1].colors[1]).toBe(trailColor(0));
  });
  it('is not drawn through a teleport, and forgets what is too old', () => {
    const t = new Trail();
    walk(t, 20, i => [i, 64, 0]);
    t.push(2000, 500, 70, 500, 60_000);
    t.push(2050, 501, 70, 500, 60_000);
    const s = new LineSet();
    t.lines(s, 2050, 60_000, { x: 501, y: 70, z: 500 });
    expect(linesOf(s).every(l => Math.abs(l.from[0] - l.to[0]) < 20)).toBe(true);
    t.push(100_000, 502, 70, 500, 60_000);
    expect(t.points).toHaveLength(1);
    t.push(5, 0, 0, 0, 60_000); // a recording that went back
    expect(t.points).toEqual([{ t: 5, x: 0, y: 0, z: 0, first: true }]);
  });
  it('goes from blue to yellow', () => {
    expect([trailColor(1), trailColor(0), trailColor(7), trailColor(-1)]).toEqual([0x3f51d8, 0xffd84a, 0x3f51d8, 0xffd84a]);
  });
});

describe('overlays', () => {
  it('borders stand on the column one is in', () => {
    const s = new LineSet();
    chunkBorders(s, -3, 70, 20, -64, 320);
    const l = linesOf(s), own = l.filter(o => o.from[1] === -64 && o.to[1] === 320 && o.colors[0] === 0xffd84a).map(o => [o.from[0], o.from[2]]);
    expect(own.sort((a, b) => a[0] - b[0] || a[1] - b[1])).toEqual([[-16, 16], [-16, 32], [0, 16], [0, 32]]);
    // the net is in the section one is in only
    const net = l.filter(o => o.colors[0] === 0xffd84a && o.to[1] !== 320);
    expect(Math.min(...net.flatMap(o => [o.from[1], o.to[1]]))).toBe(64);
    expect(Math.max(...net.flatMap(o => [o.from[1], o.to[1]]))).toBe(80);
  });
  const zombie: Who = { id: 1, player: false, alive: true, name: 'Zombie', x: 5, y: 64, z: 5, width: 0.6, height: 1.95, eye: 1.74, yaw: 0, pitch: 0 };
  it('hitboxes are as large as the entity, things have no eyes', () => {
    const s = new LineSet();
    hitboxes(s, [zombie, { ...zombie, id: 2, alive: false }, { ...zombie, id: 3, x: 500 }], { x: 0, y: 64, z: 0 }, 64);
    expect(s.count).toBe(12 + 5 + 12);
    expect(linesOf(s).at(16)).toEqual({ from: [5, 65.74, 5], to: [5, 65.74, 3], colors: [0x54b8ff, 0x54b8ff] });
    hitboxes(s, [zombie], { x: 5, y: 65.7, z: 5 }, 64, zombie.id);
    expect(s.count).toBe(0); // one looks through its eyes
  });

  const f = world(), { stone, glass, torch, water, glowstone, short_grass: grass } = f.id;
  const book = new BlockBook({ family: 'modern', blocks: f.data, pack: new ArrayBuffer(0), biomes: [], colormaps: new ArrayBuffer(0) }, f.table);
  it('finds the ground one can stand on in the blocks around', () => {
    const s = store(f, 0, 3);
    // a floor at y 10 with a hole, a table over it that leaves one block of room, a grass plant
    for (let cz = -1; cz <= 1; cz++) for (let cx = -1; cx <= 1; cx++) s.load(column(cx, cz, 0, 3, (x, y, z) => (y === 10 && !(x === 9 && z === 8) ? stone : y === 12 && x === 7 && z === 8 ? stone : y === 11 && x === 8 && z === 9 ? grass : 0)));
    const box = new WorldBox(f.data.shapes);
    box.set(fillBox(s, new BoxFacts(s.states), 8.5, 12, 8.5));
    const at = footing(box, 8.5, 12, 8.5, 1, 4), places = Array.from({ length: at.length / 3 }, (_, i) => [...at.slice(i * 3, i * 3 + 3)].join());
    expect(places.sort()).toEqual(['7,11,7', '7,11,9', '7,13,8', '8,11,7', '8,11,8', '8,11,9', '9,11,7', '9,11,9'].sort());
  });
  it('monsters need solid ground, no light of their own and an open block', () => {
    expect(book.spawnable(stone, 0)).toBe(true);
    expect(book.spawnable(stone, grass)).toBe(true);
    for (const [below, inside] of [[glass, 0], [glowstone, 0], [stone, torch], [stone, water], [0, 0], [60000, 0]]) expect(book.spawnable(below, inside), `${below} ${inside}`).toBe(false);
    expect(book.spawnable(f.id.slab, 0)).toBe(false);
    expect(book.spawnable(f.id.slab + 1, 0)).toBe(true); // the upper half
  });
  it('knows the light of every version\'s rule', () => {
    const nether = { typeData: { monster_spawn_block_light_limit: 15 } } as unknown as WorldInfo;
    expect([spawnRule(8, null).block, spawnRule(16, null).block, spawnRule(18, null).block, spawnRule(26, nether).block]).toEqual([7, 7, 0, 15]);
    const old = spawnRule(12, null), now = spawnRule(26, null);
    expect([spawnsAt(old, 7), spawnsAt(old, 8), spawnsAt(now, 1), spawnsAt(now, 0), spawnsAt(now, 0xf0), spawnsAt(now, 0x70)]).toEqual(['always', 'never', 'never', 'always', 'night', 'always']);
  });
  it('marks only where something can come, or everything with its light', () => {
    const at = Int32Array.of(1, 5, 1, 2, 5, 1, 3, 5, 1), light = [0x00, 0xf0, 0x0e], states = [stone, 0, stone, 0, stone, 0], rule = spawnRule(26, null);
    expect(groundMarks(at, light, states, book, rule, false)).toEqual({ at: Int32Array.of(1, 5, 1, 0, 2, 5, 1, 0xf0), spawn: ['always', 'night'], count: 2 });
    expect(groundMarks(at, light, states, book, rule, true).spawn).toEqual(['always', 'night', 'never']);
  });
  it('writes a block in words', () => {
    expect(blockCard(book, f.id.slab + 1, 0xf3, { x: 1, y: -60, z: 3 }, 'minecraft:old_growth_pine_taiga')).toEqual({ title: 'Slab', lines: ['half=top', 'at 1 -60 3', 'light: sky 15, blocks 3', 'biome: old growth pine taiga'] });
    expect(blockWords('')).toBe('Unknown');
  });
});

describe('who is clicked', () => {
  const at = (id: number, x: number, z: number): Who => ({ id, player: false, alive: true, name: '', x, y: 64, z, width: 0.6, height: 1.8, eye: 1.6, yaw: 0, pitch: 0 });
  const eye = { x: 0, y: 65, z: 0, yaw: 0, pitch: 0 };
  it('is the nearest on the line, before a wall', () => {
    const who = [at(1, 0, -10), at(2, 0, -5), at(3, 3, -5), at(4, 0, 5)];
    expect(pick(who, eye, [0, 0, -1], 100)?.id).toBe(2);
    expect(pick(who, eye, [0, 0, -1], 4)).toBe(null);
    expect(pick(who, eye, [0, 1, 0], 100)).toBe(null);
  });
  it('the middle of the picture is where the camera looks, its edges half the field of view away', () => {
    const v = { ...eye, yaw: 0.7, pitch: -0.4 }, mid = rayAt(v, 1.2, 1.5, 0, 0);
    forward(0.7, -0.4).forEach((c, i) => expect(mid[i]).toBeCloseTo(c, 6));
    const angle = (a: number[], b: number[]): number => Math.acos(a.reduce((n, c, i) => n + c * b[i], 0));
    expect(angle(mid, rayAt(v, 1.2, 1.5, 0, 1))).toBeCloseTo(0.6, 6);
    expect(rayAt(v, 1.2, 1.5, 0, 1)[1]).toBeGreaterThan(mid[1]);
    // to the right: yaw goes down
    const right = rayAt({ ...eye }, 1.2, 1, 1, 0);
    expect(right[0]).toBeGreaterThan(0);
  });
  it('things have readable names', () => { expect(['minecraft:zombie_villager', 'PigZombie', ''].map(plainName)).toEqual(['Zombie villager', 'Pig zombie', 'Something']); });
});

describe('the map', () => {
  const ground = (h: (i: number) => number): Ground => ({ top: Int16Array.from({ length: 256 }, (_, i) => h(i)), biomes: new Uint16Array(256) });
  const paint = { mapColor: (s: number) => (s === 1 ? 0x808080 : 0x204060) };
  it('asks for the block under every top', () => {
    const at = tops(-1, 2, ground(i => 60 + (i & 15)));
    expect([...at.slice(0, 6)]).toEqual([-16, 59, 32, -15, 60, 32]);
    expect([...at.slice(-3)]).toEqual([-1, 74, 47]);
  });
  it('is lighter where the ground rises and darker where it falls, over the border of a column too', () => {
    const px = columnPixels(0, 0, ground(i => (i >= 128 ? 70 : 64)), ground(() => 80), new Uint32Array(256).fill(1), paint, null), at = (i: number): number => px[i * 4];
    expect(at(128)).toBeGreaterThan(at(100)); // a step up
    expect(at(0)).toBeLessThan(at(16)); // lower than the column north of it
    expect(at(144)).toBe(at(100));
    expect([shade(0) < shade(1), shade(-1) < shade(0), shade(99) <= 1.1, shade(-99) > 0.4]).toEqual([true, true, true, true]);
    expect([...columnPixels(0, 0, ground(() => 0), undefined, new Uint32Array(256), paint, null).slice(0, 4)]).toEqual([NOTHING >> 16, NOTHING >> 8 & 255, NOTHING & 255, 255]);
  });
  it('under a roof it shows the first floor below open space', () => {
    const at = slices(0, 0, 40), states = new Uint32Array(256 * SLICE), set = (i: number, y: number, s: number): void => { states[i * SLICE + 40 - y] = s; };
    expect([...at.slice(0, 6)]).toEqual([0, 40, 0, 0, 39, 0]);
    set(0, 40, 5); set(0, 39, 5); set(0, 35, 7); set(0, 34, 7); // roof, room, floor
    set(1, 33, 9); // open from the start
    for (let y = 40; y > 40 - SLICE; y--) set(2, y, 3); // rock all through
    const fl = floors(states, 40);
    expect([fl.states[0], fl.top[0], fl.states[1], fl.top[1], fl.states[2], fl.top[2], fl.states[3]]).toEqual([7, 36, 9, 34, 3, 41, 0]);
  });
  it('draws new ground first, the nearest before others, then what is old', () => {
    const q = new MapQueue(), g = ground(() => 1), all = new Map([['0,0', g], ['3,0', ground(() => 2)], ['9,9', g]]);
    expect(q.next(all, 0, 0, 5, 0, 1000)).toBe('0,0');
    q.done('0,0', all.get('0,0')!, 0);
    expect(q.next(all, 0, 0, 5, 10, 1000)).toBe('3,0');
    q.done('3,0', all.get('3,0')!, 10);
    expect(q.next(all, 0, 0, 5, 20, 1000)).toBe(null); // 9,9 is out of reach
    all.set('3,0', ground(() => 3));
    expect(q.next(all, 0, 0, 5, 20, 1000)).toBe('3,0'); // it was edited
    q.done('3,0', all.get('3,0')!, 20);
    expect(q.next(all, 0, 0, 5, 1015, 1000)).toBe('0,0');
  });
  it('forgets the columns that are gone', () => {
    const q = new MapQueue(), g = ground(() => 1);
    for (let x = 0; x < 10_000; x++) {
      const all = new Map(Array.from({ length: 5 }, (_, i) => [`${x + i},0`, g] as const)), key = q.next(all, x + 2, 0, 5, x, 1e9);
      if (key) q.done(key, g, x);
    }
    expect(q.size).toBeLessThanOrEqual(6);
  });
  it('gives a block the colour of its top with the biome\'s tint', () => {
    const f = world(), textures = f.data.textures.slice() as Array<{ name: string; size: number; at: number }>, pack = new Uint8Array(30 * 1364);
    // 16 pixels wide: a chain of 1364 bytes whose last four are the mean
    for (let i = 0; i < 30; i++) { textures[i] = { name: String(i), size: 16, at: i * 1364 }; pack.set([i * 8, 100, 200, 255], i * 1364 + 1360); }
    const book = new BlockBook({ family: 'modern', blocks: { ...f.data, textures }, pack: pack.buffer, biomes: [{ name: 'plains', temperature: 0.8, downfall: 0.4, water: 0x804020, grass: 0x80ff80 }], colormaps: new ArrayBuffer(0) }, f.table);
    const info = { biomes: [{ name: 'minecraft:plains' }] } as unknown as WorldInfo;
    expect(book.mapColor(f.id.stone, info, 0, 0, 0)).toBe(8 << 16 | 100 << 8 | 200);
    expect(book.mapColor(f.id.grass_block, info, 0, 0, 0)).toBe(book.mapColor(f.id.grass_block, info, 0, 5, 5));
    const wet = book.mapColor(f.id.water, info, 0, 0, 0); // texture 20 times the water's colour
    expect([wet >> 16, wet >> 8 & 255, wet & 255]).toEqual([Math.round(160 * 128 / 255), Math.round(100 * 64 / 255), Math.round(200 * 32 / 255)]);
    expect(book.mapColor(0, info, 0, 0, 0)).toBe(0);
  });
});

describe('marks of a recording', () => {
  const message = (f: (w: Writer) => void): Reader => { const w = new Writer(64); f(w); const b = w.done(); return new Reader(b, 0, b.length); };
  const json = (v: unknown): Reader => { const b = new TextEncoder().encode(JSON.stringify(v)); return new Reader(b, 0, b.length); };
  const health = (v: number): Reader => message(w => { w.f32(v).f32(20); });
  const hurt = (id: number): Reader => message(w => { w.u16(1).u32(id).u8(EVENT.HURT); });
  it('notes what happens while it plays, once', () => {
    const m = new Marks();
    m.see(S.STATE, json({ inGame: true }), 0, true); // how it was at the beginning
    m.see(S2.WORLD, json({ type: 'minecraft:overworld' }), 0, true);
    for (const at of [10_000, 10_500, 12_000]) m.see(S.EVENTS, hurt(SELF), at, false);
    m.see(S.EVENTS, hurt(7), 13_000, false); // somebody else
    m.see(S2.STATUS, health(0), 14_000, false);
    m.see(S2.STATUS, health(0), 14_100, false);
    m.see(S.VITALS, health(20), 15_000, false);
    m.see(S2.WORLD, json({ type: 'minecraft:the_nether' }), 20_000, false);
    m.see(S.STATE, json({ inGame: false }), 30_000, false);
    m.see(S.STATE, json({ inGame: true }), 40_000, false);
    expect(m.list.map(l => [l.at, l.kind])).toEqual([[10_000, 'hurt'], [14_000, 'death'], [20_000, 'world'], [30_000, 'leave'], [40_000, 'join']]);
    expect(m.list[2].text).toBe('Another dimension: the nether');
    m.see(S.EVENTS, hurt(SELF), 10_100, false); // the same moment played again
    expect(m.list).toHaveLength(5);
  });
  it('knows another world in old recordings too, once in new ones', () => {
    const run = (hello: object): Array<string | number> => {
      const m = new Marks(), nothing = (): Reader => message(() => undefined);
      m.see(S.HELLO, json(hello), 0, true);
      m.see(S.STATE, json({ inGame: true }), 0, true);
      m.see(S2.WORLD, json({ type: 'a' }), 0, true);
      m.see(S.RESET, nothing(), 0, true);
      m.see(S.RESET, nothing(), 9000, false);
      if ('protocol' in hello) m.see(S2.WORLD, json({ type: 'b' }), 9000, false);
      return m.list.flatMap(l => [l.at, l.text]);
    };
    expect(run({})).toEqual([9000, 'Another world']);
    expect(run({ protocol: 2 })).toEqual([9000, 'Another dimension: b']);
  });
  it('does not take what a jump sends for something that happened', () => {
    const m = new Marks();
    m.see(S2.WORLD, json({ type: 'a' }), 0, true);
    m.see(S2.WORLD, json({ type: 'b' }), 50_000, true);
    m.see(S2.STATUS, health(0), 50_000, true);
    expect(m.list).toEqual([]);
  });
  it('takes the server\'s list, and finds the way through it', () => {
    const m = new Marks();
    m.see(S.HELLO, json({ replay: { marks: [[9000, 'death'], [1000, 'join', 'Joined'], [5000, 'nonsense'], ['x', 'death'], null] } }), 0, true);
    expect(m.list).toEqual([{ at: 1000, kind: 'join', text: 'Joined' }, { at: 9000, kind: 'death', text: 'The bot died' }]);
    expect([m.next(0, false)?.at, m.next(1000, false)?.at, m.next(9000, false)?.at, m.next(9500, true)?.at, m.next(20_000, true)?.at]).toEqual([1000, 9000, undefined, 1000, 9000]);
  });
  it('knows where the recording is between the server\'s words, and when a jump is over', () => {
    let now = 0;
    const h = new Playhead(() => now);
    expect(h.jumped).toBe(true);
    h.update(0, 60_000, 2);
    now = 1000;
    expect([h.jumped, h.now]).toEqual([false, 2000]);
    h.jump(30_000);
    h.update(2100, 60_000, 2); // said before the server had the message
    expect(h.jumped).toBe(true);
    h.update(30_000, 60_000, 0);
    now = 5000;
    expect([h.jumped, h.now]).toEqual([false, 30_000]);
    h.update(59_900, 60_000, 16);
    now = 9000;
    expect(h.now).toBe(60_000);
  });
});

describe('a jump in a recording', () => {
  const HOUR = 3_600_000;
  let now = 0;
  /** A recording that plays at a place; `word`: what the server says so many ms later, and whether it still jumps. */
  const playing = (at: number, speed: number) => {
    const h = new Playhead(() => now), word = (cursor: number, after = 250): boolean => { now += after; h.update(cursor, HOUR, speed); return h.jumped; };
    word(at);
    return { h, word };
  };

  it('ends with the first word about the new place, however far on that is', () => {
    for (const late of [0, 450, 1000, 30_000]) for (const [from, to] of [[0, 600_000], [2_400_000, 600_000]]) {
      const { h, word } = playing(from, 8);
      h.jump(to);
      expect([word(from + 2000), h.place]).toEqual([true, to]); // said before the server had the wish
      expect([word(to + late), h.place]).toEqual([false, to + late]);
    }
  });

  it('may be a short one, forwards, back and to where it is', () => {
    for (const by of [50, 200, -50, -200]) {
      const { h, word } = playing(10_000, 0);
      h.jump(10_000 + by);
      expect([word(10_000), word(10_000 + by)]).toEqual([true, false]);
    }
    const { h, word } = playing(10_000, 0);
    h.jump(10_000);
    expect(word(10_000)).toBe(false);
  });

  it('is the last one when there are more', () => {
    for (const [a, b] of [[600_000, 1_200_000], [600_000, 700_000], [1_200_000, 600_000]]) for (const from of [0, 2_400_000]) {
      const { h, word } = playing(from, 16);
      h.jump(a); h.jump(b);
      expect([word(from + 500), word(a + 900), h.place]).toEqual([true, true, b]);
      expect(word(b + 900)).toBe(false);
    }
  });

  it('does not last for good when it went back a little and was past the old place at the first word', () => {
    const { h, word } = playing(100_000, 16);
    h.jump(99_000);
    let words = 0;
    while (words < 100 && word(101_000 + words * 4000)) words++;
    expect(words).toBeLessThan(45);
  });

  it('is asked of a new server, which begins somewhere else', () => {
    const { h, word } = playing(300_000, 1);
    h.jump(300_000, 600_000);
    expect([word(600_100), h.place]).toEqual([true, 300_000]);
    expect(word(300_050)).toBe(false);
  });
});

describe('places and plans', () => {
  it('places are kept for every bot and dimension', () => {
    const kept = new Map<string, string>(), store = { get: (k: string) => kept.get(k) ?? null, set: (k: string, v: string) => { kept.set(k, v); } }, p = new Places(store), v = { x: 1.23456, y: -60, z: 3, yaw: 0.5, pitch: -1 };
    p.set('a|overworld', 3, v);
    expect(new Places(store).get('a|overworld', 3)).toEqual({ ...v, x: 1.235 });
    expect([p.get('a|the_end', 3), p.get('b|overworld', 3), p.get('a|overworld', 4)]).toEqual([null, null, null]);
    for (let i = 0; i < 100; i++) p.set(`w${i}`, 1, v);
    expect(p.get('a|overworld', 3)).toBe(null);
    expect(p.get('w99', 1)).not.toBe(null);
    kept.set('viewer-places', '[');
    expect(p.get('w99', 1)).toBe(null);
  });
  it('plans are patched layer by layer, in world heights, and nonsense is left out', () => {
    const p = new Plans(), say = (v: unknown): void => { const b = new TextEncoder().encode(JSON.stringify(v)); p.handle(new Reader(b, 0, b.length)); }, set = new LineSet(), at = { x: 0, y: 0, z: 0 };
    say({ clear: true, layers: { path: { label: 'Way home', color: 0x00ff00, line: [0, -60, 0, 1, -60, 0, 2, -60, 0], done: 2 }, spots: { marks: [{ at: [5, -50, 5], text: 'Chest' }, { at: [1, 2] }], boxes: [0, 0, 0, 1, 1, 1] } } });
    expect(p.names).toEqual(['Way home', 'spots']);
    expect(p.lines(set, -64, at)).toEqual([{ x: 5, y: 16.2, z: 5, text: 'Chest', color: 0xb58cff }]);
    expect(linesOf(set)[0]).toEqual({ from: [0, 4.1, 0], to: [1, 4.1, 0], colors: [0x007f00, 0x007f00] });
    expect(set.count).toBe(2 + 12 + 1);
    say({ layers: { path: null, bad: { line: ['x', 1, 2], boxes: 'no', marks: 4 } } });
    expect(p.names).toEqual(['spots', 'bad']);
    p.lines(set, -64, at);
    expect(set.count).toBe(13);
    say({ clear: true });
    expect(p.names).toEqual([]);
    expect(DRAW).toBe(60);
  });
  it('plans that are too many, too deep, too far or too large do not stop the page', () => {
    const p = new Plans(), raw = (s: string): void => { const b = new TextEncoder().encode(s); p.handle(new Reader(b, 0, b.length)); }, set = new LineSet(), at = { x: 0, y: 0, z: 0 };
    const start = performance.now(), line = Array.from({ length: 4096 * 3 }, (_, i) => i % 100), boxes = Array.from({ length: 512 * 6 }, (_, i) => i % 100), marks = Array.from({ length: 1000 }, () => ({ at: [1, 2, 3], text: 'x'.repeat(5000) }));
    raw(JSON.stringify({ layers: Object.fromEntries(Array.from({ length: 1000 }, (_, i) => [`l${i}`, i < 40 ? { line, boxes } : { boxes: [0, 0, 0, 1, 1, 1] }])) }));
    expect(p.size).toBe(32);
    p.lines(set, 0, at);
    expect(set.count).toBeLessThanOrEqual(65_536);
    raw(JSON.stringify({ layers: { l3: { line: [1, 2, 3, 4, 5, 6] }, l99: { line } } })); // one it has changes, another is not taken
    expect([p.size, p.names.includes('l99')]).toEqual([32, false]);
    // no JSON, deep JSON, too much of it: as if nothing was said
    const { version } = p;
    raw('{'); raw(`${'['.repeat(3_000_000)}`); raw(`{"layers":{"l0":null},"x":"${'x'.repeat(9 << 20)}"}`);
    expect([p.size, p.version]).toEqual([32, version]);
    raw(`{"clear":true,"layers":{"deep":{"line":${'['.repeat(2000)}${']'.repeat(2000)},"label":{"a":1},"color":1e300,"done":"x"},"__proto__":{"label":"p","line":[0,0,0,1e300,0,0]},"far":{"boxes":[0,0,0,1e9,1,1],"marks":[{"at":[1e38,0,0],"text":"a"},{"at":[1,2,3],"text":{}},null,7]}}}`);
    expect(p.names).toEqual(['deep', 'p', 'far']);
    expect([p.lines(set, 0, at), set.count]).toEqual([[], 1]);
    raw(JSON.stringify({ clear: true, layers: { m: { marks } } }));
    const m = p.lines(set, 0, at);
    expect([m.length, m[0].text.length]).toEqual([256, 80]);
    for (const v of ['null', '7', '"x"', '{"layers":7}', '{"layers":{"m":7}}']) raw(v);
    expect(p.size).toBe(0);
    expect(performance.now() - start).toBeLessThan(3000);
  });
  it('files say when they were taken', () => { expect(fileName(new Date(2026, 0, 5, 7, 8, 9), 'png')).toBe('ghast-2026-01-05_07.08.09.png'); });
});
