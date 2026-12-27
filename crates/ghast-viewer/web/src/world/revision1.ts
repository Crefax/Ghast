/// <reference lib="dom" />
/**
 * Recordings of wire revision 1 in the terms of revision 2: their columns are 256 rows of 1.8.9 states with y counted
 * from the bottom row, so they are a world of that version (dataset.ts `REVISION_1`). Everything behind this file
 * knows one format only.
 */
import { decodeColumn, type Column } from '../shared/protocol.js';
import type { Tile, WorldInfo } from '../shared/protocol2.js';
import type { WorldMessage } from './link.js';
import type { ColumnData, SectionData } from './store.js';

/** The dyes by their 1.8 damage value. */
export const DYES = [
  'black', 'red', 'green', 'brown', 'blue', 'purple', 'cyan', 'light_gray', 'gray', 'pink', 'lime', 'yellow', 'light_blue', 'magenta', 'orange', 'white',
];
/** Skulls by their 1.8 type. */
export const HEADS = ['skeleton', 'wither_skeleton', 'zombie', 'player', 'creeper'] as const;

/** Banner patterns: the codes of 1.8 and the names of today. */
export const PATTERNS: ReadonlyArray<readonly [code: string, name: string]> = [
  ['bl', 'square_bottom_left'], ['br', 'square_bottom_right'], ['tl', 'square_top_left'], ['tr', 'square_top_right'], ['bs', 'stripe_bottom'],
  ['ts', 'stripe_top'], ['ls', 'stripe_left'], ['rs', 'stripe_right'], ['cs', 'stripe_center'], ['ms', 'stripe_middle'], ['drs', 'stripe_downright'],
  ['dls', 'stripe_downleft'], ['ss', 'small_stripes'], ['cr', 'cross'], ['sc', 'straight_cross'], ['bt', 'triangle_bottom'], ['tt', 'triangle_top'],
  ['bts', 'triangles_bottom'], ['tts', 'triangles_top'], ['ld', 'diagonal_left'], ['rd', 'diagonal_up_right'], ['lud', 'diagonal_up_left'],
  ['rud', 'diagonal_right'], ['mc', 'circle'], ['mr', 'rhombus'], ['vh', 'half_vertical'], ['hh', 'half_horizontal'], ['vhr', 'half_vertical_right'],
  ['hhb', 'half_horizontal_bottom'], ['bo', 'border'], ['cbo', 'curly_border'], ['gra', 'gradient'], ['gru', 'gradient_up'], ['bri', 'bricks'],
  ['cre', 'creeper'], ['sku', 'skull'], ['flo', 'flower'], ['moj', 'mojang'],
];
const NAMES = new Map(PATTERNS);

/** What the old server sends about blocks (session.ts, revision 1). */
export type OldMessage = { type: 'chunk'; cx: number; cz: number; deflated: boolean; body: ArrayBuffer } | { type: 'unload'; cx: number; cz: number } | { type: 'blocks'; list: number[] };

const info = (sky: boolean): WorldInfo => ({
  dimension: sky ? '0' : '-1', type: sky ? 'minecraft:overworld' : 'minecraft:the_nether', minY: 0, height: 256, hasSkyLight: sky, hasCeiling: !sky,
  ambientLight: 0, seaLevel: 63, biomes: [],
});

function sectionOf(states: Uint16Array): SectionData {
  const palette: number[] = [], index = new Map<number, number>(), cells = new Uint16Array(4096);
  for (let i = 0; i < 4096; i++) {
    let k = index.get(states[i]);
    if (k === undefined) { k = palette.push(states[i]) - 1; index.set(states[i], k); }
    cells[i] = k;
  }
  return palette.length === 1 ? { palette, cells: null } : { palette, cells: palette.length <= 256 ? Uint8Array.from(cells) : cells };
}

/** A column as the worker takes it. */
export function columnOf({ cx, cz, sections: from, biomes, signs, tiles: old }: Column): ColumnData {
  const sections: Array<SectionData | null> = new Array(16).fill(null);
  for (const s of from) sections[s.y] = sectionOf(s.states);
  const at = (t: { x: number; y: number; z: number }): { x: number; y: number; z: number } => ({ x: cx * 16 + t.x, y: t.y, z: cz * 16 + t.z });
  const tiles: Tile[] = signs.map(s => ({ ...at(s), data: { kind: 'sign', front: { lines: [s.lines[0] ?? '', s.lines[1] ?? '', s.lines[2] ?? '', s.lines[3] ?? ''] } } }));
  for (const t of old) {
    if (t.kind === 'pot') tiles.push({ ...at(t), data: { kind: 'pot', contents: t.contents } });
    else if (t.kind === 'skull') tiles.push({ ...at(t), data: { kind: 'head', type: HEADS[t.skull] ?? 'skeleton', rot: t.rot, ...(t.skin ? { skin: t.skin } : {}) } });
    else tiles.push({ ...at(t), data: { kind: 'banner', base: DYES[t.base & 15], patterns: t.patterns.flatMap(([code, dye]): Array<[string, string]> => { const n = NAMES.get(code); return n ? [[n, DYES[dye & 15]]] : []; }) } });
  }
  return { cx, cz, sections, biomes: { kind: 'column', ids: biomes }, tiles };
}

async function inflate(body: ArrayBuffer): Promise<Uint8Array> {
  return new Uint8Array(await new Response(new Blob([body]).stream().pipeThrough(new DecompressionStream('deflate-raw'))).arrayBuffer());
}

export class Revision1 {
  /** Columns are inflated side by side (each takes several turns of the page's queue), but handed on in the order they came. */
  private chain: Promise<void> = Promise.resolve();
  private world = 0;
  private begun = false;

  constructor(private readonly to: (m: WorldMessage) => void) {}

  reset(): void { this.world++; this.begun = false; }

  /** `view`: columns in view in each direction. */
  take(m: OldMessage, view: number): Promise<void> {
    const { world } = this, inflated = m.type === 'chunk' ? (m.deflated ? inflate(m.body) : Promise.resolve(new Uint8Array(m.body))) : null;
    inflated?.catch(() => { /* said below, when its turn comes */ });
    this.chain = this.chain.then(async () => {
      const body = await inflated;
      if (world !== this.world) return;
      if (m.type !== 'chunk') { this.to(m); return; }
      const column = decodeColumn(m.cx, m.cz, body!);
      // the first column says what kind of world it is
      if (!this.begun) { this.begun = true; this.to({ type: 'world', info: info(column.hasSky), view }); }
      this.to({ type: 'column', column: columnOf(column) });
    }).catch((e) => { console.error('column', e); });
    return this.chain;
  }
}
