/** What a villager offers: from 1.14 on a list of buttons beside the slots, before one trade at a time. */
import type { Item, Offer, WindowState } from '../../shared/protocol2.js';
import type { View } from '../gui.js';
import type { Painter } from '../raster.js';

/** Rows of the list, and their height. */
export const OFFER_ROWS = 7;
const ROW = 20;
/** Where the list, or the one trade of the old versions, begins. */
const LIST = { x: 5, y: 18 }, OLD = { x: 36, y: 24 };

export function offersOf(win: WindowState | null): readonly Offer[] { return win?.offers ?? []; }

/** How far the list can be scrolled. */
export function lastOffer(offers: readonly Offer[], version: number): number { return Math.max(0, offers.length - (version < 14 ? 1 : OFFER_ROWS)); }

/** The items of the visible trades, from the window's corner. */
export function offerItems(offers: readonly Offer[], first: number, version: number): Array<{ x: number; y: number; it: Item }> {
  const out: Array<{ x: number; y: number; it: Item }> = [], old = version < 14;
  offers.slice(first, first + (old ? 1 : OFFER_ROWS)).forEach((o, i) => {
    const [y, buy, buy2, sell] = old ? [OLD.y, OLD.x, 62, 120] : [LIST.y + i * ROW + 1, LIST.x + 5, LIST.x + 35, LIST.x + 68];
    if (o.buy) out.push({ x: buy, y, it: o.buy });
    if (o.buy2) out.push({ x: buy2, y, it: o.buy2 });
    if (o.sell) out.push({ x: sell, y, it: o.sell });
  });
  return out;
}

/** A button of the game, without text. */
function button(p: Painter, x: number, y: number, w: number, h: number): void {
  p.fill(x, y, x + w, y + h, 0xff000000);
  p.fill(x + 1, y + 1, x + w - 1, y + h - 1, 0xffaaaaaa);
  p.fill(x + 2, y + 2, x + w - 1, y + h - 1, 0xff565656);
  p.fill(x + 2, y + 2, x + w - 2, y + h - 3, 0xff6f6f6f);
}

/** Everything of the trades but their items; (x, y): the window's corner. */
export function drawOffers(p: Painter, v: View, offers: readonly Offer[], first: number, x: number, y: number): void {
  const { sprites, fonts } = v;
  if (v.version < 14) {
    if (offers[first]?.out) for (const top of [21, 51]) sprites.draw(p, 'container/villager/out_of_stock', x + 83, y + top);
    if (offers.length > 1) { const n = `${first + 1}/${offers.length}`; fonts.draw(p, n, x + 168 - fonts.width(n), y + 6, { color: 0xff404040, shadow: false }); }
    return;
  }
  const label = fonts.lang('merchant.trades') ?? 'Trades';
  fonts.draw(p, label, x + 53 - Math.floor(fonts.width(label) / 2), y + 6, { color: 0xff404040, shadow: false });
  offers.slice(first, first + OFFER_ROWS).forEach((o, i) => {
    const top = y + LIST.y + i * ROW;
    button(p, x + LIST.x, top, 88, ROW);
    sprites.draw(p, `container/villager/trade_arrow${o.out ? '_out_of_stock' : ''}`, x + LIST.x + 55, top + 4);
  });
  const last = lastOffer(offers, v.version), way = 139 - 27;
  sprites.draw(p, `container/villager/scroller${last ? '' : '_disabled'}`, x + LIST.x + 89, y + LIST.y + (last ? Math.round((way * first) / last) : 0));
}
