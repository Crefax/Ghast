import fs from 'node:fs';
import { describe, expect, it } from 'vitest';
import { decodeColumn2 } from '../../src/shared/protocol2.js';
import { columnData } from '../../src/world/columns.js';
import { Store, type SectionData } from '../../src/world/store.js';
import { store, world } from './fixture.js';

/** Columns as the server's encoder wrote them, and `values(n, kinds)` that it put in. */
const frames: Record<string, string> = JSON.parse(fs.readFileSync(new URL('../../../tests/fixtures/frames2.json', import.meta.url), 'utf8'));
const bytes = (name: string): Uint8Array => new Uint8Array(Buffer.from(frames[name], 'hex'));
const value = (i: number, kinds: number): number => (i * 7 + Math.floor(i / 16)) % kinds * 3 + 1;
const stateOf = (s: SectionData | null, i: number): number => (s ? s.palette[s.cells ? s.cells[i] : 0] : 0);

describe('columns of the server', () => {
  it('keep every state, whatever the width they come in', () => {
    const c = columnData(decodeColumn2(-2, 3, bytes('columnFlat')), -64);
    expect([c.cx, c.cz, c.sections.length, c.tiles!.length]).toEqual([-2, 3, 7, 2]);
    [1, 2, 4, 11, 200, 300].forEach((kinds, sy) => {
      for (let i = 0; i < 4096; i++) if (stateOf(c.sections[sy], i) !== value(i, kinds)) throw new Error(`section ${sy}, cell ${i}`);
    });
    expect(c.sections[0]!.cells).toBeNull();
    expect(c.sections[4]!.cells).toBeInstanceOf(Uint8Array);
    // 300 states: too many for a byte
    expect(c.sections[5]!.cells).toBeInstanceOf(Uint16Array);
    // an index past the palette is its first entry
    expect(Array.from({ length: 8 }, (_, i) => stateOf(c.sections[6], i))).toEqual([9, 9, 8, 7, 9, 9, 9, 9]);
  });

  it('do not write into the message', () => {
    const body = bytes('columnFlat'), before = body.slice(), f = world(), s: Store = store(f, -64, 24);
    s.load(columnData(decodeColumn2(0, 0, body), -64));
    for (let sy = 0; sy < 7; sy++) for (let i = 0; i < 4096; i += 5) s.set(s.section(0, -64 + sy * 16, 0), i, 0);
    expect(body).toEqual(before);
  });

  it('fit a world whose bottom is elsewhere', () => {
    const d = decodeColumn2(0, 0, bytes('columnFlat')), low = columnData(d, -96), high = columnData(d, -32);
    expect(low.sections.slice(0, 2)).toEqual([null, null]);
    expect(stateOf(low.sections[4], 9)).toBe(value(9, 4));
    expect(stateOf(high.sections[0], 9)).toBe(value(9, 4));
  });

  it('bring their biomes in all three layouts', () => {
    const flat = columnData(decodeColumn2(0, 0, bytes('columnFlat')), -64).biomes;
    expect(flat.kind === 'column' && Array.from(flat.ids)).toEqual(Array.from({ length: 256 }, (_, i) => value(i, 5)));
    for (const [name, kinds, n] of [['columnCells', 3, 64], ['columnBlocks', 2, 4096]] as const) {
      const b = columnData(decodeColumn2(0, 0, bytes(name)), -64).biomes;
      if (b.kind !== 'cells') throw new Error(b.kind);
      expect(b.sections).toHaveLength(7);
      b.sections.forEach((ids, sy) => {
        const k = (kinds + sy) % 7 + 1;
        if (typeof ids === 'number') expect([k, ids]).toEqual([1, 1]);
        else expect(Array.from(ids)).toEqual(Array.from({ length: n }, (_, i) => value(i, k)));
      });
    }
    expect(columnData(decodeColumn2(0, 0, bytes('columnNoBiomes')), -64).biomes).toEqual({ kind: 'cells', sections: [] });
  });
});
