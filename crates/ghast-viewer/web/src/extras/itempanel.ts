/// <reference lib="dom" />
/** What the bot gained and lost (itemlog.ts) as a small card in the page's corner: the last lines, or the totals. */
import type { Item } from '../shared/protocol2.js';
import { button, el } from '../ui/dom.js';
import { kindLabel, kindOf, type ItemText } from '../ui/itemname.js';
import { Painter, type Bitmap } from '../ui/raster.js';
import type { ItemLog } from './itemlog.js';

/** Rows shown at most; the list can be scrolled. */
const ROWS = 30;
/** The times in it go on so often, ms. */
const EVERY = 1000;
/** A rate per hour means nothing before so much was watched, ms. */
const ENOUGH = 60_000;
/** Pixels of an icon's canvas, for 16 on the page. */
const ICON = 32;

/** `12 s`, `3 min`, `1 h 20 min`. */
export function lasting(ms: number): string {
  const s = Math.max(0, Math.floor(ms / 1000)), min = Math.floor(s / 60), h = Math.floor(min / 60);
  return s < 60 ? `${s} s` : min < 60 ? `${min} min` : min % 60 ? `${h} h ${min % 60} min` : `${h} h`;
}
const signed = (n: number): string => `${n > 0 ? '+' : '-'}${Math.abs(n).toLocaleString('en-US')}`;
/** So many in an hour, of `n` in `ms`. */
export function hourly(n: number, ms: number): string { const r = (n * 3_600_000) / ms; return `${(r < 10 ? +r.toFixed(1) : Math.round(r)).toLocaleString('en-US')}/h`; }

interface Row { box: HTMLElement; icon: HTMLCanvasElement; name: HTMLElement; more: HTMLElement; plus: HTMLElement; minus: HTMLElement; drawn: string }
/** What a row says. */
interface Said { it: Item | null; name: string; more: string; plus: string; minus: string }

const say = (e: HTMLElement, text: string): void => { if (e.textContent !== text) e.textContent = text; };

export class ItemPanel {
  readonly box = el('div', { className: 'side-items' });
  private readonly list = el('div', { className: 'items-list' });
  private readonly note = el('div', { className: 'items-note' });
  private readonly rows: Row[] = [];
  private readonly latest: HTMLButtonElement;
  private readonly totals: HTMLButtonElement;
  private readonly fresh: HTMLButtonElement;
  private all = false;
  private key = '';
  private at = -Infinity;

  /** `text`: what names and icons are made with; `now`: the clock of the log; `unknown`: why there is nothing to count, or ''. */
  constructor(private readonly log: ItemLog, private readonly text: () => ItemText, private readonly now: () => number, private readonly unknown: () => string) {
    const head = el('div', { className: 'side-row' });
    this.latest = button('Latest','What the bot gained and lost, the newest first', () => this.show(false));
    this.totals = button('Totals', 'All of it since this was switched on, and how much that is in an hour', () => this.show(true));
    this.fresh = button('Start again', 'The totals begin at nothing', () => { log.again(this.now()); this.key = ''; this.fresh.blur(); });
    head.append(this.latest, this.totals, this.fresh);
    this.box.append(head, this.list, this.note);
    this.show(false);
  }

  private show(all: boolean): void {
    this.all = all;
    this.key = '';
    for (const [b, on] of [[this.latest, !all], [this.totals, all]] as const) { b.classList.toggle('on', on); b.setAttribute('aria-pressed', String(on)); b.blur(); }
    this.fresh.hidden = !all;
  }

  /** Once per picture, `at` ms of the page; does something when there is news, and once a second for the times. */
  update(at: number): void {
    const { log } = this, text = this.text(), key = `${log.version},${text.fonts.version},${text.icons.version}`;
    if (key === this.key && at - this.at < EVERY) return;
    this.key = key; this.at = at;
    const now = this.now(), unknown = this.unknown(), said = unknown ? [] : this.all ? this.sums(text, now) : this.lines(text, now);
    said.forEach((s, i) => this.row(i, s, text));
    for (let i = said.length; i < this.rows.length; i++) this.rows[i].box.hidden = true;
    this.list.hidden = !said.length;
    const note = unknown || (this.all ? `Watched for ${lasting(log.watched(now))}` : said.length ? '' : 'Nothing yet');
    say(this.note, note);
    this.note.hidden = !note;
  }

  private lines(text: ItemText, now: number): Said[] {
    return this.log.lines.slice(0, ROWS).map(({ it, n, kinds, at, box }) => {
      const ago = now - at < 2000 ? 'now' : `${lasting(now - at)} ago`, title = box && (text.fonts.runs(box.title, undefined, 64).map(r => r.text).join('').trim() || 'the container');
      return {
        it, name: it ? kindLabel(text, it) : 'Lost at death', more: `${ago}${it ? '' : ` · ${kinds} ${kinds === 1 ? 'kind' : 'kinds'} of item`}${title ? ` · ${n > 0 ? 'from' : 'to'} ${title}` : ''}`,
        plus: n > 0 ? signed(n) : '', minus: n < 0 ? signed(n) : '',
      };
    });
  }

  private sums(text: ItemText, now: number): Said[] {
    const ms = this.log.watched(now), rate = ms >= ENOUGH;
    return [...this.log.totals.values()].sort((a, b) => b.gained + b.lost - a.gained - a.lost).slice(0, ROWS).map(({ it, gained, lost }) => ({
      it, name: kindLabel(text, it), plus: gained ? signed(gained) : '', minus: lost ? signed(-lost) : '',
      more: !rate ? '' : [gained && `${hourly(gained, ms)} in`, lost && `${hourly(lost, ms)} out`].filter(Boolean).join(', '),
    }));
  }

  private row(i: number, s: Said, text: ItemText): void {
    let r = this.rows[i];
    if (!r) {
      r = this.rows[i] = { box: el('div', { className: 'items-row' }), icon: el('canvas', { width: ICON, height: ICON }), name: el('span'), more: el('small'), plus: el('b', { className: 'plus' }), minus: el('b', { className: 'minus' }), drawn: '' };
      const what = el('div'), much = el('div');
      what.append(r.name, r.more); much.append(r.plus, r.minus);
      r.box.append(r.icon, what, much);
      this.list.append(r.box);
    }
    say(r.name, s.name); say(r.more, s.more); say(r.plus, s.plus); say(r.minus, s.minus);
    if (r.box.hidden) r.box.hidden = false;
    const drawn = s.it ? `${kindOf(s.it)},${text.icons.version}` : '';
    if (drawn === r.drawn) return;
    r.drawn = drawn;
    const ink = r.icon.getContext('2d')!, image = new ImageData(ICON, ICON);
    if (s.it) text.icons.draw(new Painter(image as unknown as Bitmap, ICON / 16), s.it, 0, 0, 16, 16, 0);
    ink.putImageData(image, 0, 0);
  }
}
