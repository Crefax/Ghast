/** Blocks that are models, as they come and go (fixtures.ts). */
import { describe, expect, it } from 'vitest';
import { Fixtures } from '../../src/render/entity/fixtures.js';
import type { WorldInfo } from '../../src/shared/protocol2.js';

const none = undefined as never, BELL = 1;

describe('living blocks', () => {
  it('a bell that is struck rings, and one whose column went leaves nothing behind', () => {
    const entityBlocks = new Map<string, Uint32Array>(), site = { info: { minY: -64, height: 384 } as WorldInfo, entityBlocks, tiles: new Map(), tilesVersion: 0, ask: () => Promise.resolve(null) };
    const f = new Fixtures(none, { info: () => ({ entity: 'bell' }) } as never, none, () => null, none, none, none, site, 26, none, () => []);
    // (too far away to be drawn)
    const look = (): void => f.draw({ x: 0, y: 0, z: 0, yaw: 0, pitch: 0 }, 0, new Float32Array(24), () => true);
    /** Everything it has by a key. */
    const held = (): number => Object.values(f).reduce((n: number, v) => n + (v instanceof Map ? v.size : 0), 0);
    let ringing: { at: number } | null = null;
    for (let cx = 100; cx < 150; cx++) {
      const x = cx * 16 + 3, y = -64 + 2 * 16 + 5, z = 7;
      entityBlocks.set(`${cx},2,0`, Uint32Array.of(5 << 8 | 7 << 4 | 3, BELL));
      look();
      f.event(x, y, z, 1, 2);
      ringing = (f as unknown as { sections: Map<string, { blocks: Array<{ life: { at: number } }> }> }).sections.get(`${cx},2,0`)!.blocks[0].life;
      expect(ringing.at).toBe(0);
      entityBlocks.clear();
      look();
    }
    expect(held()).toBe(0);
  });
});
