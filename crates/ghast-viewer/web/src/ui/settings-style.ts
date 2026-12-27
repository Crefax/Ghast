/** The style of the settings dialog (settings.ts); it goes into the page when the dialog is opened first. */
export const STYLE = `
#settings { position: fixed; z-index: 8; right: calc(8px + env(safe-area-inset-right)); top: calc(42px + env(safe-area-inset-top)); bottom: calc(8px + env(safe-area-inset-bottom));
  width: min(340px, calc(100vw - 16px)); max-height: 640px; display: flex; flex-direction: column; box-sizing: border-box; border: 1px solid rgba(255,255,255,.14); border-radius: 12px;
  background: rgba(14, 17, 24, .94); color: #e8ebf2; font-size: 13px; outline: none; overflow: hidden; }
#settings[hidden] { display: none; }
#settings header { display: flex; align-items: center; justify-content: space-between; }
#settings h2 { margin: 0; font-size: 15px; font-weight: 600; }
#settings h3 { margin: 14px 0 2px; font-size: 12px; font-weight: 600; color: #a9b1c2; }
#settings h3:first-child { margin-top: 4px; }
#settings button { appearance: none; border: 1px solid rgba(255,255,255,.18); border-radius: 999px; background: transparent; color: inherit; padding: 6px 11px; font: inherit; font-size: 12px; cursor: pointer; }
#settings header button { border-color: transparent; padding: 4px 8px; }
#settings button:hover { background: rgba(255,255,255,.08); }
#settings :is(button, select, input):focus-visible { outline: 2px solid #ffcf4a; outline-offset: 1px; }
.set-top { padding: 10px 14px 0; }
.set-presets { display: flex; gap: 4px; align-items: center; margin-top: 6px; }
.set-presets button { flex: 1; }
#settings .set-presets button[aria-pressed=true] { background: #ffcf4a; border-color: #ffcf4a; color: #17130a; font-weight: 600; }
.set-custom { flex: 1; padding: 6px 0; border: 1px dashed transparent; border-radius: 999px; font-size: 12px; text-align: center; opacity: .4; }
.custom .set-custom { border-color: #ffcf4a; opacity: 1; }
.set-about { margin: 6px 0 0; color: #a9b1c2; font-size: 12px; }
.set-lowered, .set-reload { margin: 8px 0 0; padding: 7px 10px; border-radius: 8px; background: rgba(255, 207, 74, .14); font-size: 12px; }
#settings .set-reload button { padding: 3px 9px; }
.set-tabs { display: flex; justify-content: space-between; gap: 14px; margin: 10px -14px 0; padding: 0 14px; border-bottom: 1px solid rgba(255,255,255,.12); overflow-x: auto; scrollbar-width: none; }
#settings .set-tabs button { flex: none; padding: 6px 0 7px; border: 0; border-bottom: 2px solid transparent; border-radius: 0; background: none; color: #a9b1c2; font-size: 13px; }
#settings .set-tabs button[aria-selected=true] { border-bottom-color: #ffcf4a; color: #fff; }
.set-rows { flex: 1; min-height: 0; padding: 4px 14px 10px; overflow-y: auto; overscroll-behavior: contain; scrollbar-width: thin; scrollbar-color: rgba(255,255,255,.25) transparent; }
.set-row { display: flex; align-items: center; justify-content: space-between; gap: 12px; padding: 7px 0; cursor: pointer; }
.set-name small { display: block; margin-top: 1px; color: #a9b1c2; font-size: 11.5px; line-height: 1.35; }
.set-row select { flex: none; max-width: 150px; padding: 5px 6px; border: 1px solid rgba(255,255,255,.2); border-radius: 7px; background: #1d222d; color: inherit; font: inherit; }
.set-row input { appearance: none; flex: none; position: relative; width: 36px; height: 20px; margin: 0; border-radius: 999px; background: #3a4152; cursor: pointer; transition: background .12s; }
.set-row input::after { content: ''; position: absolute; left: 3px; top: 3px; width: 14px; height: 14px; border-radius: 50%; background: #cfd5e2; transition: transform .12s; }
.set-row input:checked { background: #ffcf4a; }
.set-row input:checked::after { transform: translateX(16px); background: #17130a; }
#settings footer { display: flex; align-items: center; gap: 6px; padding: 8px 14px; border-top: 1px solid rgba(255,255,255,.12); }
.set-said { flex: 1; color: #a9b1c2; font-size: 12px; text-align: right; }
@media (pointer: coarse) { .set-row { padding: 10px 0; } .set-row select, #settings button { min-height: 34px; } .set-row select { font-size: 16px; } #settings .set-tabs button { min-height: 38px; } }
/* a phone held upright: a sheet below the picture */
@media (max-width: 520px) and (orientation: portrait) {
  #settings { left: 0; right: 0; top: auto; bottom: 0; width: 100%; height: 54vh; max-height: none; border-width: 1px 0 0; border-radius: 14px 14px 0 0; padding-bottom: env(safe-area-inset-bottom); }
  .set-about { display: none; }
}
@media (max-height: 420px) { #settings { top: calc(8px + env(safe-area-inset-top)); } .set-about { display: none; } }
@media (prefers-reduced-motion: reduce) { .set-row input, .set-row input::after { transition: none; } }
`;
