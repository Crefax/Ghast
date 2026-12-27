/// <reference lib="dom" />
/** The whole page: what only matters to somebody who looks, and a world that is asked for again. */
import { afterAll, beforeAll, expect, it, vi } from 'vitest';
import { Effects } from '../src/render/particles/index.js';
import { S } from '../src/shared/protocol.js';
import { Socket, hello, inGame, last, message, missing, open, picture, pose, say, toWorker, world } from './page.js';

const breaks = vi.spyOn(Effects.prototype, 'broken').mockImplementation(() => undefined);

beforeAll(async () => {
  missing.add('blocks.json');
  await open();
});
afterAll(() => { vi.restoreAllMocks(); });

it('gets the world over a new connection when too much of it came before its data', async () => {
  const first = Socket.last;
  first.open();
  first.frame(hello(), inGame(), world());
  await vi.advanceTimersByTimeAsync(1000);
  const gone = message(S.UNLOAD, (w) => { w.i32(1).i32(1); });
  for (let i = 0; i < 10_001; i++) first.frame(gone);
  missing.clear();
  await vi.advanceTimersByTimeAsync(20_000);
  expect(last('init')).toBeDefined();
  expect(toWorker.filter(m => m.type === 'unload' || m.type === 'world')).toEqual([]);
  expect(Socket.last).not.toBe(first);
  Socket.last.open();
  Socket.last.frame(hello(), inGame(), world(), pose(0, 64, 0));
  expect(last('world')).toBeDefined();
});

it('shows no blocks that break while there are no pictures', () => {
  const block = { type: 'broken', list: [1, 64, 1, 1] };
  picture();
  say(block);
  expect(breaks).toHaveBeenCalledTimes(1);
  vi.advanceTimersByTime(3000);
  for (let i = 0; i < 100; i++) say(block);
  expect(breaks).toHaveBeenCalledTimes(1);
  Socket.last.frame(pose(0, 64, 0, 100));
  picture();
  say(block);
  expect(breaks).toHaveBeenCalledTimes(2);
});
