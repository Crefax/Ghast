/** What the cards say of the bot's surroundings (ui/botinfo.ts). */
import { describe, expect, it, vi } from 'vitest';
import type { WorldInfo } from '../../src/shared/protocol2.js';
import { BotInfoSource, type Scenery } from '../../src/ui/botinfo.js';

const world = { type: 'minecraft:overworld', biomes: [null, { name: 'minecraft:plains' }] } as unknown as WorldInfo;
function scenery(more: Partial<Scenery['link']> = {}, hit: ReturnType<Scenery['box']['cast']> = { x: 1, y: 63, z: -4, side: 1, t: 2 }) {
  const ask = vi.fn(async () => ({ states: [12] }));
  const scene: Scenery = {
    blocks: { blocks: [{ name: 'air', first: 0, count: 10 }, { name: 'stone', first: 10, count: 5 }] } as unknown as Scenery['blocks'],
    box: { lightAt: () => 0xf3, cast: vi.fn(() => hit) }, link: { info: world, heights: { get: k => (k === '0,-1' ? { biomes: new Uint8Array(256).fill(1) } : undefined) }, ask, ...more },
  };
  return { scene, ask };
}
const feet = { x: 1.5, y: 64, z: -2.5, yaw: 0, pitch: 0 }, eye = { ...feet, y: 65.62 };

describe('the bot\'s surroundings', () => {
  it('place, light, and the block it looks at, named once the worker has answered', async () => {
    const { scene, ask } = scenery(), s = new BotInfoSource(scene);
    // the page's y begins at the world's -64 here
    expect(s.get(feet, eye, -64, 0, 0)).toEqual({ x: 1.5, y: 0, z: -2.5, yaw: 180, pitch: -0, dimension: 'minecraft:overworld', biome: 'minecraft:plains', light: 0xf3, target: { x: 1, y: -1, z: -4, block: undefined } });
    await Promise.resolve();
    expect(s.get(feet, eye, -64, 0, 50).target?.block).toBe('stone');
    expect(ask).toHaveBeenCalledTimes(1);
    expect(ask).toHaveBeenCalledWith(Int32Array.of(1, 63, -4));
    // the block there may have changed
    s.get(feet, eye, -64, 0, 1200);
    expect(ask).toHaveBeenCalledTimes(2);
  });

  it('reaches further in creative mode', () => {
    const { scene } = scenery(), s = new BotInfoSource(scene);
    s.get(feet, eye, 0, 0, 0);
    s.get(feet, eye, 0, 1, 0);
    expect(vi.mocked(scene.box.cast).mock.calls.map(c => c[6])).toEqual([4.5, 5]);
  });

  it('says less where less is known', () => {
    expect(new BotInfoSource(scenery({ info: null }).scene).get(feet, eye, 0, 0, 0)).toEqual({ x: 1.5, y: 64, z: -2.5, yaw: 180, pitch: -0 });
    const s = new BotInfoSource(scenery({ heights: { get: () => undefined } }, null).scene).get(feet, eye, 0, 0, 0);
    expect([s.biome, s.target, s.dimension]).toEqual([undefined, undefined, 'minecraft:overworld']);
  });
});
