/** What stops the camera behind the bot (world/box.ts): shapes of its own, not those the crosshair meets. */
import { describe, expect, it } from 'vitest';
import type { StateTable } from '../../src/shared/data.js';
import { BoxFacts, fillBox, WorldBox } from '../../src/world/box.js';
import { States } from '../../src/world/states.js';
import { Store } from '../../src/world/store.js';
import { build, column, OPAQUE } from './fixture.js';

const f = build([], [], {
  air: {},
  stone: OPAQUE,
  glass: { outline: 1, camera: 0 },
  soul_sand: { outline: 2, camera: 1 },
  // a post, for the camera half a block higher
  wall: { outline: 4, camera: 5 },
  bamboo: { outline: 4, offset: [0.25, 0] },
});
f.data.shapes.push([7, 0, 7, 9, 24, 9]);
const { stone, glass, soul_sand, wall, bamboo } = f.id;

/** The box around a few blocks, by "x,y,z". */
function box(blocks: Record<string, number>, table: StateTable = f.table, id = '26.4.1'): WorldBox {
  const states = new States(f.data, table, id, id === '26.4.1' ? 'modern' : 'legacy'), store = new Store(states), out = new WorldBox(f.data.shapes);
  store.configure({ minY: 0, rows: 2, sky: true }, 2);
  store.load(column(0, 0, 0, 2, (x, y, z) => blocks[`${x},${y},${z}`] ?? 0));
  out.set(fillBox(store, new BoxFacts(states), 8, 8, 8));
  return out;
}

describe('the camera behind the bot', () => {
  it('looks through glass, which the crosshair does not', () => {
    const b = box({ '10,8,8': glass, '12,8,8': stone });
    expect(b.cast(8.5, 8.5, 8.5, 1, 0, 0, 6)).toMatchObject({ x: 10, t: 1.5 });
    expect(b.cast(8.5, 8.5, 8.5, 1, 0, 0, 6, true)).toMatchObject({ x: 12, t: 3.5 });
    expect(b.cast(8.5, 8.5, 8.5, 1, 0, 0, 3, true)).toBeNull();
  });

  it('stops at another shape than the outline where the block has one', () => {
    const b = box({ '10,8,8': soul_sand, '8,8,11': wall });
    expect(b.cast(8.5, 8.75, 8.5, 1, 0, 0, 3)).toBeNull();
    expect(b.cast(8.5, 8.75, 8.5, 1, 0, 0, 3, true)).toMatchObject({ x: 10, t: 1.5 });
    // down through the cell above the wall into its own: it was met above already
    const hit = b.cast(8.5, 9.6, 9.5, 0, -0.25, 1, 4, true)!;
    expect(hit).toMatchObject({ x: 8, y: 8, z: 11, side: 2 });
    expect(hit.t).toBeCloseTo(1.9375);
    expect(b.cast(8.5, 9.6, 9.5, 0, -0.25, 1, 4)).toBeNull();
  });

  it('meets a block that stands off its place where it stands', () => {
    const b = box({ '10,8,8': bamboo }), [x0, , z0] = b.outlineOf(10, 8, 8)[0];
    expect([x0, z0]).not.toEqual([7 / 16, 7 / 16]);
    for (const camera of [false, true]) expect(b.cast(8.5, 8.2, 8 + z0 + 1 / 16, 1, 0, 0, 4, camera)!.t).toBeCloseTo(1.5 + x0);
  });

  it('passes what is gone on the page already', () => {
    const b = box({ '10,8,8': stone });
    b.clear(10, 8, 8);
    expect(b.cast(8.5, 8.5, 8.5, 1, 0, 0, 6, true)).toBeNull();
  });

  it('stops at the outline with files that say nothing of it', () => {
    const { camera: _, ...old } = f.table;
    expect(box({ '10,8,8': glass }, old).cast(8.5, 8.5, 8.5, 1, 0, 0, 6, true)).toMatchObject({ x: 10 });
  });
});
