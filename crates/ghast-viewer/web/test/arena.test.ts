/** The arenas (render/arena.ts) against a GL whose buffers are plain bytes, and the free list alone. */
import { describe, expect, it } from 'vitest';
import { Arena, Slots } from '../src/render/arena.js';
import { sectionInRegion } from '../src/world/vertex.js';
import { random } from './world/fixture.js';

/** Buffers and their bindings as WebGL2 has them; what is not needed does nothing. */
class FakeGl {
  readonly ARRAY_BUFFER = 1; readonly ELEMENT_ARRAY_BUFFER = 2; readonly COPY_READ_BUFFER = 3; readonly COPY_WRITE_BUFFER = 6; readonly STATIC_DRAW = 4; readonly STREAM_DRAW = 7; readonly UNSIGNED_INT = 5;
  private readonly bound = new Map<number, { bytes: Uint8Array } | null>();
  readonly live = new Set<object>();
  createBuffer(): object { const b = { bytes: new Uint8Array(0) }; this.live.add(b); return b; }
  deleteBuffer(b: object): void { this.live.delete(b); }
  bindBuffer(target: number, b: { bytes: Uint8Array } | null): void { this.bound.set(target, b); }
  bufferData(target: number, data: number | Uint32Array, _usage?: number, from = 0, n = 0): void {
    this.bound.get(target)!.bytes = typeof data === 'number' ? new Uint8Array(data) : new Uint8Array(data.slice(from, n ? from + n : undefined).buffer);
  }
  /** (A driver may copy all of a buffer that is in use for it: gl.ts, Upload.) */
  bufferSubData(): void { throw new Error('bufferSubData into a buffer the GPU may be drawing from'); }
  copyBufferSubData(from: number, to: number, at: number, dst: number, n: number): void {
    if (at + n > this.bound.get(from)!.bytes.length || dst + n > this.bound.get(to)!.bytes.length) throw new Error('beyond the end of the buffer');
    this.bound.get(to)!.bytes.set(this.bound.get(from)!.bytes.subarray(at, at + n), dst);
  }
  createVertexArray(): object { const v = {}; this.live.add(v); return v; }
  deleteVertexArray(v: object): void { this.live.delete(v); }
  bindVertexArray(): void {} enableVertexAttribArray(): void {} vertexAttribIPointer(): void {}
}

/** Numbers from 0 up to 1. */
const fractions = (seed: number): (() => number) => { const r = random(seed); return () => r(1 << 30) / (1 << 30); };
const wordsOf =(b: unknown): Uint32Array => { const { bytes } = b as { bytes: Uint8Array }; return new Uint32Array(bytes.buffer, bytes.byteOffset, bytes.length >> 2); };

describe('slots', () => {
  it('never gives the same unit twice and gets every gap back', () => {
    const next = fractions(5), slots = new Slots(), taken: Array<{ at: number; n: number }> = [], used = new Uint8Array(8192);
    slots.resize(1000);
    for (let i = 0; i < 20000; i++) {
      if (next() < 0.55) {
        const n = 1 + Math.floor(next() * 60);
        let at = slots.take(n);
        if (at < 0 && slots.capacity < 4000) { slots.resize(slots.capacity + 200); at = slots.take(n); }
        if (at < 0) continue;
        if (at + n > slots.capacity || used.subarray(at, at + n).includes(1)) throw new Error(`${at}..${at + n} is in use or beyond the end`);
        used.fill(1, at, at + n);
        taken.push({ at, n });
      } else if (taken.length) {
        const [{ at, n }] = taken.splice(Math.floor(next() * taken.length), 1);
        used.fill(0, at, at + n);
        slots.give(at, n);
      }
      if (i % 500 === 0) {
        expect(slots.used).toBe(used.reduce((a, b) => a + b, 0));
        expect(slots.end).toBe(used.lastIndexOf(1) + 1);
        slots.resize(slots.end);
      }
    }
    for (const { at, n } of taken) slots.give(at, n);
    expect([slots.used, slots.end]).toEqual([0, 0]);
    expect(slots.take(slots.capacity)).toBe(slots.capacity ? 0 : -1); // one gap again
  });

  it('does not cut off what is in use', () => {
    const slots = new Slots();
    slots.resize(10);
    slots.take(6);
    expect(() => slots.resize(5)).toThrow();
  });
});

describe('arena', () => {
  it('holds every mesh as it came, through growth, replacement, unloads and packing', () => {
    const next = fractions(9), gl = new FakeGl(), arena = new Arena(gl as unknown as WebGL2RenderingContext);
    const have = new Map<string, { words: Uint32Array; solid: number; cutout: number; order: number[]; version: number }>();
    const some = (n: number): number => (next() < 0.3 ? 0 : Math.floor(next() * n));
    for (let i = 0; i < 1500; i++) {
      const cx = Math.floor(next() * 12) - 6, cz = Math.floor(next() * 12) - 6, sy = Math.floor(next() * 9), key = `${cx},${sy},${cz}`, what = next();
      if (what < 0.7) {
        const solid = some(300), cutout = some(200), blended = some(50), quads = solid + cutout + blended, at = Math.floor(next() * 40);
        const order = Array.from({ length: blended }, (_, q) => q).sort(() => next() - 0.5), sorted = next() < 0.7;
        const words = Uint32Array.from({ length: at + quads * 16 + blended }, () => next() * 0xffffffff);
        words.set(order, at + quads * 16);
        arena.put(cx, sy, cz, i, words, at, solid, cutout, blended, sorted ? at + quads * 16 : -1);
        if (quads) have.set(key, { words: words.slice(at, at + quads * 16), solid, cutout, order: sorted ? order : order.map((_, q) => q), version: i }); else have.delete(key);
      } else if (what < 0.8) {
        const h = have.get(key);
        if (!h) continue;
        const list = Int32Array.from([7, ...h.order].reverse());
        arena.reorder(cx, sy, cz, h.version + 1, list, 0, h.order.length); // for another mesh: not ours
        arena.reorder(cx, sy, cz, h.version, list, 0, h.order.length);
        h.order.reverse();
      } else if (what < 0.84) {
        arena.drop(cx, cz);
        for (let y = 0; y < 9; y++) have.delete(`${cx},${y},${cz}`);
      } else if (what < 0.9) arena.pack();
      else { arena.remove(cx, sy, cz); have.delete(key); }
    }
    const loose = arena.bytes, all: string[] = [];
    while (arena.pack()) { /* until nothing is left to give back */ }
    expect(arena.count).toBe(have.size);
    arena.each((_m, cx, sy, cz) => { all.push(`${cx},${sy},${cz}`); });
    expect(all.sort()).toEqual([...have.keys()].sort());
    expect(arena.bytes).toBeLessThan(loose);
    for (const [key, h] of have) {
      const [cx, sy, cz] = key.split(',').map(Number), region = arena.region(cx >> 3, sy >> 2, cz >> 3)!, mesh = arena.mesh(cx, sy, cz)!;
      expect(region.meshes[sectionInRegion(cx, sy, cz)]).toBe(mesh);
      expect([mesh.solid, mesh.cutout, mesh.blended]).toEqual([h.solid, h.cutout, h.order.length]);
      const vertices = wordsOf(region.vertices.buffer), quads = h.words.length / 16;
      // (megabytes in all: compared as bytes, `toEqual` takes seconds)
      const same = (a: Uint32Array, b: Uint32Array): boolean => Buffer.compare(new Uint8Array(a.buffer, a.byteOffset, a.byteLength), new Uint8Array(b.buffer, b.byteOffset, b.byteLength)) === 0;
      expect(same(vertices.subarray(mesh.at * 16, (mesh.at + quads) * 16), h.words)).toBe(true);
      const index = wordsOf(region.order.buffer), first = mesh.at + h.solid + h.cutout;
      const want = Uint32Array.from(h.order.flatMap((q) => { const v = (first + q) * 4; return [v, v + 1, v + 2, v, v + 2, v + 3]; }));
      expect(same(index.subarray(mesh.order * 6, mesh.order * 6 + want.length), want)).toBe(true);
    }
    const quads = [...have.values()].reduce((n, h) => n + h.words.length / 16, 0);
    expect(arena.used).toBe(quads * 64);
    for (const [key] of have) {
      const [cx, sy, cz] = key.split(',').map(Number), { capacity, used } = arena.region(cx >> 3, sy >> 2, cz >> 3)!.vertices.slots;
      expect(capacity - used).toBeLessThanOrEqual(Math.max(512, capacity / 8)); // hardly any spare room is left
    }
    arena.dispose();
    expect(gl.live.size).toBe(0);
  });
});
