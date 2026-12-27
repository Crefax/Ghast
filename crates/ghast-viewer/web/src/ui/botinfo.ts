/** Where the cards (panels/cards.ts) have it from: the bot's pose, and the blocks around it out of the world engine. */
import { forward } from '../math.js';
import type { BlocksFile } from '../shared/data.js';
import type { WorldInfo } from '../shared/protocol2.js';
import type { Hit } from '../world/box.js';
import { gameAngles, type BotInfo } from './panels/cards.js';
import { GAME_MODE } from './state.js';

/** The world engine as far as it is needed here (render/scene.ts); its y is the page's. */
export interface Scenery {
  readonly blocks: Pick<BlocksFile, 'blocks'> | null;
  readonly box: {
    lightAt(x: number, y: number, z: number): number;
    cast(ox: number, oy: number, oz: number, dx: number, dy: number, dz: number, reach: number): Hit | null;
  };
  readonly link: {
    readonly info: WorldInfo | null;
    readonly heights: { get(column: string): { biomes: ArrayLike<number> } | undefined };
    ask(at: Int32Array): Promise<{ states: ArrayLike<number> } | null>;
  };
}

interface Place { x: number; y: number; z: number; yaw: number; pitch: number }

export class BotInfoSource {
  /** The target block asked for last, and its name once it is known. */
  private asked = '';
  private name: string | undefined;
  private at = 0;

  constructor(private readonly scene: Scenery) {}

  /**
   * `pose`: at its feet; `eye`: where it looks from. Both in page coordinates, `below` is the world y of page y 0. `now`:
   * page time, ms.
   */
  get(pose: Place, eye: Place, below: number, gameMode: number, now: number): BotInfo {
    const { scene } = this, out: BotInfo = { x: pose.x, y: pose.y + below, z: pose.z, ...gameAngles(eye.yaw, eye.pitch) };
    const world = scene.link.info;
    if (!world) return out;
    const x = Math.floor(pose.x), z = Math.floor(pose.z);
    out.dimension = world.type;
    const biome = scene.link.heights.get(`${x >> 4},${z >> 4}`)?.biomes[(x & 15) + 16 * (z & 15)];
    if (biome !== undefined) out.biome = world.biomes[biome]?.name;
    out.light = scene.box.lightAt(pose.x, pose.y + 0.1, pose.z);
    const hit = scene.box.cast(eye.x, eye.y, eye.z, ...forward(eye.yaw, eye.pitch), gameMode === GAME_MODE.CREATIVE ? 5 : 4.5);
    if (hit) out.target = { x: hit.x, y: hit.y + below, z: hit.z, block: this.block(hit, now) };
    return out;
  }

  /** The name of the block at a place. The worker is asked when it is another place, and again after a second: it can change. */
  private block({ x, y, z }: Hit, now: number): string | undefined {
    const key = `${x},${y},${z}`;
    if (key !== this.asked) this.name = undefined;
    if (key !== this.asked || now - this.at > 1000) {
      this.asked = key;
      this.at = now;
      void this.scene.link.ask(Int32Array.of(x, y, z)).then((a) => {
        const state = a?.states[0];
        if (this.asked === key && state) this.name = this.scene.blocks?.blocks.find(b => state >= b.first && state < b.first + b.count)?.name;
      });
    }
    return this.name;
  }
}
