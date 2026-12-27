/** The style of what the extras put on the page; it goes in with the first one that is switched on. */
export const STYLE = `
#side { position: fixed; z-index: 3; left: calc(8px + env(safe-area-inset-left)); top: calc(66px + env(safe-area-inset-top)); display: flex; flex-direction: column; align-items: flex-start; gap: 6px; font-size: 12px; pointer-events: none; }
#side[hidden] { display: none; }
#side > * { pointer-events: auto; }
#debug:not([hidden]) ~ #side { top: calc(236px + env(safe-area-inset-top)); }
#side button, .side-card, .side-row > span { border-radius: 8px; background: rgba(12, 14, 20, .6); color: #e8ebf2; }
#side button { appearance: none; border: 1px solid rgba(255,255,255,.18); padding: 5px 9px; font: inherit; cursor: pointer; }
#side button:hover { background: rgba(40, 46, 60, .8); }
#side button:focus-visible { outline: 2px solid #ffcf4a; }
.side-row { display: flex; gap: 4px; align-items: center; }
.side-row[hidden], .side-list[hidden], .side-card[hidden] { display: none; }
.side-row > span { padding: 5px 9px; font-weight: 600; }
#side button.filming { background: #c23127; border-color: #c23127; color: #fff; }
.side-list { display: flex; flex-direction: column; width: 168px; max-height: 34vh; overflow-y: auto; border-radius: 8px; background: rgba(12, 14, 20, .6); scrollbar-width: thin; }
#side .side-list button { display: flex; justify-content: space-between; gap: 8px; flex: none; border: 0; border-radius: 0; background: none; text-align: left; }
#side .side-list button span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
#side .side-list button small { opacity: .7; white-space: nowrap; }
#side .side-list button.player span { color: #8fd0ff; }
#side .side-list button:hover { background: rgba(255,255,255,.1); }
#side .side-list button.on { background: #ffcf4a; color: #17130a; }
#side .side-list button.on span { color: inherit; }
.side-list.empty::after { content: 'Nobody is around'; padding: 6px 9px; opacity: .7; }
.side-card { max-width: 230px; padding: 6px 9px; }
.side-card div { white-space: pre-line; opacity: .85; line-height: 1.45; }
/* (over a bright world too: darker than the others) */
.side-items { width: 236px; box-sizing: border-box; padding: 5px; border-radius: 8px; background: rgba(12, 14, 20, .82); color: #e8ebf2; }
.side-items .side-row { flex-wrap: wrap; }
#side .side-items button { padding: 4px 8px; background: none; }
#side .side-items button:hover { background: rgba(255,255,255,.1); }
#side .side-items button.on { background: #ffcf4a; border-color: #ffcf4a; color: #17130a; }
#side .side-items button[hidden], .items-list[hidden], .items-note[hidden], .items-row[hidden] { display: none; }
.items-list { max-height: 30vh; margin-top: 4px; overflow-y: auto; overscroll-behavior: contain; scrollbar-width: thin; scrollbar-color: rgba(255,255,255,.25) transparent; }
.items-row { display: flex; align-items: center; gap: 6px; padding: 1px 4px; line-height: 1.4; }
.items-row canvas { flex: none; width: 16px; height: 16px; image-rendering: pixelated; }
.items-row div { display: flex; flex-direction: column; min-width: 0; }
.items-row div:last-child { flex: none; margin-left: auto; text-align: right; }
.items-row span, .items-row small { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.items-row small { font-size: 11px; color: #b3bac8; }
.items-row b { font-weight: 600; font-variant-numeric: tabular-nums; } .items-row b:empty { display: none; }
.items-row .plus { color: #8cc8ff; } .items-row .minus { color: #ffb45c; }
.items-note { padding: 4px 4px 1px; color: #b3bac8; }
#side .side-second { width: clamp(150px, 24vw, 420px); aspect-ratio: 16 / 9; padding: 0; background: none; }
#side .side-second:hover { background: none; border-color: #ffcf4a; }
.map-corner { width: 168px; height: 168px; border: 1px solid rgba(255,255,255,.25); border-radius: 8px; cursor: pointer; }
#map { position: fixed; z-index: 7; inset: calc(44px + env(safe-area-inset-top)) calc(8px + env(safe-area-inset-right)) calc(8px + env(safe-area-inset-bottom)) calc(8px + env(safe-area-inset-left)); border-radius: 12px; overflow: hidden; background: #10131a; border: 1px solid rgba(255,255,255,.18); }
#map canvas { width: 100%; height: 100%; display: block; cursor: grab; touch-action: none; }
#map button { position: absolute; right: 8px; top: 8px; width: 34px; height: 34px; padding: 0; appearance: none; border: 1px solid rgba(255,255,255,.25); border-radius: 50%; background: rgba(12, 14, 20, .8); color: #e8ebf2; font: inherit; font-size: 15px; cursor: pointer; }
#map button:hover { background: rgba(40, 46, 60, .9); }
#map button:focus-visible { outline: 2px solid #ffcf4a; }
@media (pointer: coarse) { #map button { width: 44px; height: 44px; font-size: 18px; } #side .side-items button { min-height: 34px; } }
#map p { position: absolute; left: 10px; bottom: 8px; max-width: calc(100% - 20px); box-sizing: border-box; margin: 0; padding: 4px 9px; border-radius: 8px; background: rgba(12, 14, 20, .75); font-size: 12px; pointer-events: none; }
#toast { position: fixed; z-index: 9; left: 50%; top: 18%; transform: translateX(-50%); max-width: 80vw; padding: 7px 13px; border-radius: 999px; background: rgba(12, 14, 20, .84); font-size: 13px; pointer-events: none; }
#toast[hidden] { display: none; }
/* (no z-index: the HUD and the buttons lie over them) */
#labels { position: fixed; inset: 0; overflow: hidden; pointer-events: none; }
#labels span { position: absolute; left: 0; top: 0; max-width: min(60vw, 260px); box-sizing: border-box; padding: 2px 7px; border-left: 3px solid; border-radius: 4px; background: rgba(12, 14, 20, .8); font-size: 13px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
#labels[hidden], #labels span[hidden] { display: none; }
.rec-track { position: relative; flex: 1; min-width: 60px; display: flex; }
.rec-track input { width: 100%; }
.rec-marks { position: absolute; inset: 0; pointer-events: none; }
#rec-bar .mark { position: absolute; bottom: -7px; width: 9px; height: 9px; margin-left: -4.5px; padding: 0; border: 1px solid rgba(0,0,0,.6); border-radius: 50%; background: #cfd5e2; pointer-events: auto; }
#rec-bar .mark::before { content: ''; position: absolute; inset: -6px; }
#rec-bar .mark.death { background: #ff4a3d; } #rec-bar .mark.hurt { background: #ff9d5c; } #rec-bar .mark.join { background: #58d06a; } #rec-bar .mark.world { background: #b58cff; }
@media (max-width: 520px) {
  /* (the hotbar and the bars over it stay free) */
  #side { top: calc(108px + env(safe-area-inset-top)); max-height: calc(100vh - 168px); max-height: calc(100dvh - 168px - env(safe-area-inset-bottom)); overflow-y: auto; scrollbar-width: none; }
  #side > * { flex: none; }
  #debug:not([hidden]) ~ #side { top: calc(250px + env(safe-area-inset-top)); max-height: calc(100vh - 310px); max-height: calc(100dvh - 310px - env(safe-area-inset-bottom)); }
  .map-corner { width: 112px; height: 112px; }
  .side-list { max-height: 22vh; width: 140px; }
  .side-items { width: 212px; } .items-list { max-height: 24vh; }
  .rec-track { order: 5; flex-basis: 100%; }
}
`;
