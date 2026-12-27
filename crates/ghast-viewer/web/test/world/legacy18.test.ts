import { describe, expect, it } from 'vitest';
import { PAD_CELLS, padIndex, STEP } from '../../src/world/geometry.js';
import { Legacy18, potContents } from '../../src/world/legacy18.js';
import { AIR, States } from '../../src/world/states.js';
import { factsOf, lines } from './golden.js';

/** Against what the real clients of both versions draw, block by block. */
for (const version of ['1.8.9', '1.12.2']) {
  const keys = lines(version, 'block_keys'), dump = lines(version, 'render_facts');
  describe.runIf(keys && dump)(`blocks and their neighbours in ${version}`, () => {
    // a visual per key: its number + 2
    const { data, table } = factsOf(dump!), names: string[] = [], legacy = (data.legacy = { files: {}, states: {} } as NonNullable<typeof data.legacy>);
    for (const l of keys!) {
      if (l.type === 'key') { names[l.id] = `${l.file} ${l.variant}`; (legacy.files[l.file] ??= {})[l.variant] = l.id + 2; }
      if (l.type === 'block') l.keys.forEach((k: number, meta: number) => {
        if (k < 0) return;
        table.visual[l.id * 16 + meta] = k + 2;
        legacy.states[l.id * 16 + meta] = names[k].split(' ') as [string, string];
      });
    }
    const states = new States(data, table, version, 'legacy'), look = new Legacy18(states, version === '1.12.2');
    const pad = new Uint16Array(PAD_CELLS), at = padIndex(8, 8, 8);
    const key = (native: number): string => {
      const s = states.id(native);
      return names[states.visual[states.kind[s] & 8 ? look.look(pad, at, s) : s] - 2];
    };

    it('asks about the neighbours of the same blocks', () => {
      const asks = (l: any): boolean => l.name !== 'flower_pot' && l.name !== 'bed';
      for (const l of keys!) if (l.type === 'block' && asks(l)) {
        const first = l.id * 16;
        expect([l.name, states.neighbours![first] === 1]).toEqual([l.name, l.asks]);
      }
    });

    it('sees what a single neighbour changes, and nothing else', () => {
      // what each block shows with one neighbour at one place; everything not listed changes nothing
      const listed = new Map<string, Map<number, number>>();
      for (const l of keys!) if (l.type === 'single') {
        const k = `${l.state} ${l.at}`;
        if (!listed.has(k)) listed.set(k, new Map());
        for (const [a, b] of l.neighbours) for (let n = a; n <= b; n++) listed.get(k)!.set(n, l.key);
      }
      const bare = new Map<number, number>();
      for (const l of keys!) if (l.type === 'block') l.keys.forEach((k: number, m: number) => { if (k >= 0) bare.set(l.id * 16 + m, k); });
      const wrong: string[] = [];
      for (const [k, map] of listed) {
        const [state, place] = k.split(' '), [x, y, z] = place.split(',').map(Number), i = padIndex(8 + x, 8 + y, 8 + z);
        for (const n of bare.keys()) {
          pad[i] = states.id(n);
          const got = key(+state), want = names[map.get(n) ?? bare.get(+state)!];
          if (got !== want) wrong.push(`${names[bare.get(+state)!]} beside ${names[bare.get(n)!]} (${n}) at ${place}: ${got} instead of ${want}`);
        }
        pad[i] = AIR;
      }
      expect(wrong.slice(0, 20)).toEqual([]);
    });

    it('sees whole surroundings, and hides the faces the game hides', () => {
      const wrong: string[] = [];
      let n = 0;
      for (const l of keys!) if (l.type === 'sample') {
        l.around.forEach((s: number, j: number) => { pad[padIndex(7 + j % 3, 7 + Math.floor(j / 9), 7 + Math.floor(j / 3) % 3)] = states.id(s); });
        const got = key(l.state);
        if (got !== names[l.key]) wrong.push(`${l.state} in ${l.around}: ${got} instead of ${names[l.key]}`);
        // where a block has no face on its side the client never asks, and the dump's answer means nothing (doors, wires)
        if (!/_door /.test(names[l.key])) for (let d = 0; d < 6; d++) {
          const s = states.id(l.state), hidden = states.hides(s, pad[at + STEP[d]], d);
          if ((hidden || states.sideSets[states.own[s] + d]) && hidden === (l.drawn >> d & 1) > 0) wrong.push(`side ${d} of ${got} against ${states.native[pad[at + STEP[d]]]}`);
        }
        n++;
      }
      pad.fill(AIR);
      expect(n).toBeGreaterThan(1000);
      expect(wrong.slice(0, 10)).toEqual([]);
    });

    it('knows what stands in a flower pot', () => {
      const pots = keys!.filter(l => l.type === 'flower_pot'), pot = states.id(140 << 4);
      expect(pots.length).toBeGreaterThan(50);
      for (const l of pots) expect([l.item, l.data, names[states.visual[look.pot(pot, potContents(l.item, l.data))] - 2]]).toEqual([l.item, l.data, names[l.key]]);
    });
  });
}
