/**
 * Wire revision 2 (shared/protocol2.ts) against the bytes the server's encoders wrote: the fixture and the values
 * expected here come from `tests/frames2.rs`.
 */
import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import { KIND, Reader, Writer, messages } from '../src/shared/protocol.js';
import {
  BIOME_VALUES, CHANNEL, S2, TABLES, cellAt, decodeBiomes, decodeColumn2, mergePatch, more, readBlast, readBlockEvents, readBlocks2, readCells,
  readChat, readCracks2, readEquip2, readLids, readMeta, readParticles2, readPatch, readSpawn2, readStatus, readTiles, readTitle,
  readWorldEvents, unpackCells, wantMessage,
  type Cells, type EntityMeta, type Inventory, type WindowState,
} from '../src/shared/protocol2.js';

const fixture = JSON.parse(readFileSync(new URL('../../tests/fixtures/frames2.json', import.meta.url), 'utf8')) as Record<string, string>;
const bytes = (name: string): Uint8Array => new Uint8Array(Buffer.from(fixture[name], 'hex'));

/** `values(n, kinds)` of the Rust test. */
const values = (n: number, kinds: number): number[] =>
  Array.from({ length: n }, (_, i) => ((i * 7 + Math.floor(i / 16)) % kinds) * 3 + 1);
const KINDS = [1, 2, 4, 11, 200, 300];
const all = (c: Cells, n: number): number[] => Array.from(unpackCells(c, n));

describe('revision 2: columns', () => {
  it('reads every palette width at full height, below zero too', () => {
    const c = decodeColumn2(-2, 3, bytes('columnFlat'));
    expect([c.cx, c.cz, c.minSection, c.sections.length]).toEqual([-2, 3, -4, 7]);
    expect(c.sections.map((s) => s.bits)).toEqual([0, 1, 2, 4, 8, 16, 4]);
    KINDS.forEach((k, i) => {
      const want = values(4096, k), cells = c.sections[i];
      expect(all(cells, 4096)).toEqual(want);
      for (const at of [0, 1, 7, 8, 255, 2049, 4095]) expect(cellAt(cells, at)).toBe(want[at]);
    });
    // an index past the palette is its first entry
    expect(all(c.sections[6], 4096).slice(0, 8)).toEqual([9, 9, 8, 7, 9, 9, 9, 9]);
    expect(cellAt(c.sections[6], 5)).toBe(9);
  });

  it('reads tiles at world positions', () => {
    const { tiles } = decodeColumn2(-2, 3, bytes('columnFlat'));
    expect(tiles).toEqual([
      { x: -32, y: -64, z: 63, data: { kind: 'bed', color: 'red' } },
      { x: -17, y: 319, z: 48, data: { kind: 'sign', front: { lines: ['', '§lÜ', { text: 'x' }, ''] } } },
    ]);
  });

  it('reads the three biome layouts, and none', () => {
    const flat = decodeColumn2(0, 0, bytes('columnFlat')).biomes;
    expect([flat.mode, flat.cells.length]).toEqual(['flat', 1]);
    expect(all(flat.cells[0], 256)).toEqual(values(256, 5));
    for (const [name, mode, kinds] of [['columnCells', 'cells', 3], ['columnBlocks', 'blocks', 2]] as const) {
      const b = decodeColumn2(0, 0, bytes(name)).biomes;
      expect([b.mode, b.cells.length]).toEqual([mode, 7]);
      b.cells.forEach((c, i) => expect(all(c, BIOME_VALUES[mode])).toEqual(values(BIOME_VALUES[mode], (kinds + i) % 7 + 1)));
    }
    expect(decodeColumn2(0, 0, bytes('columnNoBiomes')).biomes).toEqual({ mode: 'none', cells: [] });
    // the same without the column
    expect(decodeBiomes(bytes('biomes'))).toEqual(decodeColumn2(0, 0, bytes('columnCells')).biomes);
  });

  it('throws on a body cut short', () => {
    const body = bytes('columnCells');
    for (let cut = 0; cut < body.length; cut += 997) expect(() => decodeColumn2(0, 0, body.slice(0, cut))).toThrow();
  });

  it('refuses a width that does not exist', () => {
    const w = new Writer();
    w.u8(3).u16(1).u16(0);
    expect(() => readCells(new Reader(w.done()), 4096)).toThrow(/3 bits/);
  });
});

describe('revision 2: entities and panels', () => {
  it('reads an entity: spawn, metadata by name, equipment', () => {
    const got = [...messages(bytes('entities'))];
    expect(got.map(([type]) => type)).toEqual([S2.SPAWN2, S2.META, S2.META, S2.EQUIP2, S2.STATUS]);
    const [spawn, a, b, equip, status] = got.map(([, r]) => r);
    expect(readSpawn2(spawn)).toEqual({
      id: 7, kind: KIND.MOB, type: 'minecraft:drowned', uuid: '01234567-89ab-cdef-0011-223344556677',
      x: 1.5, y: -60.25, z: -1e6, yaw: 0.5, pitch: -0.25, headYaw: 3, width: 0.5, height: 1.75, data: -2,
    });
    let meta: EntityMeta | null = {};
    for (const r of [a, b]) {
      const { id, patch } = readMeta(r);
      expect(id).toBe(7);
      meta = mergePatch(meta, patch, TABLES[S2.META]);
    }
    expect(meta).toEqual({ health: 9.5, pose: 'swimming' });
    expect(readEquip2(equip)).toEqual({ id: 7, equipment: { off: { id: 'minecraft:shield' } } });
    expect(readStatus(status)).toEqual({
      health: 19.5, maxHealth: 40, absorption: 4, food: 17, saturation: 0.5, xpLevel: 70_000, xpProgress: 0.75, armour: 20,
      air: -7, maxAir: 300, frozen: 141, gameMode: 2, hardcore: true, vehicleHealth: 15, vehicleMaxHealth: 30, jump: -1,
    });
    expect(status.pos).toBe(status.end);
  });

  it('folds patches into a state', () => {
    let bag: Inventory | null = null;
    let window: WindowState | null = null;
    const windows: Array<WindowState | null> = [];
    for (const [type, r] of messages(bytes('panels'))) {
      if (type === S2.INVENTORY2) bag = mergePatch(bag, readPatch(r), TABLES[type]);
      else if (type === S2.WINDOW) windows.push(window = mergePatch(window, readPatch(r), TABLES[type]));
      else if (type === S2.TITLE) expect(readTitle(r)).toEqual({ title: '§lHi', at: 5, fadeIn: 10, stay: 70, fadeOut: 20 });
      else expect(readChat(r)).toEqual({ clear: true, lines: [{ text: { text: 'a' }, at: 4 }] });
    }
    // an entry is replaced whole (the sword lost its name), one that is null is gone
    expect(bag).toEqual({ held: 4, slots: { 36: { id: 'minecraft:diamond_sword', damage: 3 } } });
    expect(windows).toEqual([{ id: 3, kind: 'minecraft:furnace', size: 3, props: { 0: 5 } }, null]);
  });

  it('a patch with `clear` starts over', () => {
    const old = { held: 1, slots: { 1: { id: 'a' } } };
    expect(mergePatch<Inventory>(old, { clear: true, held: 2 }, ['slots'])).toEqual({ held: 2 });
  });
});

describe('revision 2: changes', () => {
  const got = [...messages(bytes('changes'))];

  it('comes in the order the page applies it', () => {
    expect(got.map(([type]) => type)).toEqual([S2.BLOCKEVENT, S2.BLOCKS2, S2.TILES, S2.CRACKS2, S2.CRACKS2, S2.LIDS, S2.COLUMNS_DONE]);
  });

  it('reads each of them', () => {
    const [events, blocks, tiles, cracks, none, lids, done] = got.map(([, r]) => r);
    expect(readBlockEvents(events)).toEqual([{ x: -1, y: -60, z: 7, a: 0, b: 5 }, { x: 8, y: 319, z: 9, a: 1, b: 255 }]);
    const plain = readBlocks2(blocks).map((s) => ({ ...s, at: Array.from(s.at), states: Array.from(s.states) }));
    expect(plain).toEqual([
      // (-1, -64, 17) and (-16, -49, 16); then (100000, 319, -100000)
      { cx: -1, sy: -4, cz: 1, at: [15 + 16, 15 * 256], states: [7, 6] },
      { cx: 6250, sy: 19, cz: -6250, at: [15 * 256], states: [0xffff] },
    ]);
    expect(readTiles(tiles)).toEqual([
      { x: -1, y: -64, z: 17, data: null },
      { x: 2, y: 100, z: 3, data: { kind: 'beacon', levels: 2 } },
    ]);
    expect(readCracks2(cracks)).toEqual([{ x: -5, y: -1, z: 5, stage: 0 }, { x: 6, y: 200, z: -7, stage: 9 }]);
    expect(readCracks2(none)).toEqual([]);
    expect(readLids(lids)).toEqual([{ x: 1, y: -2, z: 3, viewers: 2 }]);
    expect(done.u16()).toBe(225);
  });
});

/** "Later additions" of docs/protocol.md. */
describe('revision 2: messages of a later release', () => {
  const READ: Record<number, (r: Reader) => unknown> = {
    [S2.BLOCKEVENT]: readBlockEvents, [S2.BLOCKS2]: readBlocks2, [S2.TILES]: readTiles, [S2.CRACKS2]: readCracks2, [S2.LIDS]: readLids,
    [S2.COLUMNS_DONE]: (r) => r.u16(), [S2.SPAWN2]: readSpawn2, [S2.STATUS]: readStatus, [S2.WORLDEVENT]: readWorldEvents,
    [S2.BLAST]: readBlast, [S2.PARTICLES2]: readParticles2,
  };
  /** The binary messages of a frame, each with `extra` bytes at its end. */
  const longer = (frame: Uint8Array, extra: number): Uint8Array => {
    const w = new Writer();
    for (const [type, r] of messages(frame)) {
      if (!READ[type]) continue;
      const at = w.begin(type);
      w.bytes(r.rest()); w.bytes(new Uint8Array(extra).fill(0xab)); w.end(at);
    }
    return w.done();
  };

  it('reads what it knows of one that got longer, and nothing past one that did not', () => {
    let seen = 0;
    for (const name of ['changes', 'entities', 'effects']) {
      const now = [...messages(longer(bytes(name), 0))], later = [...messages(longer(bytes(name), 9))];
      expect(later.map(([type]) => type)).toEqual(now.map(([type]) => type));
      now.forEach(([type, r], i) => {
        const known = READ[type](r);
        expect(r.pos, `${type}`).toBe(r.end);
        // a field of later is absent, also with another message behind this one
        expect(more(r, 1), `${type}`).toBe(false);
        const long = later[i][1];
        expect(READ[type](long), `${type}`).toEqual(known);
        expect([more(long, 9), more(long, 10)], `${type}`).toEqual([true, false]);
        seen++;
      });
    }
    expect(seen).toBe(7 + 2 + 3);
  });

  it('reads a column whose body got longer', () => {
    for (const name of ['columnFlat', 'columnCells', 'columnBlocks', 'columnNoBiomes']) {
      const body = bytes(name), long = new Uint8Array(body.length + 9).fill(0xab);
      long.set(body);
      expect(decodeColumn2(1, 2, long)).toEqual(decodeColumn2(1, 2, body));
    }
  });

  it('keeps its state right when json has fields it does not know', () => {
    const later = { held: 2, slots: { 5: { id: 'minecraft:stone', shine: 3 } }, later: { a: null } };
    const bag = mergePatch<Inventory>({ held: 1, slots: {} }, later, TABLES[S2.INVENTORY2]);
    expect([bag?.held, bag?.slots?.[5]?.id]).toEqual([2, 'minecraft:stone']);
  });
});

describe('revision 2: effects', () => {
  it('reads world events, an explosion, particles', () => {
    const got = [...messages(bytes('effects'))];
    expect(got.map(([type]) => type)).toEqual([S2.WORLDEVENT, S2.BLAST, S2.PARTICLES2]);
    const [events, blast, particles] = got.map(([, r]) => r);
    expect(readWorldEvents(events)).toEqual([{ x: -1, y: -64, z: 7, event: 2001, data: 17 }, { x: 5, y: 319, z: -9, event: 1505, data: -1 }]);
    const { offsets, ...rest } = readBlast(blast);
    expect(rest).toEqual({ x: 1.5, y: -60.25, z: 8, radius: 3, blocks: 300, particle: 'explosion_emitter' });
    expect(Array.from(offsets)).toEqual([-1, 0, 1, 127, -128, 5]);
    expect(readParticles2(particles)).toEqual([
      { name: 'flame', x: 0.5, y: 70, z: -0.5, spread: [0.25, 0.5, 0.25], speed: [0.125, 0.125, 0.125], count: 9, even: 0, data: {} },
      { name: 'dust', x: -1e6, y: 70, z: 3.5, spread: [1, 0, 0], speed: [1, 2, 3], count: 0, even: 2, data: { color: 0xff8000, scale: 2 } },
    ]);
    for (const [, r] of got) expect(r.pos).toBe(r.end);
  });

  it('says what the page wants', () => {
    expect(Array.from(wantMessage(CHANNEL.HUD | CHANNEL.FX))).toEqual([4, 5, 0, 0, 0]);
  });
});
