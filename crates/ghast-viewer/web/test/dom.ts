/// <reference lib="dom" />
/**
 * A few elements without a browser, for the parts of the page that make their own: a tree of nodes with texts, classes
 * and listeners. No layout and no pixels: a canvas takes every call and does nothing.
 */
import { vi } from 'vitest';

/** Takes every property, call and assignment. */
export function nothing(): any {
  const self: any = new Proxy(() => undefined, {
    get: (_t, k) => (k === Symbol.toPrimitive ? () => 1 : k === 'then' ? undefined : self),
    set: () => true, apply: () => self, construct: () => self,
  });
  return self;
}

type Listener = (e: any) => void;

export class Node {
  readonly tagName: string;
  id = ''; className = ''; title = ''; type = ''; hidden = false; tabIndex = -1;
  clientWidth = 200; clientHeight = 200; width = 0; height = 0;
  parent: Node | null = null;
  children: Node[] = [];
  readonly style: Record<string, string> = {};
  readonly dataset: Record<string, string> = {};
  readonly attributes = new Map<string, string>();
  private readonly on = new Map<string, Listener[]>();
  private own = '';
  private readonly ink = nothing();

  constructor(tag: string) { this.tagName = tag.toUpperCase(); }

  get textContent(): string { return this.own + this.children.map(c => c.textContent).join(''); }
  set textContent(t: string) { this.replaceChildren(); this.own = t; }
  /** The texts of all that is shown, from the first to the last. */
  get shown(): string[] { return this.hidden ? [] : [...(this.own ? [this.own] : []), ...this.children.flatMap(c => c.shown)]; }

  readonly classList = {
    contains: (c: string): boolean => this.className.split(' ').includes(c),
    toggle: (c: string, on = !this.classList.contains(c)): boolean => { this.className = [...this.className.split(' ').filter(n => n && n !== c), ...(on ? [c] : [])].join(' '); return on; },
    add: (c: string): void => { this.classList.toggle(c, true); }, remove: (c: string): void => { this.classList.toggle(c, false); },
  };

  append(...list: Node[]): void { for (const n of list) this.insertBefore(n, null); }
  after(n: Node): void { const { parent } = this; if (parent) parent.insertBefore(n, parent.children[parent.children.indexOf(this) + 1] ?? null); }
  prepend(...list: Node[]): void { const [first = null] = this.children; for (const n of list) this.insertBefore(n, first); }
  insertBefore(n: Node, before: Node | null): void {
    n.remove();
    this.children.splice(before ? this.children.indexOf(before) : this.children.length, 0, n);
    n.parent = this;
  }
  replaceChildren(...list: Node[]): void { for (const c of this.children) c.parent = null; this.children = []; this.own = ''; this.append(...list); }
  remove(): void { if (this.parent) { this.parent.children = this.parent.children.filter(c => c !== this); this.parent = null; } }

  setAttribute(k: string, v: string): void { this.attributes.set(k, v); }
  getAttribute(k: string): string | null { return this.attributes.get(k) ?? null; }
  addEventListener(type: string, f: Listener): void { this.on.set(type, [...(this.on.get(type) ?? []), f]); }
  removeEventListener(type: string, f: Listener): void { this.on.set(type, (this.on.get(type) ?? []).filter(o => o !== f)); }
  fire(type: string, e: object = {}): void { for (const f of this.on.get(type) ?? []) f({ preventDefault: () => undefined, target: this, ...e }); }
  click(): void { this.fire('click'); }

  /** Everything below it that fits, the first first. */
  all(fits: (n: Node) => boolean): Node[] { return this.children.flatMap(c => [...(fits(c) ? [c] : []), ...c.all(fits)]); }
  /** By `#id`, `.class` or tag. */
  find(what: string): Node | undefined { return this.all(n => (what[0] === '#' ? n.id === what.slice(1) : what[0] === '.' ? n.classList.contains(what.slice(1)) : n.tagName === what.toUpperCase()))[0]; }
  button(text: string): Node | undefined { return this.all(n => n.tagName === 'BUTTON' && n.textContent === text)[0]; }

  getContext(): unknown { return this.ink; }
  getBoundingClientRect(): object { return { left: 0, top: 0, right: 200, bottom: 200, width: 200, height: 200 }; }
  setPointerCapture(): void { /* there is one pointer */ }
  blur(): void { /* nothing has the focus */ }
}

/** Puts the stand-ins in the place of the browser's; returns the page's body. */
export function browser(coarse = false): Node {
  const body = new Node('body'), window = new Node('window');
  vi.stubGlobal('document', { createElement: (tag: string) => new Node(tag), body, head: new Node('head'), querySelectorAll: () => [], hidden: false });
  vi.stubGlobal('window', Object.assign(window, { innerHeight: 200, innerWidth: 200, devicePixelRatio: 1, setTimeout: (f: () => void, ms: number) => setTimeout(f, ms) }));
  vi.stubGlobal('matchMedia', () => ({ matches: coarse }));
  vi.stubGlobal('ImageData', class { readonly data: Uint8ClampedArray; constructor(readonly width: number, readonly height: number) { this.data = new Uint8ClampedArray(width * height * 4); } });
  return body;
}
