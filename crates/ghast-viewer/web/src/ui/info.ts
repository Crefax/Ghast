/// <reference lib="dom" />
/** The text around the picture: the top panel (account, game, status, position) and the message over it. */
import type { Session } from '../session.js';
import type { Frame } from '../render/frame.js';
import { gameLine } from './itemtext.js';

export const byId = <T extends HTMLElement>(id: string): T => document.getElementById(id) as T;

/** A line of text that is written to the page only when it changes. */
function line(el: HTMLElement, changed: (text: string) => void = () => {}): (text: string) => void {
  let shown: string | null = null;
  return (text) => { if (text !== shown) { shown = text; el.textContent = text; changed(text); } };
}

let message: ((text: string) => void) | null = null;
/** The message over the picture; empty: none. */
export function notice(text: string): void {
  message ??= line(byId('state'), (t) => { byId('state').hidden = !t; });
  message(text);
}

export class InfoPanel {
  private readonly info = line(byId('info'));
  private readonly status = line(byId('status'));
  private readonly coords = line(byId('coords'));

  constructor(private readonly session: Session) {}

  update(f: Frame): void {
    const s = this.session, p = f.self?.pose;
    notice(s.message);
    this.status(s.status);
    if (p) {
      this.info(`${s.account}${gameLine(s.about)}`);
      this.coords(`XYZ ${p.x.toFixed(1)} ${(p.y + s.worldMinY).toFixed(1)} ${p.z.toFixed(1)}`);
    }
  }
}
