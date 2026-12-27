/**
 * What the page and the world worker say to each other. Every message of the worker carries the `epoch` the page
 * gave the world it is about: what is still under way when a new world begins has an old one, and is dropped.
 */
import type { Biome, BlocksFile, Family } from '../shared/data.js';
import type { SectionChange, Tile, TileData } from '../shared/protocol2.js';
import type { BoxMessage } from './box.js';
import type { ColumnData } from './store.js';

export interface Options {
  /** Smooth light and ambient occlusion (default on). */
  smooth?: boolean;
  /** See-through leaves (default on); off: solid ones that hide the leaves behind them. */
  fancyLeaves?: boolean;
  /** Blocks to each side whose biomes are mixed into a colour, 0..7 (default 2; the versions before 1.13 have 1). */
  blend?: number;
}

/** Page → worker. */
export type ToWorker =
  /** First of all, and again when the session's version changes. `states`: the state table's file; `layers`: GPU layer by texture. */
  | { type: 'init'; id: string; family: Family; blocks: BlocksFile; states: ArrayBuffer; biomes: Biome[]; colormaps: ArrayBuffer; layers?: Uint16Array; options?: Options }
  | { type: 'options'; options: Options }
  /** A new world (join, respawn into another dimension): everything before is forgotten. */
  | {
    type: 'world'; epoch: number; minY: number; height: number; sky: boolean; view: number;
    /** The dimension's faces are shaded as in the Nether (from 1.16 on). */
    nether?: boolean;
    /** `WorldInfo.zoomSeed`; `zoomFlat` in the overworld of 1.16.5. */
    zoomSeed?: string; zoomFlat?: boolean;
    /** `WorldInfo.biomes`: the registry behind the numeric ids. */
    biomes?: Array<{ name: string; data?: Record<string, unknown> } | null>;
  }
  /** The same world from nothing. */
  | { type: 'reset'; epoch: number }
  /** COLUMN and BIOMES as they came. */
  | { type: 'chunk' | 'biomes'; cx: number; cz: number; deflated: boolean; body: ArrayBuffer | Uint8Array }
  /** A column that is decoded already. */
  | { type: 'column'; column: ColumnData }
  | { type: 'unload'; cx: number; cz: number }
  /** BLOCKS2, or a flat list of x, y, z, state. */
  | { type: 'changes'; changes: SectionChange[] }
  | { type: 'blocks'; list: ArrayLike<number> }
  | { type: 'tiles'; list: Array<{ x: number; y: number; z: number; data: TileData | null }> }
  /** COLUMNS_DONE: the columns at the rim may be drawn now. */
  | { type: 'done' }
  /** Where the picture is taken from, whenever it enters another block. `box`: the middle of the box (box.ts), when that is not the camera. */
  | { type: 'camera'; x: number; y: number; z: number; box?: [x: number, y: number, z: number] }
  /**
   * How much each section is wanted (0 not, 1 reachable, 2 in view), by `((cx - this.cx) + width * (cz - this.cz)) * rows + sy`.
   * Before the first one everything is meshed.
   */
  | { type: 'want'; cx: number; cz: number; width: number; data: Uint8Array }
  /**
   * Sections (cx, sy, cz in turn, `sy` from the bottom of the world) whose meshes the page has thrown away. They come
   * again when a `want` names them, at once if the last one does; until then nothing is said of them.
   */
  | { type: 'forget'; list: Int32Array }
  /** The buffer of a `meshes` message, once it is uploaded. */
  | { type: 'recycle'; words: ArrayBuffer }
  /** Whether the page needs the box around the camera (box.ts). */
  | { type: 'box'; on: boolean }
  /** Light and state of blocks: x, y, z in turn. */
  | { type: 'ask'; id: number; at: Int32Array };

/** Worker → page. */
export type FromWorker = { epoch: number } & (
  | { type: 'ready' }
  /** The answer to `world` and `reset`: nothing of the old world comes after it. */
  | { type: 'reset' }
  /** Per row which sides of the section see each other (connectivity.ts) and whether it has anything to draw. After a column came, and when an edit changed it. */
  | { type: 'links'; cx: number; cz: number; links: Uint16Array; drawn: Uint8Array }
  /** Meshes (schedule.ts: `Head`), replacing the ones before; a section without quads has none any more. Give `words` back. */
  | { type: 'meshes'; words: ArrayBuffer; heads: Int32Array; count: number }
  /** New orders of blended quads: cx, sy, cz, version, n, then n quad numbers, over and over. */
  | { type: 'orders'; list: Int32Array }
  | { type: 'drop'; cx: number; cz: number }
  /** All block entities of a column with their block's state; a column that comes without any says nothing. */
  | { type: 'tiles'; cx: number; cz: number; tiles: Array<Tile & { state: number }> }
  /** World y of the first cell above everything that stops rain, and the biome there, by x | z << 4. */
  | { type: 'heights'; cx: number; cz: number; top: Int16Array; biomes: Uint16Array }
  | BoxMessage
  /** Blocks that turned to air: x, y, z and the state before, in turn. */
  | { type: 'broken'; list: number[] }
  /** To `ask`: light as sky << 4 | block, and the server's states (0 where nothing is loaded). */
  | { type: 'answer'; id: number; light: Uint8Array; states: Uint32Array }
  | { type: 'stats'; columns: number; meshed: number; meshMs: number }
  | { type: 'error'; message: string }
);
