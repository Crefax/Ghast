/** What every shader of the page must keep to. */
import { readFileSync, readdirSync } from 'node:fs';
import { expect, it } from 'vitest';

const SRC = new URL('../src/', import.meta.url);

it('has no flat varying: on Metal every draw call would get indices of its own (render/gl.ts, compile)', () => {
  const files = readdirSync(SRC, { recursive: true, encoding: 'utf8' }).filter(f => f.endsWith('.ts'));
  expect(files.length).toBeGreaterThan(50);
  expect(files.filter(f => /^\s*(centroid\s+)?flat\s+(centroid\s+)?(in|out)\s/m.test(readFileSync(new URL(f.replaceAll('\\', '/'), SRC), 'utf8')))).toEqual([]);
});
