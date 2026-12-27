/** Real worlds for speed tests: recordings of both wire revisions. None is in the repository. */
import fs from 'node:fs';
import zlib from 'node:zlib';
import { decodeColumn, Reader, S } from '../../src/shared/protocol.js';
import { decodeColumn2, readWorld, S2, type WorldInfo } from '../../src/shared/protocol2.js';
import { columnData } from '../../src/world/columns.js';
import type { ColumnData, SectionData } from '../../src/world/store.js';

/** The messages of a recording: type and body. */
function* messagesOf(file: string): Generator<[type: number, body: Buffer]> {
  const buf = zlib.gunzipSync(fs.readFileSync(file), { finishFlush: zlib.constants.Z_SYNC_FLUSH });
  for (let p = 0; p + 8 <= buf.length;) {
    const end = p + 8 + buf.readUInt32LE(p + 4);
    if (end > buf.length) break;
    for (let q = p + 8; q + 5 <= end;) {
      const n = buf.readUInt32LE(q + 1);
      yield [buf[q], buf.subarray(q + 5, q + 5 + n)];
      q += 5 + n;
    }
    p = end;
  }
}

/** The first world of a recording: its columns (the first of each position) and the first position of the bot in it. */
export interface Recorded {
  /** The session's version, and what the server says of the world; not in wire revision 1, which has the blocks of 1.8.9. */
  id?: string;
  info?: WorldInfo;
  view: number;
  columns: ColumnData[];
  pose: [number, number, number];
}

export function columnsOf(file: string): Recorded {
  const columns = new Map<string, ColumnData>(), out: Recorded = { view: 8, columns: [], pose: [0, 64, 0] };
  let posed = false;
  for (const [type, d] of messagesOf(file)) {
    if (type === S.HELLO || type === S.STATE) {
      const h = JSON.parse(d.toString());
      out.view = h.viewDistance ?? out.view;
      if (h.game) out.id = h.game;
    }
    // (what follows is another world)
    if ((type === S.RESET || type === S2.WORLD) && columns.size) break;
    if (type === S2.WORLD) out.info = readWorld(new Reader(d));
    if (type === S.POSE && !posed) { posed = true; out.pose = [d.readDoubleLE(12), d.readDoubleLE(20), d.readDoubleLE(28)]; }
    if (type !== S.CHUNK && type !== S2.COLUMN) continue;
    const cx = d.readInt32LE(0), cz = d.readInt32LE(4), body = new Uint8Array(d[8] ? zlib.inflateRawSync(d.subarray(9)) : d.subarray(9));
    if (columns.has(`${cx},${cz}`)) continue;
    if (type === S2.COLUMN) { columns.set(`${cx},${cz}`, columnData(decodeColumn2(cx, cz, body), out.info!.minY)); continue; }
    const c = decodeColumn(cx, cz, body), sections: Array<SectionData | null> = new Array(16).fill(null);
    for (const s of c.sections) sections[s.y] = packed(s.states);
    columns.set(`${cx},${cz}`, { cx, cz, sections, biomes: { kind: 'column', ids: c.biomes } });
  }
  out.columns = [...columns.values()];
  // (revision 1 names the session's version too, but its blocks are not that version's)
  if (!out.info) delete out.id;
  return out;
}

function packed(states: Uint16Array): SectionData {
  const palette: number[] = [], index = new Map<number, number>(), cells = new Uint8Array(4096);
  for (let i = 0; i < 4096; i++) {
    let k = index.get(states[i]);
    if (k === undefined) { k = palette.push(states[i]) - 1; index.set(states[i], k); }
    cells[i] = k;
  }
  return palette.length === 1 ? { palette, cells: null } : { palette, cells };
}
