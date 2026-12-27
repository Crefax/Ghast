/**
 * Where the pictures of the particles are: those of the version in its one picture (`ParticlesFile`), and below them a
 * few places for items, whose crumbs are cut out of theirs. Those are filled when an item is first eaten or breaks.
 */
import type { ParticlesFile } from '../../shared/gui-data.js';

/** Texels a side of an item's picture here, and how many of them there is room for. */
export const CELL = 16, CELLS = 48;

/** A picture that is to go to the GPU: its corner, {@link CELL} texels a side. */
export interface Upload { x: number; y: number; px: Uint32Array }

export class Sprites {
  /** Texels of the whole. */
  readonly width: number; readonly height: number;
  /** Left, top, width, height of each picture as shares of the whole. */
  readonly rects: Float32Array;
  readonly uploads: Upload[] = [];
  private readonly lists = new Map<string, readonly number[]>();
  /** The number of the first place for items. */
  private readonly first: number;
  private readonly cells = new Map<string, number>();
  private next = 0;

  constructor(readonly file: ParticlesFile) {
    const names = Object.keys(file.sprites), numbers = new Map<string, readonly number[]>(), places: Array<[number, number, number, number]> = [];
    for (const name of names) {
      const [x, y, w, h, frames] = file.sprites[name], own: number[] = [];
      // (the pictures of an animated one lie below each other)
      for (const [frame] of frames ?? [[0]]) own.push(places.push([x, y + frame * h, w, h]) - 1);
      numbers.set(name, own);
    }
    for (const [type, list] of Object.entries(file.particles)) this.lists.set(type, list.flatMap((n) => numbers.get(n) ?? []));
    const row = Math.max(1, Math.floor(file.w / CELL));
    this.first = places.length;
    this.width = file.w; this.height = file.h + Math.ceil(CELLS / row) * CELL;
    for (let i = 0; i < CELLS; i++) places.push([i % row * CELL, file.h + Math.floor(i / row) * CELL, CELL, CELL]);
    this.rects = Float32Array.from(places.flatMap(([x, y, w, h]) => [x / this.width, y / this.height, w / this.width, h / this.height]));
  }

  /** The pictures of a type of particle in their order. */
  of(type: string): readonly number[] | undefined { return this.lists.get(type); }

  /** The number of an item's picture; `make`: its texels (as they lie in memory: red first), null while they are not there. */
  cell(key: string, make: () => { px: Uint32Array; w: number; h: number } | null): number | null {
    const known = this.cells.get(key);
    if (known !== undefined) return known;
    const t = make();
    if (!t) return null;
    const px = new Uint32Array(CELL * CELL), number = this.first + this.next;
    for (let y = 0; y < CELL; y++) for (let x = 0; x < CELL; x++) px[x + CELL * y] = t.px[Math.floor(x * t.w / CELL) + t.w * Math.floor(y * t.h / CELL)];
    // when all places are taken the oldest goes
    for (const [k, n] of this.cells) if (n === number) { this.cells.delete(k); break; }
    this.cells.set(key, number);
    const upload = this.kept[this.next] = { x: Math.round(this.rects[number * 4] * this.width), y: Math.round(this.rects[number * 4 + 1] * this.height), px };
    this.next = (this.next + 1) % CELLS;
    this.uploads.push(upload);
    return number;
  }
  private readonly kept: Upload[] = [];
  /** The picture is made anew: all items have to go there again. */
  again(): void { this.uploads.length = 0; for (const u of this.kept) this.uploads.push(u); }
}
