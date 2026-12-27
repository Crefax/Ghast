/** COLUMN as it comes over the wire (shared/protocol2.ts) → what the store takes. */
import { unpackCells, type Biomes, type Cells, type Column2 } from '../shared/protocol2.js';
import type { ColumnData, SectionData } from './store.js';

/** `minY`: the bottom of the world the column belongs to. */
export function columnData(c: Column2, minY: number): ColumnData {
  const below = new Array<null>(Math.max(0, c.minSection - (minY >> 4))).fill(null), skip = Math.max(0, (minY >> 4) - c.minSection);
  return { cx: c.cx, cz: c.cz, sections: [...below, ...c.sections.slice(skip).map(sectionData)], biomes: biomeData(c.biomes), tiles: c.tiles };
}

export function biomeData(b: Biomes): ColumnData['biomes'] {
  if (b.mode === 'flat') return { kind: 'column', ids: unpackCells(b.cells[0], 256) };
  return { kind: 'cells', sections: b.cells.map(c => (c.bits === 0 ? c.palette[0] : unpackCells(c, b.mode === 'cells' ? 64 : 4096))) };
}

function sectionData(c: Cells): SectionData {
  const { bits, palette, data } = c;
  if (bits === 0) return { palette, cells: null };
  if (bits === 16) return withPalette(unpackCells(c, 4096));
  const cells = new Uint8Array(4096), mask = (1 << bits) - 1, last = palette.length;
  for (let i = 0; i < 4096; i++) {
    const at = i * bits, p = data[at >> 3] >> (at & 7) & mask;
    cells[i] = p < last ? p : 0;
  }
  return { palette, cells };
}

/** Plain states → palette and indices. */
function withPalette(states: Uint16Array): SectionData {
  const palette: number[] = [], index = new Map<number, number>(), cells = new Uint16Array(4096);
  for (let i = 0; i < 4096; i++) {
    let k = index.get(states[i]);
    if (k === undefined) { k = palette.push(states[i]) - 1; index.set(states[i], k); }
    cells[i] = k;
  }
  return { palette, cells: palette.length <= 256 ? Uint8Array.from(cells) : cells };
}
