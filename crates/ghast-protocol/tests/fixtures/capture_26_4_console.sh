#!/bin/bash
# Console commands of the 26.4 capture (`capture_26_4.bin.zz`, see `tests/capture_26_4.rs`).
#
# Recipe: a vanilla 26.4 server (offline mode, `level-type=minecraft:flat`, view and
# simulation distance 2, difficulty easy, `spawn-monsters=false`, fresh world) on a local
# port with its console on a FIFO. A few seconds after it prints "Done", start
#   cargo run -p ghast-protocol --features v26_4 --example login_26_4 -- \
#     127.0.0.1:<port> GhastCapture 90 capture_26_4.bin.zz
# and, 3 s later, this script with the FIFO path as its only argument. The commands are
# timed relative to that start. The online-mode login (`capture_26_4_online.bin.zz`) is the
# same example with `GHAST_SESSION` set, the server in online mode against
# `lab/fake-session-server.py`, and no console script.
F="$1"; P=GhastCapture
c() { echo "$*" > "$F"; sleep 0.4; }
sleep 4
c "kill @e[type=!player]"
sleep 1
c "kill @e[type=!player]"
c "setworldspawn 0 -60 0"
c "gamerule spawn_mobs false"
c "tp $P 0.5 -60 0.5 0 0"
# An operator gets the whole command tree (every argument type the commands use).
c "op $P"
# One biome per block since 26.4: a patch that cuts through 4x4x4 cells (chunks_biomes now,
# map_chunk again after the respawn below).
c "fillbiome 1 -64 1 2 -58 6 minecraft:desert"
c "fill -3 -61 -3 22 -61 8 stone"
c "item replace entity $P weapon.mainhand with air"
c "setblock 1 -60 0 oak_sign[rotation=4]"
sleep 8
c "data merge block 1 -60 0 {back_text:{messages:[\"b1\",\"b2\",\"b3\",\"b4\"],color:\"red\",has_glowing_text:true}}"
# Components whose layout changed in 26.4.
c "give $P diamond_sword[tooltip_display={hide_tooltip:false,hidden_components:[\"minecraft:damage\"]},damage=5]"
c "give $P iron_sword[tooltip_display={split_lines:false}]"
c "give $P diamond_helmet[equippable={slot:\"head\"}]"
c "give $P iron_helmet[equippable={slot:\"head\",equip_sound:\"minecraft:item.armor.equip_gold\",can_be_sheared:true,shearing_sound:\"minecraft:item.shears.snip\"}]"
c "give $P apple[consumable={consume_seconds:2.0f}]"
c "give $P bread[consumable={consume_seconds:1.0f,sound:\"minecraft:entity.generic.drink\",animation:\"drink\"}]"
c "give $P stick[dispense_behavior=\"minecraft:tnt\"]"
# 26.4 items and blocks.
c "give $P packed_ice_bricks 4"
c "give $P snow_brick_stairs 4"
c "give $P icicle"
c "give $P ice_crystal"
c "give $P brittle_ice"
c "give $P ice_ball 8"
c "give $P music_disc_flurry"
c "give $P frostbite_spawn_egg"
c "give $P polished_calcite_brick_wall"
c "setblock 4 -60 -2 packed_ice_bricks"
c "setblock 5 -60 -2 brittle_ice"
c "setblock 6 -60 -2 chiseled_packed_ice"
c "setblock 7 -60 -2 snow_bricks"
# Components of earlier versions (the slot codec as a whole).
c "give $P diamond_sword[enchantments={sharpness:5,unbreaking:3},custom_name=\"Ghast Blade\",lore=[\"line one\"],damage=5]"
c "give $P written_book[written_book_content={title:\"Capture\",author:\"ghast\",pages:[\"page one\",\"page two\"]}]"
c "give $P decorated_pot[pot_decorations={back:\"minecraft:angler_pottery_sherd\",left:\"minecraft:brick\",front:{id:\"minecraft:blade_pottery_sherd\"}}]"
c "give $P diamond_chestplate[trim={material:\"minecraft:gold\",pattern:\"minecraft:coast\"}]"
c "give $P goat_horn[instrument=\"minecraft:sing_goat_horn\"]"
c "give $P firework_rocket[fireworks={flight_duration:2,explosions:[{shape:\"star\",colors:[I;16711680],fade_colors:[I;255],has_trail:true,has_twinkle:true}]}] 3"
c "give $P white_banner[banner_patterns=[{pattern:\"minecraft:stripe_top\",color:\"red\"},{pattern:\"minecraft:creeper\",color:\"black\"}]]"
c "give $P bundle[bundle_contents=[{id:\"minecraft:diamond\",count:3},{id:\"minecraft:stick\",components:{\"minecraft:waxed\":{}}}]]"
c "give $P potion[potion_contents={potion:\"minecraft:strength\",custom_effects:[{id:\"minecraft:freezing\",amplifier:1,duration:200}]}]"
c "give $P stick[cooking_fuel={burn_time:100,speed_multiplier:2.0f},compostable={layers:3},villager_food={nutrition:4}]"
c "give $P stick[attack_animation={type:\"stab\",duration:5},interact_animation={type:\"stab\",duration:9}]"
c "give $P chorus_fruit[consumable={on_consume_effects:[{type:\"minecraft:teleport_randomly\",diameter:8.0f,directional_particles:false}]}]"
c "give $P apple[!minecraft:food,!minecraft:consumable]"
sleep 1
c "summon frostbite 6 -60 4 {NoAI:1b}"
c "summon ice_ball 3 -55 3 {Motion:[0.0d,-0.2d,0.0d]}"
c "summon pig 6 -60 6"
c "summon villager 7 -60 5"
# Wandering mobs: position syncs with stepped paths and full-precision head yaws.
c "summon cow 12 -60 4"
c "summon cow 13 -60 6"
c "summon sheep 14 -60 3"
c "summon chicken 12 -60 7"
c "summon chicken 15 -60 5"
c "summon rabbit 16 -60 6"
c "summon armor_stand 5 -60 4"
c "summon zombie 8 -60 2 {NoAI:1b}"
c "fill 10 -61 0 22 -61 0 redstone_block"
c "fill 10 -60 0 22 -60 0 powered_rail[shape=east_west]"
c "summon minecart 10.5 -60 0.5 {Motion:[0.8d,0.0d,0.0d]}"
c "summon falling_block 2 -54 -2 {BlockState:\"minecraft:sand\",Time:1}"
c "particle minecraft:freezing 0 -59 0 0.5 0.5 0.5 0.01 20 force"
c "particle minecraft:current_down{radius:0.75} 0 -59 0 0.2 0.2 0.2 0 5"
c "particle minecraft:bubble_column_up{pop_chance:0.25} 0 -59 0 0.2 0.2 0.2 0 5"
c "particle minecraft:dust{color:[1.0,0.0,0.0],scale:1.0} 0 -59 0 0.2 0.2 0.2 0 10"
c "particle minecraft:block{block_state:\"minecraft:packed_ice_bricks\"} 0 -59 0 0.3 0.3 0.3 0 10"
c "particle minecraft:item{item:\"minecraft:ice_ball\"} 0 -59 0 0.3 0.3 0.3 0.1 5"
c "team add ghastteam"
c "team modify ghastteam color red"
c "team join ghastteam $P"
c "bossbar add ghast:b \"Boss\""
c "bossbar set ghast:b players $P"
c "effect give $P minecraft:freezing 30 1"
c "effect give $P minecraft:speed 30 1"
c "xp add $P 100"
c "title $P title \"capture\""
c "advancement grant $P only minecraft:story/root"
c "posteffect add $P minecraft:creeper"
c "swing $P"
c "swing @e[type=armor_stand] mainhand whack 10"
c "time set 13000"
c "weather rain"
sleep 3
# Explosion knockback reaches the player as `add_entity_motion` in 26.4.
c "effect give $P minecraft:resistance 60 4"
c "summon tnt 2.5 -60 2.5 {fuse:10}"
sleep 3
c "gamemode creative $P"
sleep 1
c "gamemode survival $P"
sleep 3
c "kill $P"
sleep 4
c "tp $P 0.5 -60 0.5"
c "kill @e[type=item]"
c "kill @e[type=experience_orb]"
c "summon falling_block 1 -50 3 {BlockState:\"minecraft:gravel\",Time:1}"
c "data merge entity @e[type=pig,limit=1] {Motion:[0.5d,0.3d,0.0d]}"
sleep 2
c "tp $P ~ ~ ~ ~90 ~10"
c "tp $P ~1 ~ ~"
sleep 20
c "transfer \"localhost\" 25640 $P"
echo console-done
