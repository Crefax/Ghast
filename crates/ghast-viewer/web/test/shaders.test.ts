/** What every shader of the page, and all that draws with one, must keep to. */
import { readFileSync, readdirSync } from 'node:fs';
import { expect, it } from 'vitest';

const SRC = new URL('../src/', import.meta.url);
const files = readdirSync(SRC, { recursive: true, encoding: 'utf8' }).filter(f => f.endsWith('.ts'));
/** The files that have it. */
const having = (what: RegExp): string[] => files.filter(f => what.test(readFileSync(new URL(f.replaceAll('\\', '/'), SRC), 'utf8')));

it('has no flat varying: on Metal every draw call would get indices of its own (render/gl.ts, compile)', () => {
  expect(files.length).toBeGreaterThan(50);
  expect(having(/^\s*(centroid\s+)?flat\s+(centroid\s+)?(in|out)\s/m)).toEqual([]);
});

it('leaves the depth test as the sky sets it: clouds are drawn twice at the same depth, with LESS they have no colour', () => {
  expect(having(/depthFunc\(gl\.LEQUAL\)/)).toContain('render/sky.ts');
  expect(having(/depthFunc\(gl\.LESS\)/)).toEqual([]);
});
