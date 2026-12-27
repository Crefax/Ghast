/// <reference lib="dom" />
/**
 * The settings dialog: every option of choices.ts by its group, the presets, a link that carries them, a way back to the
 * start. It stands beside the picture (on a phone below it) and leaves the camera alone, so that a change is seen at once.
 * The O key and the gear button open and close it, Esc closes it. Built when it is opened first.
 */
import { GROUPS, PRESETS, withoutChoices, type Entry, type Group, type Preset, type Settings } from './choices.js';
import { button, el } from './dom.js';
import { STYLE } from './settings-style.js';

/** What the page around it knows. */
export interface SettingsPage {
  /** In a host's frame. */
  embedded: boolean;
  /** The columns the bot has around it, in chunks. */
  loaded(): number;
  /** What the page has lowered by itself; '' when nothing is. */
  lowered(): string;
  /** More for a link to this page: the camera mode. */
  link?(q: URLSearchParams): void;
}

const ABOUT: Record<Preset, string> = {
  fast: 'Less to draw: for phones and slow computers.', fancy: 'As the game looks when it is new.', best: 'The best the page can do.',
};
const title = (p: string): string => p[0].toUpperCase() + p.slice(1);

export class SettingsDialog {
  private box: HTMLElement | null = null;
  private rows!: HTMLElement;
  private presets!: HTMLElement;
  private about!: HTMLElement;
  private lowered!: HTMLElement;
  private reload!: HTMLElement;
  private group: Group = GROUPS[0];
  /** The controls that are shown, by option. */
  private readonly shown = new Map<string, (value: number) => void>();
  /** What the options that need a new page were when this one began. */
  private readonly began = new Map<string, number>();
  /** Where the focus was before. */
  private from: Element | null = null;

  constructor(private readonly settings: Settings, private readonly page: SettingsPage, private readonly opener: HTMLElement) {
    for (const [id, { info }] of settings.entries) if (info.reload) this.began.set(id, settings.value(id));
    opener.setAttribute('aria-expanded', 'false');
    opener.addEventListener('click', () => this.toggle());
    settings.watch((id) => { if (this.open) { this.shown.get(id)?.(settings.value(id)); this.state(); } });
    // (before the panels' own Esc: the dialog lies over them)
    addEventListener('keydown', (e) => { if (e.code === 'Escape' && this.open) { e.stopImmediatePropagation(); this.toggle(false); } }, { capture: true });
  }

  get open(): boolean { return !!this.box && !this.box.hidden; }

  toggle(on = !this.open): void {
    if (on === this.open) return;
    this.box ??= this.build();
    this.box.hidden = !on;
    this.opener.setAttribute('aria-expanded', String(on));
    this.opener.classList.toggle('on', on);
    if (on) {
      this.from = document.activeElement;
      this.fill();
      this.state();
      this.box.focus({ preventScroll: true });
    } else if (this.box.contains(document.activeElement)) {
      if (this.from instanceof HTMLElement && this.from !== document.body) this.from.focus({ preventScroll: true }); else (document.activeElement as HTMLElement).blur();
    }
  }

  /** Now and then while it is open: what the page has lowered changes by itself. */
  tick(): void {
    const text = this.open ? this.page.lowered() : '';
    if (this.open && this.lowered.textContent !== text) { this.lowered.textContent = text; this.lowered.hidden = !text; }
  }

  // ---- building

  private build(): HTMLElement {
    document.head.append(el('style', { textContent: STYLE }));
    const box = el('section', { id: 'settings', tabIndex: -1 });
    box.setAttribute('role', 'dialog');
    box.setAttribute('aria-label', 'Settings');
    this.presets = el('div', { className: 'set-presets' });
    this.presets.setAttribute('role', 'group');
    this.presets.setAttribute('aria-label', 'Preset');
    for (const p of Object.keys(PRESETS) as Preset[]) {
      const b = button(title(p), ABOUT[p], () => this.settings.use(p));
      b.dataset.preset = p;
      this.presets.append(b);
    }
    this.presets.append(el('span', { className: 'set-custom', textContent: 'Custom' }));
    this.about = el('p', { className: 'set-about' });
    this.lowered = el('p', { className: 'set-lowered', hidden: true });
    this.lowered.setAttribute('role', 'status');
    this.reload = el('p', { className: 'set-reload', hidden: true });
    this.reload.append('Seen when the page is loaded again. ', button('Load again', '', () => {
      // (a URL with options of its own would undo what was changed since)
      const q = new URLSearchParams(location.search);
      if (String(withoutChoices(q)) === String(q)) location.reload(); else location.replace(this.address());
    }));
    this.rows = el('div', { className: 'set-rows', id: 'set-rows' });
    this.rows.setAttribute('role', 'tabpanel');
    const close = button('✕', 'Close (Esc)', () => this.toggle(false)), head = el('header');
    close.setAttribute('aria-label', 'Close');
    head.append(el('h2', { textContent: 'Settings' }), close);
    const top = el('div', { className: 'set-top' });
    top.append(head, this.presets, this.about, this.lowered, this.reload, this.tabs());
    box.append(top, this.rows, this.foot());
    document.body.append(box);
    return box;
  }

  private tabs(): HTMLElement {
    const list = el('div', { className: 'set-tabs' }), used = new Set([...this.entries()].map(e => e.group)), tabs = GROUPS.filter(g => used.has(g)).map((g) => {
      const b = button(g, '', () => pick(g));
      b.setAttribute('role', 'tab');
      b.setAttribute('aria-controls', 'set-rows');
      list.append(b);
      return { g, b };
    });
    const pick = (group: Group, focus = false): void => {
      this.group = group;
      for (const { g, b } of tabs) {
        b.setAttribute('aria-selected', String(g === group));
        b.tabIndex = g === group ? 0 : -1;
        if (g === group) { b.scrollIntoView({ block: 'nearest', inline: 'nearest' }); if (focus) b.focus(); }
      }
      this.fill();
      this.rows.scrollTop = 0;
    };
    list.setAttribute('role', 'tablist');
    list.addEventListener('keydown', (e) => {
      const step = e.code === 'ArrowRight' ? 1 : e.code === 'ArrowLeft' ? -1 : 0;
      if (step) { e.preventDefault(); pick(tabs[(tabs.findIndex(t => t.g === this.group) + step + tabs.length) % tabs.length].g, true); }
    });
    for (const { g, b } of tabs) { b.setAttribute('aria-selected', String(g === this.group)); b.tabIndex = g === this.group ? 0 : -1; }
    return list;
  }

  /** This page with everything that is chosen now. */
  private address(): string {
    const q = this.settings.link();
    this.page.link?.(q);
    // (the names and numbers are legible as they are)
    return `${location.pathname}?${String(q).replace(/%3A/g, ':').replace(/%2C/g, ',')}`;
  }

  private foot(): HTMLElement {
    const foot = el('footer'), said = el('span', { className: 'set-said' });
    said.setAttribute('role', 'status');
    const say = (text: string): void => { said.textContent = text; setTimeout(() => { if (said.textContent === text) said.textContent = ''; }, 3000); };
    if (!this.page.embedded) foot.append(button('Copy link', 'A link that opens this page with these settings', () => {
      void copy(location.origin + this.address()).then(ok => say(ok ? 'Link copied' : 'The browser did not let the page copy'));
    }));
    foot.append(button('Reset', 'Everything as it was at the beginning', () => {
      this.settings.reset();
      // what the URL said would be back with the next loading
      const q = String(withoutChoices(new URLSearchParams(location.search)));
      history.replaceState(null, '', `${location.pathname}${q && `?${q}`}`);
      say('Everything is as at the beginning');
    }), said);
    return foot;
  }

  // ---- the options

  private *entries(): Generator<Entry> { for (const e of this.settings.entries.values()) if (!this.page.embedded || !e.info.alone) yield e; }

  private fill(): void {
    const { rows, shown, settings } = this;
    rows.replaceChildren();
    shown.clear();
    let part: string | undefined;
    // (what has no heading comes first)
    for (const e of [...this.entries()].filter(o => o.group === this.group).sort((a, b) => Number(!!a.part) - Number(!!b.part))) {
      if (e.part !== part) { part = e.part; if (part) rows.append(el('h3', { textContent: part })); }
      rows.append(this.row(e));
      shown.get(e.info.id)!(settings.value(e.info.id));
    }
  }

  private row({ info }: Entry): HTMLElement {
    const { id, label, note, choices } = info, row = el('label', { className: 'set-row' }), name = el('span', { className: 'set-name', textContent: label });
    if (note || info.reload) name.append(el('small', { textContent: [note, info.reload && 'Needs the page to be loaded again.'].filter(Boolean).join(' ') }));
    row.append(name);
    if (!choices) {
      const box = el('input', { type: 'checkbox' });
      box.setAttribute('role', 'switch');
      box.addEventListener('change', () => this.settings.set(id, box.checked ? 1 : 0));
      this.shown.set(id, (v) => { box.checked = v !== 0; });
      row.append(box);
      return row;
    }
    const list = el('select'), most = id === 'view' ? this.page.loaded() : 0, all = most ? choices.filter(([v]) => v < most) : [...choices];
    for (const [v, text] of all) list.append(el('option', { value: String(v), textContent: most && !v ? `${text} (${most})` : text }));
    list.addEventListener('change', () => this.settings.set(id, Number(list.value)));
    this.shown.set(id, (v) => {
      // what the bot does not have is as good as all of it
      if (most && v >= most) v = 0;
      // (a value only the URL can give)
      if (!Array.from(list.options).some(o => Number(o.value) === v)) list.append(el('option', { value: String(v), textContent: id === 'resolution' ? `${v} %` : String(v) }));
      list.value = String(v);
    });
    row.append(list);
    return row;
  }

  /** Which preset it is, and whether something waits for a new page. */
  private state(): void {
    const now = this.settings.preset();
    this.presets.querySelectorAll('button').forEach(b => b.setAttribute('aria-pressed', String(b.dataset.preset === now)));
    this.presets.classList.toggle('custom', !now);
    this.about.textContent = now ? ABOUT[now] : 'Your own choice.';
    this.reload.hidden = [...this.began].every(([id, v]) => this.settings.value(id) === v);
    this.tick();
  }
}

/** Into the clipboard; false when the browser does not let the page. */
async function copy(text: string): Promise<boolean> {
  // (only pages from the same computer or over HTTPS have the first way)
  try { await navigator.clipboard.writeText(text); return true; } catch { /* the old way */ }
  const field = el('textarea', { value: text });
  field.style.cssText = 'position:fixed;opacity:0';
  document.body.append(field);
  field.select();
  try { return document.execCommand('copy'); } catch { return false; } finally { field.remove(); }
}
