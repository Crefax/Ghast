/// <reference lib="dom" />
/** A page out of the browser's cache that finds a newer server before its first picture (app.ts, newbuild.ts). */
import { afterAll, beforeAll, expect, it, vi } from 'vitest';
import { Socket, hello, open, page, picture } from './page.js';

beforeAll(() => open('?mode=free&cam=1,70,2,0.5,0'));
afterAll(() => { vi.restoreAllMocks(); });

it('loads again with the camera where the person put it', () => {
  Socket.last.open();
  Socket.last.frame(hello({ build: 'b2' }));
  picture();
  expect(page.loads).toBe(1);
  expect(new URLSearchParams(page.url.slice(1)).get('cam')).toBe('1,70,2,0.5,0');
});
