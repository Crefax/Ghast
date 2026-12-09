#!/bin/bash
# Console commands of the 26.4 world capture (`world_26_4.bin.zz`, see `tests/v26_4.rs`).
#
# Recipe: a vanilla 26.4 server (offline mode, default world type, `level-seed=264`,
# `generate-structures=false`, view and simulation distance 2, `spawn-monsters=false`, fresh
# world) on a local port with its console on a FIFO. A few seconds after it prints "Done",
# start
#   cargo run -p ghast-protocol --features v26_4 --example login_26_4 -- \
#     127.0.0.1:<port> GhastWorld 100 world_26_4.bin.zz
# and, 3 s later, this script with the FIFO path as its only argument. Ticks stay frozen
# afterwards and the area stays force-loaded, so the server can be probed with
# `execute if block` / `execute if biome` once the capture has ended.
F="$1"; P=GhastWorld
c() { echo "$*" > "$F"; sleep 0.3; }
f() { echo "$*" > "$F"; sleep 0.02; }
sleep 4
c "tick freeze"
c "gamerule random_tick_speed 0"
c "forceload add -32 -32 47 47"
c "gamemode spectator $P"
c "tp $P 1.5 110 1.5"
sleep 2
c "fill -21 100 -21 24 100 24 stone"
c "fill -21 101 -21 24 103 24 air"
# Every block 26.4 added (Mojang's 26.4 blocks.json minus 26.3's), default state, every
# second block of the grid (x -20..22, z from -20).
x=-20; z=-20
put() {
  c "setblock $x 101 $z $1"
  x=$((x + 2)); if [ $x -gt 22 ]; then x=-20; z=$((z + 2)); fi
}
for b in brittle_ice calcite_pillar calcite_slab calcite_stairs calcite_wall \
  chiseled_packed_ice chiseled_soulshale ice_crystal icicle packed_ice_brick_slab \
  packed_ice_brick_stairs packed_ice_brick_wall packed_ice_bricks polished_calcite \
  polished_calcite_brick_slab polished_calcite_brick_stairs polished_calcite_brick_wall \
  polished_calcite_bricks polished_calcite_slab polished_calcite_stairs polished_calcite_wall \
  snow_brick_slab snow_brick_stairs snow_brick_wall snow_bricks; do
  put "$b"
done
# Non-default states of the new blocks, and the jukebox's new `playlist_mode`.
for s in "brittle_ice[age=1]" "brittle_ice[age=2]" "brittle_ice[age=3]" \
  "calcite_pillar[axis=x]" "calcite_pillar[axis=z]" \
  "calcite_slab[type=top,waterlogged=true]" "snow_brick_slab[type=double]" \
  "packed_ice_brick_stairs[facing=east,half=top]" "polished_calcite_stairs[facing=south,waterlogged=true]" \
  "ice_crystal[facing=down,waterlogged=true]" "ice_crystal[facing=north]" "ice_crystal[facing=east,waterlogged=true]" \
  "icicle[thickness=base,vertical_direction=down]" "icicle[thickness=middle,vertical_direction=down,attached=true]" \
  "icicle[thickness=frustum,vertical_direction=down,waterlogged=true]" "icicle[thickness=tip_merge,vertical_direction=up]" \
  "snow_brick_wall[up=false,waterlogged=true]" "jukebox" "jukebox[playlist_mode=true]"; do
  put "$s"
done
# One section with more than 256 distinct states (chunk 1 1, blocks 112 - 127): the server
# sends it with the global palette, 16 bits per entry (37,840 states). 17 candle colours ×
# 16 states = 272 states, rows at y 113 and 116 on stone.
c "fill 16 112 16 31 118 31 air"
c "fill 16 112 16 31 112 31 stone"
c "fill 16 115 16 31 115 31 stone"
i=0
for col in "" white_ orange_ magenta_ light_blue_ yellow_ lime_ pink_ gray_ light_gray_ cyan_ \
  purple_ blue_ brown_ green_ red_ black_; do
  for n in 1 2 3 4; do
    for lit in true false; do
      for wl in true false; do
        cx=$((16 + i % 16)); cz=$((16 + (i / 16) % 16)); cy=$((113 + 3 * (i / 256)))
        f "setblock $cx $cy $cz ${col}candle[candles=$n,lit=$lit,waterlogged=$wl]"
        i=$((i + 1))
      done
    done
  done
done
sleep 2
# Away and back: the new blocks then also arrive inside chunk data, not only as block updates.
c "tp $P 2000.5 110 2000.5"
sleep 8
c "tp $P 1.5 110 1.5"
sleep 8
