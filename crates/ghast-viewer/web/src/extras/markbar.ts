/// <reference lib="dom" />
/** The marks of a recording (marks.ts) on its time bar, and the keys that go from one to the next or from tick to tick. */
import { button, el } from '../ui/dom.js';
import type { Key } from '../ui/keys.js';
import { span, type ReplayUi } from '../ui/replay.js';
import type { Marks } from './marks.js';

/** A client tick, ms. */
const TICK = 50;
/** One wants to see how it came to it, ms. */
const BEFORE = 1200;

export class MarkBar {
  private readonly track = el('div', { className: 'rec-track' });
  private readonly marks = el('div', { className: 'rec-marks' });
  private readonly buttons: HTMLElement[];
  private seen = '';

  constructor(private readonly replay: ReplayUi, private readonly list: Marks, private readonly say: (text: string) => void) {
    const { slider } = replay;
    slider?.replaceWith(this.track);
    if (slider) this.track.append(slider);
    this.track.append(this.marks);
    this.buttons = [button('◂', 'The mark before (Shift N)', () => this.go(true)), button('▸', 'The next mark (N)', () => this.go(false))];
    this.track.after(...this.buttons);
  }

  readonly keys: Key[] = [
    { code: 'KeyN', shift: false, name: 'N', does: 'In a recording: the next mark', press: () => this.go(false) },
    { code: 'KeyN', shift: true, name: 'Shift N', does: 'In a recording: the mark before', press: () => this.go(true) },
    { code: '.', name: '.', does: 'In a recording: one tick on, and pause', press: () => this.step(1) },
    { code: ',', name: ',', does: 'In a recording: one tick back, and pause (the world loads again)', press: () => this.step(-1) },
    { code: 'KeyK', name: 'K', does: 'In a recording: play and pause', press: () => this.replay.toggle() },
  ];

  private go(back: boolean): void {
    const { head } = this.replay, m = this.list.next(head.now, back);
    if (!m) { this.say(back ? 'No mark before this' : 'No mark after this that the page knows of'); return; }
    // (the text of a mark says where it is: the picture begins a moment before)
    this.replay.control(Number.NaN, Math.max(0, m.at - BEFORE));
    this.say(`${m.text}, ${span(m.at)}`);
  }

  private step(ticks: number): void {
    const { head } = this.replay;
    this.replay.control(0, Math.max(0, Math.min(head.duration, head.now + ticks * TICK)));
  }

  /** Once per picture; does something when there is a new mark. */
  update(): void {
    const { duration } = this.replay.head, key = `${this.list.version},${duration}`;
    if (key === this.seen || !duration) return;
    this.seen = key;
    this.marks.replaceChildren(...this.list.list.map((m) => {
      const b = button('', `${m.text}, ${span(m.at)}`, () => { this.replay.control(Number.NaN, Math.max(0, m.at - BEFORE)); b.blur(); });
      b.className = `mark ${m.kind}`;
      b.tabIndex = -1;
      b.setAttribute('aria-label', b.title);
      // as the slider's thumb, whose middle stays half its width away from the ends
      b.style.left = `calc(8px + (100% - 16px) * ${(m.at / duration).toFixed(5)})`;
      return b;
    }));
  }

  dispose(): void {
    const { slider } = this.replay;
    for (const b of this.buttons) b.remove();
    if (slider) this.track.replaceWith(slider); else this.track.remove();
  }
}
