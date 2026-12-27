/// <reference lib="dom" />
/** The overview of the keys (? or H): the page's own, and those of the extras that are switched on. */
import { button, el } from './dom.js';
import type { Keys } from './keys.js';

/** What ui.ts and camera.ts listen to themselves. */
const FIXED: ReadonlyArray<readonly [title: string, keys: ReadonlyArray<readonly [name: string, does: string]>]> = [
  ['Panels', [['Tab (hold)', 'Player list'], ['E', 'Inventory, or what the bot has open'], ['T', 'Chat'], ['F1', 'Hides everything over the picture'], ['Esc', 'Closes what is open']]],
  ['Free camera', [['Drag', 'Looks around'], ['W A S D', 'Moves'], ['Space, Shift', 'Up and down'], ['Wheel', 'Forward and back'], ['Shift Ctrl', 'Faster']]],
  ['3rd person', [['Drag', 'Turns around the bot'], ['Wheel', 'Nearer and farther'], ['Double click', 'Behind the bot again']]],
];

export class Help {
  private box: HTMLElement | null = null;

  constructor(private readonly keys: Keys) {
    keys.add(
      { code: ['KeyH'], name: 'H or ?', does: 'This overview', press: () => this.toggle() },
      { code: '?', name: '', does: '', press: () => this.toggle() },
      { code: 'Escape', name: '', does: '', when: () => !!this.box, press: () => this.toggle(false) },
    );
  }

  toggle(on = !this.box): void {
    if (on === !!this.box) return;
    if (!on) { this.box!.remove(); this.box = null; return; }
    const box = el('section', { id: 'help', tabIndex: -1 }), head = el('header');
    box.setAttribute('role', 'dialog');
    box.setAttribute('aria-label', 'Keys');
    const close = button('✕', 'Close (Esc)', () => this.toggle(false));
    close.setAttribute('aria-label', 'Close');
    head.append(el('h2', { textContent: 'Keys' }), close);
    const lists = el('div', { className: 'help-lists' }), own = this.keys.list.filter(k => k.name).map(k => [k.name, k.does] as const);
    for (const [title, rows] of [['This page', own] as const, ...FIXED]) {
      const list = el('dl');
      for (const [name, does] of rows) list.append(el('dt', { textContent: name }), el('dd', { textContent: does }));
      const part = el('div');
      part.append(el('h3', { textContent: title }), list);
      lists.append(part);
    }
    box.append(el('style', { textContent: STYLE }), head, lists, el('p', { textContent: 'More keys come with the extras in the settings (O). No key reaches the game.' }));
    document.body.append(box);
    this.box = box;
    box.focus({ preventScroll: true });
  }
}

const STYLE = `
#help { position: fixed; z-index: 9; left: 50%; top: 50%; transform: translate(-50%, -50%); width: min(720px, calc(100vw - 24px)); max-height: calc(100vh - 24px); overflow-y: auto; box-sizing: border-box; padding: 12px 18px 14px;
  border: 1px solid rgba(255,255,255,.14); border-radius: 12px; background: rgba(14, 17, 24, .93); color: #e8ebf2; font-size: 13px; outline: none; }
#help header { display: flex; justify-content: space-between; align-items: center; }
#help h2 { margin: 0; font-size: 15px; } #help h3 { margin: 12px 0 4px; font-size: 12px; color: #a9b1c2; } #help p { margin: 12px 0 0; color: #a9b1c2; }
#help button { border: 0; border-radius: 999px; background: none; color: inherit; font: inherit; padding: 6px 10px; cursor: pointer; }
#help button:hover { background: rgba(255,255,255,.08); }
.help-lists { columns: 2; column-gap: 28px; } .help-lists > div { break-inside: avoid; }
#help dl { display: grid; grid-template-columns: max-content 1fr; gap: 4px 12px; margin: 0; align-items: baseline; }
#help dt { padding: 1px 7px; border: 1px solid rgba(255,255,255,.22); border-radius: 5px; background: rgba(255,255,255,.06); font-size: 12px; } #help dd { margin: 0; }
@media (max-width: 600px) { .help-lists { columns: 1; } }
`;
