/** The scoreboard on the right side of the screen. */
import type { Text } from '../../shared/protocol2.js';
import { PLAIN, type Run, type Style } from '../components.js';
import { Memo, type Box, type Panel, type View } from '../gui.js';
import type { Painter } from '../raster.js';
import { LINE, type Line } from '../text.js';
import { animatedKey } from './messages.js';

const RED: Style = { ...PLAIN, color: 0xff5555 };
export const YELLOW: Style = { ...PLAIN, color: 0xffff55 };

/** A score as it is shown: a bare number in the list's own colour, a text of the server's in its own. */
export function scoreRuns(v: Pick<View, 'fonts'>, score: Text | number | undefined, style: Style): Run[] {
  if (score === undefined) return [];
  return v.fonts.runs(typeof score === 'number' ? String(score) : score, typeof score === 'object' ? PLAIN : style, 256);
}

interface Board { title: Line | undefined; lines: Array<{ text: Line | undefined; score: Run[]; scoreWidth: number }>; width: number }

export class Sidebar implements Panel {
  readonly name = 'sidebar';
  private readonly board = new Memo<Board | null>();

  private get(v: View): Board | null {
    if (!v.switches.on('sidebar')) return null;
    return this.board.get(`${v.state.seen.scores},${v.fonts.version}`, () => {
      const s = v.state.scores?.sidebar;
      if (!s) return null;
      const title = v.fonts.single(s.title), gap = v.fonts.width(': ');
      let width = title?.width ?? 0;
      const lines = s.lines.slice(0, 15).map((l) => {
        const text = v.fonts.single(l.text), score = scoreRuns(v, l.score, RED), scoreWidth = v.fonts.width(score);
        width = Math.max(width, (text?.width ?? 0) + (scoreWidth > 0 ? gap + scoreWidth : 0));
        return { text, score, scoreWidth };
      });
      return { title, lines, width };
    });
  }

  box(v: View): Box | null {
    const b = this.get(v);
    if (!b) return null;
    const h = b.lines.length * LINE, bottom = Math.floor(v.h / 2) + Math.floor(h / 3), w = Math.min(v.w, b.width + 4);
    return { x: v.w - 1 - w, y: bottom - h - LINE - 1, w, h: h + LINE + 1 };
  }
  key(v: View): string {
    const b = this.get(v);
    return b ? `${v.state.seen.scores}${animatedKey([b.title, ...b.lines.map(l => l.text)].filter(l => l !== undefined), v)}` : '';
  }

  draw(p: Painter, v: View): void {
    const b = this.get(v)!, { x, y, w, h } = this.box(v)!, left = v.w - b.width - 3, right = x + w;
    // (30 and 40 % since the background's strength is an option, 0x50 and 0x60 before)
    const [body, head] = v.version < 14 ? [0x50000000, 0x60000000] : [0x4c000000, 0x66000000];
    p.fill(x, y, right, y + LINE, head);
    p.fill(x, y + LINE, right, y + h, body);
    if (b.title) v.fonts.draw(p, b.title.runs, left + Math.floor(b.width / 2) - Math.floor(b.title.width / 2), y + 1, { shadow: false });
    b.lines.forEach((l, i) => {
      const Y = y + LINE + 1 + i * LINE;
      if (l.text) v.fonts.draw(p, l.text.runs, left, Y, { shadow: false });
      v.fonts.draw(p, l.score, right - l.scoreWidth, Y, { shadow: false });
    });
  }
}
