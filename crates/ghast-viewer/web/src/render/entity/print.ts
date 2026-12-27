/**
 * Things that stay as they are (a shut chest, a sign's board) are worked out once: a `Print` takes what is drawn on it
 * and puts it on the batch again in every picture, moved to where it stands against the camera.
 */
import { WHITE, type Batch, type Look, type Mesh } from './batch.js';
import { M34, type Mat34, type Rig } from './rig.js';
import type { Tex } from './sheets.js';

/** What models, blocks and items are drawn on: the batch, or a print. */
export type Canvas = Pick<Batch, 'block' | 'sky' | 'tint' | 'overlay' | 'glint' | 'shiftU' | 'shiftV' | 'stretch' | 'plain' | 'pose' | 'at' | 'put' | 'putBlocks' | 'matrixOf'>;

interface Mark { mesh: Mesh; base: number; tex: Tex | null; sheet: number; draw: Look; order: number; tint: number; overlay: number; glint: number; block: number; stretch: number }

export class Print implements Canvas {
  /** Light the thing gives itself. */
  block = 0; sky = 0;
  tint = WHITE; overlay = 0; glint = 0; shiftU = 0; shiftV = 0; stretch = 1;
  private matrices = new Float32Array(M34 * 8);
  private parts = 0;
  private readonly marks: Mark[] = [];
  /** Something on it was still loading, or not the last word. */
  unfinished = false;

  plain(): void { this.tint = WHITE; this.overlay = 0; this.glint = 0; this.shiftU = this.shiftV = 0; this.stretch = 1; }

  private room(n: number): number {
    const at = this.parts;
    this.parts += n;
    if (this.parts * M34 > this.matrices.length) { const old = this.matrices; this.matrices = new Float32Array(this.parts * M34 * 2); this.matrices.set(old); }
    return at;
  }
  pose(rig: Rig, world: Mat34): number { const at = this.room(rig.joints.length); rig.matrices(world, this.matrices, at * M34); return at; }
  at(m: Mat34): number { const at = this.room(1); this.matrices.set(m, at * M34); return at; }
  matrixOf(base: number, part: number): Mat34 { return this.matrices.subarray((base + part) * M34, (base + part + 1) * M34); }

  private mark(mesh: Mesh, base: number, tex: Tex | null, sheet: number, draw: Look, order: number): void {
    const { tint, overlay, glint, block, stretch } = this;
    this.marks.push({ mesh, base, tex, sheet, draw, order, tint, overlay, glint, block, stretch });
  }
  put(mesh: Mesh, base: number, tex: Tex, draw: Look, order = 0): void { this.mark(mesh, base, tex, 0, draw, order); if (!tex.ready) this.unfinished = true; }
  putBlocks(mesh: Mesh, base: number, sheet: number, draw: Look, order = 0): void { this.mark(mesh, base, null, sheet, draw, order); }

  /** False when it has to be made again: a picture came late, or was thrown out. */
  get good(): boolean { return !this.unfinished && this.marks.every((m) => m.tex === null || m.tex.ready); }

  /** Draws it moved by x, y, z in this light. */
  replay(batch: Batch, x: number, y: number, z: number, block: number, sky: number): void {
    const { marks, parts, matrices } = this;
    if (!marks.length) return;
    const base = batch.room(parts), out = batch.matrices;
    for (let i = 0, o = base * M34; i < parts * M34; i += 4, o += 4) {
      out[o] = matrices[i]; out[o + 1] = matrices[i + 1]; out[o + 2] = matrices[i + 2];
      out[o + 3] = matrices[i + 3] + (i % M34 === 0 ? x : i % M34 === 4 ? y : z);
    }
    batch.sky = sky; batch.far = x * x + y * y + z * z; batch.shiftU = batch.shiftV = 0;
    for (const m of marks) {
      batch.block = Math.max(block, m.block); batch.tint = m.tint; batch.overlay = m.overlay; batch.glint = m.glint; batch.stretch = m.stretch;
      if (m.tex) batch.put(m.mesh, base + m.base, m.tex, m.draw, m.order); else batch.putBlocks(m.mesh, base + m.base, m.sheet, m.draw, m.order);
    }
    batch.plain();
  }
}
