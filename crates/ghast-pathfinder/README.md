# ghast-pathfinder

Path planning and path following for the ghast Minecraft Java Edition bot library, 1.8.9,
1.12.2, 1.16.5, 26.1, 26.2, 26.3 and 26.4 (26.4.1 sessions plan as 26.4). The planner is an A* over feet blocks; the follower drives the vanilla-exact
`ghast-physics` player. Every move type is checked by running it in that physics, both in
the tests and (by default) before the bot moves.

```rust
use ghast_pathfinder::{Config, ControllerConfig, Goal, Pathfinder, SimOutcome, Version, simulate};

let mut world = ghast_physics::v1_8::memory_world();
world.load_chunks(-2, -2, 2, 2);
world.fill_raw([-20, 63, -20], [20, 63, 20], 1 << 4); // stone floor
world.fill_raw([3, 64, -5], [3, 64, 5], 1 << 4); // a step

let pf = Pathfinder::new(Config::default());
let path = pf.plan(Version::V1_8, &world, [0, 64, 0], &Goal::Block([8, 64, 0])).unwrap();
let run = simulate(&path, &world, &ControllerConfig::default());
assert_eq!(run.outcome, SimOutcome::Arrived);
```

Example: `cargo run -p ghast-pathfinder --example grid_path` implements `BlockSource` for an
ASCII maze, plans a route through it on 1.8.9 and 26.1 (walks, diagonals, a jump onto a block),
runs it with `simulate` and draws the route back onto the map. No client, no server.

From a bot, use `Follower` (feature `client`, on by default) in `Behavior::tick`, or
`ghast-ext`'s `Bot::goto`.

Versions: one cargo feature each, `v1_8`, `v1_12_2`, `v1_16_5`, `v26_1`, `v26_2`, `v26_3`,
`v26_4` (default: all; they forward to ghast-data, ghast-physics and, with `client`,
ghast-client).

26.1 (`Version::V26_1`) runs on the modern physics core (`ghast_physics::modern`, rule set
`V26_1`) and the 26.1 block tables; 26.2 (`Version::V26_2`) is the same with the `V26_2` rule set
(collision restitution) and the 26.2 tables, and 26.3 (`Version::V26_3`) with the `V26_3`
rule set and the 26.3 tables (its jump table and move costs equal 26.2's; the new 26.3 doors,
gates, trapdoors, slabs and stairs are classed like their oak analogues, the shelf mushroom is
an obstacle), and 26.4 (`Version::V26_4`) with the `V26_4` rule set and the 26.4 tables (its
jump table and move costs are measured on the 26.4 rules: rounded sine table, new fall
distance flow; every 26.3 block keeps its class, brittle ice is never a floor since it breaks
under a player, an icicle is avoided like pointed dripstone, packed ice bricks are not
slippery):

- **Live player.** 26.1 servers send movement as attributes (movement speed, step height, jump
  strength, gravity, scale, ...). The controller's look-ahead, the pre-jump check and the
  verification simulate with the live client player when they have it
  (`Controller::set_modern_player`, `Simulation::with_modern_player`; the `Follower` passes
  `TickContext::modern_player` every tick), vanilla defaults otherwise. The move set follows
  the attributes at plan start (`Search::with_modern_player`): step-ups up to the step height
  (at most vanilla's 0.6), jump-ups only as high as the jump reaches (jump strength, jump
  boost, gravity), gap jumps only with vanilla jump, gravity, movement speed and scale; a
  `Config::max_fall` left at 3 becomes the `safe_fall_distance` attribute (16 under slow
  falling, on 1.16.5 too). Approximate: move costs stay vanilla's (a faster or slower player
  gets the same route); a higher step height is not used beyond 0.6; a scaled body
  (scale ≠ 1) still plans with the 1.8-block clearance (the verification catches what does
  not fit); attributes that change during the walk are seen by the controller, not by the plan,
  but for a drop that has become too deep (slow falling ended): that is planned again. On 1.8.9, 1.12.2 and 1.16.5
  the `Follower` does the same with the client's movement state (`TickContext::v1_8_player`,
  `v1_12_player`, `v1_16_5_player`): speed and slowness (movement speed modifiers), jump
  boost, blindness, levitation, slow falling, dolphin's grace, depth strider and soul speed
  go into its look-ahead and verification; gap jumps only at the vanilla walking speed, without
  jump boost, levitation or slow falling.
- **Air.** A stretch with the head under water lasts no longer than the air (300 ticks, less a
  margin; its time taken as 1.5 times its move costs). The `Follower` plans the stretch the
  player is already in from the live air (`TickContext::air_supply`), and not at all under
  water breathing or conduit power; a flooded tunnel too long to swim is walked round or has
  no path, and a partial path never ends under water (`Config::with_air`, on by default;
  `Search::with_air_supply`). Approximate: the air counts as full again at the first node with
  the head out of the water, and the follower does not watch the air while it follows a plan.
- **World border.** From `BlockSource::world_border` (ghast-client's world view gives it, at
  its current size): blocks not wholly inside it are unknown to the planner, so a goal beyond
  it gets a path to the border and then `NoPath`, and the simulations collide with it like
  the client. A player beyond it is planned back in (vanilla's border stops only who is
  inside), and a border that comes over the way ahead is planned round like a changed block.
- **Build height.** From the dimension (`BlockSource::build_height`; the `Follower` takes it
  from the live player): negative Y works, below the bottom is unknown (never entered), above
  the top is air.
- **Blocks.** Classified from the jar's movement records: powder snow, scaffolding, cobwebs,
  berry bushes, fire and bubble columns are never entered; magma, campfires, pointed dripstone,
  lava cauldrons, big dripleaves and sculk sensors / shriekers are never stood on; mud (14/16),
  copper grates, moss and the like are ordinary floors; bamboo, pointed dripstone, shulker boxes
  and moving pistons are irregular obstacles. Tripwire and pressure plates are passable at a
  cost (they may fire a trap or run a farm: a way round a few blocks longer wins); a step
  down of more than half a block onto farmland or turtle eggs (it may trample them) is not
  planned.
- **Starting in a hazard.** A player inside lava, fire, a cobweb, a berry bush, a portal block
  or a bubble column (arrived through a portal, knocked into lava) plans its way out first:
  the hazard cells within 3 blocks are passable (lava like water, each node 20 ticks dearer)
  until the first node out of every hazard, and the follower does not stop the leg for the
  hazard it started in. Lava holds a player to about 0.02 blocks a tick, so two blocks of it
  still take seconds.
- **Ends.** `Goal::Near`, `Xz` and `Y` end standing on a floor when one satisfies the goal
  for at most 50 ticks more than the first swimming or climbing node that does (released in
  the water or on a ladder, the player sinks or slides off); otherwise on that node (the last
  step's `node` says which). `Goal::Block` ends exactly where asked.

## Moves

| move | what | cost (ticks) |
|---|---|---|
| `Walk` | to a cardinal neighbour, step-ups up to 0.6 (slabs, soul sand, carpets) and drops up to 0.6 | measured walk / sprint speed |
| `Diagonal` | both side columns clear **and floored** (a stray box never drops into a hole) | √2 × straight |
| `Ascend` | jump onto a block 0.6–1.0 higher, with headroom for the arc | measured standing jump |
| `Descend` | walk off an edge and fall, at most `max_fall` (3: no fall damage) or `max_water_fall` into deep water | measured fall table |
| `Parkour { gap }` | jump along an axis over 1–3 blocks on the level, onto a block one higher, or one or two lower (4 when two lower); from and onto 1×1 pillars | measured jump |
| `Swim` | in water, up, down, out onto land | measured swim speeds |
| `ClimbUp` / `ClimbDown` / `ClimbExit` | ladders and vines, also onto a ladder from above | measured climb speeds |
| `Door { block }` | through a closed wooden door, fence gate or trapdoor: right-click it, walk through (open doors are passed by plain walks; iron doors are never clicked) | walk + click |
| `DigDown` (opt-in) | dig the block under the feet and fall onto the next floor (chains: goals below the player) | `DigCost` + fall |
| staircase down (opt-in) | a `Descend` with digs: dig the neighbour column, step one block down | `DigCost` + walk |
| `Pillar` (opt-in) | tower up: jump, place a block under the feet | jump + place cost |
| dig / place (opt-in) | tunnel through blocks (`Config::with_dig`); fill one-deep holes and bridge gaps (sneak to the edge, place against the side of the floor block) (`Config::with_place`) | `DigCost`, place cost |

Costs are not guesses: `Costs::of(version)` measures them once per version by running the
physics on canonical terrain. Unknown (unloaded) blocks are never treated as air: they are
impassable, and a goal beyond them gives a partial path that ends at the loaded edge.
Lava, fire, cobwebs, berry bushes, portals, magma / campfires / cactus as floors are avoided;
a door is the thin slab along one side of its cell (1.8.9 / 1.12.2: combined from both
halves, as vanilla does); scaffolding and other shapes the planner does not model are treated
as solid.

## Gap jumps

A jump is offered only where the vanilla-exact physics lands it, checked twice:

- **Planning** reads a table (`src/jump_table/`, one file per version) measured in `ghast-physics` on canonical
  terrain: only the take-off and landing blocks exist, so the landing is a 1×1 pillar. Each
  run follows the controller's exact key policy (stand still on the take-off block, hold
  forward and maybe sprint along the axis with the yaw fixed, jump at the edge or at once,
  release the keys in the air at the tick that lands closest to the centre) from a grid of
  7,245 start states (±0.2 along the axis every 0.0025, ±0.15 across it every 0.0375, ±0.5°
  yaw every 0.25°). A mode is kept only if every start lands on the block and comes to rest
  on it without touching anything else. Where no mode lands from the whole envelope, a jump
  may still land from a *window* of it along the axis (at least 0.1 wide, every start in it
  landing): how far a run gets depends on where its last ground tick falls before the edge,
  and that depends on where it starts. Such a jump is kept with its window, and the
  controller lines up inside the window before it jumps. The measurement also tries run-ups
  of 1 to 3 plain floor blocks behind the take-off (a compound move from the run-up's first
  block, since the planner's state has no velocity); on every version so far no run-up lands
  a jump that a standing start with a window does not, so the tables hold standing jumps
  only. The planner then requires every cell the body swept
  in any of those runs, widened by 1/64 along the axis and in height (a start between grid
  points can slide a little further after the landing), to be free (no collision,
  fluid, ladder or hazard, and no fence or wall in the cell below reaching up into it), up
  to the landing nothing within 0.3 under the body (it would catch the player early), also
  under the spot one more ground tick would have reached at the jump tick (a floor there
  keeps the player running instead of jumping), and no soul sand or honey half a block
  under the feet (1.16 applies their velocity multiplier from there, even in the air), so
  along the jump the world is, to the physics, the canonical terrain. Take-off and landing
  need full-height floors with ordinary friction (no ice, slime, soul sand, slabs).
- **Before jumping**, the controller runs the jump in the physics from its actual state in
  the actual world and jumps only if that lands; otherwise it reports `Stuck` and the
  follower plans around the jump. It then replays exactly the keys of that run (ground
  ticks, jump tick, air ticks with the keys held). Coming in along the axis (within the
  envelope's lateral and yaw limits) it checks the run from the moving player first and
  jumps without stopping when that lands; otherwise it stands still on the take-off block
  and checks from there. Either check also accepts a landing that runs on onto the next
  step when the path walks on straight from the landing block.
  The player it starts from is the observation plus what the client carries from the last
  tick: on 26.x the live player state; on 1.8 – 1.16 the sprint double-tap timer and the last
  movement input, which the controller tracks by running its own keys once per tick in the
  physics (a second press of forward within 7 ticks sprints there too).

Jumps in the table (every version; some need sprinting, some jump at once from the centre;
w = only from a window of the start envelope):

| gap | one up | level | one down | two down |
|---|---|---|---|---|
| 1 | ✓ | ✓ | ✓ | ✓ |
| 2 | ✓ | ✓ | ✓ | ✓ |
| 3 | ✓ | ✓ | ✓ | ✓ |
| 4 | — | w | w | ✓ |
| 5 | — | — | — | — |

The level jump over 4 lands from 0.0150 to 0.1725 behind the take-off block's centre on
every version; one down from the centre to 0.19 behind it on 1.8.9 and from 0.005 to 0.13
behind it on the others. The physics refuses the rest, with run-ups of up to 3 blocks as
well: over 4 one up and over 5 on the level or one down no start lands; over 5 two down
lands from at most 0.0625 of the envelope (too narrow to line up in reliably), and three
down (a fall of about 4.1, beyond the default `max_fall`) is not measured.

**Diagonal jumps** (`Config::with_diagonal_jumps`, off by default: on rough terrain the
extra candidates cost planning time for little gain) land one or two blocks to the side of
the axis. The run heads straight at the landing block's centre; the start envelope lies
along and across that heading; both sides are measured. Landing blocks (along the axis,
to the side), every version unless noted:

| landing | one up | level | one down | two down |
|---|---|---|---|---|
| (1, 1) | w | ✓ | w | w |
| (2, 1) | w | ✓ | ✓ | ✓ |
| (3, 1) | ✓ | ✓ | ✓ | ✓ |
| (4, 1) | w | ✓ | ✓ | ✓ |
| (5, 1) | — | — | w (1.8.9) | w |
| (2, 2) | ✓ | ✓ | ✓ | ✓ |
| (3, 2) | w | ✓ | ✓ | ✓ |
| (4, 2) | — | — | ✓ | ✓ |
| (5, 2) | — | — | ✓ | — |

The planner offers them only from a block whose neighbours ahead, beside and diagonally
ahead (toward the landing) are not walkable. A test checks every table row in all eight
orientations of the world (the measurement runs toward +z only).

Each version's table is regenerated (after a physics or controller change) with
`GHAST_UPDATE_JUMPS=1 cargo test --release -p ghast-pathfinder --all-features --lib -- --ignored jump_table`
(`GHAST_JUMP_VERSIONS=1.8,26.4` rewrites only those files; one version takes one to three
minutes on six cores); a normal test run re-checks every entry from the centre and two
corners of the envelope, and the ignored `jumps_hold_on_a_denser_grid` checks the table
against a grid about four times denser (about 29,000 starts) measured without the margin
(`GHAST_JUMP_SIDES=axis` or `diagonal` to split it; a modern version's diagonal rows take
about five minutes). Over the 30,000-terrain sweep the
pre-jump check accepts every jump the table offers on all seven versions (`SimReport::jump_refusals`
counts the refusals).

## Mazes and unreachable goals

A* with an admissible heuristic must expand every block whose estimate is below the real
cost, and in a maze the real way is many times the straight line: the search floods the
open terrain around the maze before it goes deep. The node budget (`Config::max_nodes`,
default 250 000) covers all terrain a client loads at view distance 10 on a flat world; the
follower spreads the search over ticks (2000 nodes / 5 ms per tick by default). A search out
of nodes returns a partial path; the follower walks it and plans again, and gives up after
`max_replans` partial paths that do not get closer to the goal.

When the goal cannot be reached through the loaded terrain (a flying player, a sealed room),
the search expands everything reachable (`Search::exhausted`): the follower walks to the
reachable block closest to the goal and then fails with `NoPath`, after that single search
(for a goal high in the air: the block under it).

A goal in unloaded terrain (a long trip) ends the search at the first block it expands at the
edge of the loaded terrain, the cheapest way out toward the goal, instead of searching all the
loaded terrain: about 2,500 nodes instead of 110,000 on a flat world at view distance 10. The
follower walks there and plans the next leg with the terrain loaded meanwhile (from the leg's
end, while the player walks its last moves, so it does not stop there). If nothing has loaded
by then, it waits at the edge: it plans on as soon as a chunk column round it has loaded, and
otherwise every ten ticks, up to `max_replans` times (4.5 seconds by default) before it gives
up.

## Changes on the way

Each tick on the ground the follower re-reads the floor, feet and head blocks of the next 12
steps (three block lookups per step, more for diagonals, drops and gap jumps: a diagonal gap
jump watches the cells its measured modes sweep). When one changed since the plan (a wall filled into the
way, a gate shut, a floor dug away), it asks the planner whether the moves into and out of that
step still hold, and if not plans again before running into the change: from the end of the
move under way, which the player finishes meanwhile (from where it stands if that move broke). Moves that change blocks themselves (digs, places, doors) are left to the controller;
at most 32 such replans per goal. A player whose feet block cannot be stood in, but whose box
reaches into a neighbour that can (beside the bar of a closed fence gate, inside the gate's
cell), starts from that neighbour (`Pathfinder::start_block_in`).

## API

- `Pathfinder::new(Config)`; `plan(version, &world, from, &goal)`,
  `plan_avoiding(.., &banned_moves)`, `plan_verified(.., attempts)` (plan, simulate, plan
  around the move the simulation failed), `Pathfinder::start_block(feet_pos)`,
  `Pathfinder::start_block_in(version, &world, feet_pos)` (a neighbour the box reaches into when
  the feet block cannot be stood in).
- Incremental: `Pathfinder::search(..) -> Search` with `Search::step(&world, Budget)` (at most
  `Budget::nodes(n)` expansions, optionally `.with_time(d)`), `Search::exhausted`, and `Simulation::new(&path,
  &cfg)` with `Simulation::step(&world, ticks, time)`. Slices only pause the same algorithm:
  the results equal `plan` / `simulate` on the same world (tested).
- `Config` (`with_sprint`, `with_parkour`, `with_max_fall`, `with_swim`, `with_climb`,
  `with_dig(Some(DigCost))`, `with_place(Some(cost))`, `with_max_nodes`,
  `with_heuristic_weight`, `with_constraints(Constraints)`); `Goal::{Block, Near, Xz, Y, AnyOf,
  GetToBlock, Reach, Away, AllOf, Custom}` (see "Goals and constraints").
- `Path { steps: Vec<Step>, cost, partial, expanded, version }`; `Step { pos, feet_y, kind,
  node, dig, place }`.
- `BlockSource`: raw block states by position (`None` = unknown). Implemented for
  ghast-client's `WorldView`, the ghast-world worlds, ghast-physics' `MemoryWorld`s and
  `MemorySource` (a small all-air world for tests and examples, any version).
- `Version::ALL` (the versions of the build), `Version::block_state(name)` (a block's raw
  default state), `Version::warm_up()` (builds the block class table and the measured move
  costs now instead of in the first plan of the process, which otherwise costs a few
  milliseconds inside a tick).
- `Controller` (pure: observation in, aim + keys out; physics look-ahead for edge jumps,
  landings and never stepping off where the path does not go), `ControllerConfig`,
  `Command`, `Progress`.
- `simulate(&path, &world, &ControllerConfig) -> SimReport { outcome, ticks, reached, end,
  collisions, first_collision, max_fall, trace }`. The simulator turns in whole mouse counts
  exactly like ghast-client (a test compares it with the client's rotation).
- `Follower` (feature `client`): `goto(goal)`, `tick(&mut TickContext) -> FollowStatus`,
  `stop`, `path`, `steps_done` (how far on it), `path_changes` (another number for another
  path), `status`, `stats` (`FollowStats`: plans, replans, expanded nodes, planning
  ticks, standing ticks, joins, steps); plans (verified by default), follows, replans after
  teleports, stuck / off-path moves (that move is avoided from then on), block changes on the
  path ahead and at the end of partial paths; `retarget(goal)` changes the goal without
  stopping the walk (a moving goal). A death, a respawn or a dimension change ends the goal
  with `FollowError::Interrupted` (its coordinates were meant for the old place). In a
  vehicle, asleep or with a container window open it stands with the keys released and goes
  on when that ends (planning again after a ride); after `FollowConfig::max_busy_ticks`
  (default 600) it fails with `FollowError::Busy`. `Arrived` is reported only where the
  player stays in the goal: at the path's end, still moving, the follower runs the physics on
  with the keys released to where the player would come to rest; where that is outside the goal
  (ice, blue ice) it brakes against the motion and judges again each tick, and a player that
  slid out anyway is centred on the end block or planned again from where it stands. On a
  slippery floor the controller also lets go before the end of a straight, level run of walks
  (up to 6 blocks before it), on the tick from which the slide ends nearest the end's centre,
  and steers the slide there with single ticks of sneaking keys or braking. On ordinary floors
  neither applies: the coast ends in the goal and arrival is reported on the same tick as
  before. Planning and
  verification are spread over ticks within
  `FollowConfig::budget` (default 2000 nodes and 5 ms per tick, the controller's own time
  included) and `verify_ticks` (400 simulated ticks). It acts only through the `TickContext`:
  aim in whole mouse counts, keys, the left button for digs, `place` for places, so the tick
  model of ghast-client holds (actions before the tick's single movement packet).

## Goals and constraints

- `Goal::GetToBlock(pos)`: stand beside the block (feet or head next to one of its four sides)
  or on top of it, e.g. to open a chest.
- `Goal::reach(pos)` / `Goal::Reach { pos, range }`: the eyes (1.62 above the feet) within
  `range` (default 4.5, survival) of the block, and the version's own crosshair ray from them
  (outline shapes, as the client targets blocks) hits the block first. The planner tests the
  ray at the nodes within reach (from standing eyes, at the end block's centre), the follower
  once more where the player really stands, from the standing eyes (the player stands up once
  it arrives), or from its live, lower eyes only where a ceiling keeps it crouched (1.16.5 and
  26.x). Where the controller stopped inside its stop tolerance but off the spot the planner
  judged, the follower centres on the end block (key taps from rest, at most 40 of them) until
  the block is in sight; out of sight after that plans again. On ice one tap can move the
  player farther than the band of standing positions is wide: where no tap at the present look
  gets nearer, the follower turns (at most 45 degrees for a tap, at the client's turn rate) and
  takes one tap or two whose slides end in the band (not with `movement_only`, which leaves the
  look alone). Where that fails too and the new plan finds no other end, it fails with
  `FollowError::CannotCentre`. A
  block walled in by full cubes on all six sides answers `NoPath` at once. `Goal::is_reached`
  checks only the distance (it has no world).
- `Goal::Away { from, distance }`: at least `distance` blocks from every point of `from` (run
  away from mobs); the nearest such place wins.
- `Goal::AllOf(goals)`: all at once. An empty `AnyOf` (or an `AllOf` of two different blocks)
  answers `NoPath` without a search.
- `Goal::Custom(Arc<dyn CustomGoal>)`: `is_reached(p)` and an `estimate(p)` that must never
  exceed the straight-line distance to the nearest goal block (0 is valid but searches
  everywhere).
- `Constraints` (`Config::with_constraints`): blocks never broken (`no_break_block("chest")`),
  never stood in or on (`no_step_block("farmland")`), never placed against or replaced
  (`no_place_block`), and areas (`Area::new(a, b)`, corners included) not dug in, not stood in,
  not built in, or to stay inside (`stay_inside`). Names are resolved once per version (both
  `"chest"` and `"minecraft:chest"`; legacy versions use their own names); the search never
  compares strings. A diagonal walk does not cut over a no-step cell's corner; a gap jump may
  fly over one; blocks the path places itself may be walked on. A start on a no-step cell (or
  outside the `stay_inside` area) walks off the cheapest way first. With no constraints the
  search is unchanged (one test per node).

## Walking while planning

A plan in progress (`is_planning`) does not keep the player standing
(`FollowConfig::with_walk_while_planning`, on by default; it needs `verify`):

- While the search runs, the follower offers a part of the way the search expects: the moves
  the paths to its next node (or, while it floods a large area, to its node closest to the
  goal) agree on over two slices, within a block, the nearer half of them, plain ones only
  (walks, diagonals, steps up, swims, drops of up to 1.5 blocks; no gap jump, dig, place,
  door, ladder or pillar).
- While the finished path is checked in the simulation, it offers the part the check has
  passed.
- Every offered leg is checked on its own first, from the live player, walked to its end
  (where the player would stop if nothing follows), like any plan. Legs are extended when 4
  moves or fewer are left, so the walk does not stop between them.
- The finished, checked path replaces the leg where it passes the leg at or after the step
  the player is headed for, without releasing the keys. A path that went another way (a dead
  end the search left) is joined by a small search from the end of the move under way onto
  the path's first 48 steps (`FollowStats::joins`); without a way onto it, a new plan.
- The leg is replaced only while the player stands, swims or climbs (not in a jump), so a
  gap jump or a drop is only made as part of a checked plan.

With planning slowed down to 200 nodes and 50 simulated ticks per tick, over 1,400 rich
terrains per version: standing ticks fell by 80 % and the whole runs by 1.6 % (1.8.9 and
26.4), with the same arrivals and no new falls, hazards or replans. On the course replicas
with the default node budget the first move comes 1–2 ticks after the goal is set instead of
5–8 (long rough lane, 31-cell maze), and an unreachable goal in a 41×41-chunk world is walked
toward from the second tick instead of after 126.

## Validation

`tests/validation.rs`, for all three versions, plans on fake worlds and runs each path through
the physics with the controller, asserting the goal block is reached with no unexpected
horizontal collision and no fall damage: flat runs (straight, diagonal, no sprint), a wall
with one opening, glass corridors, staircases up, drops of up to 3, slabs / soul sand
steps, a fence row (gone around), 1- and 2-block gaps over lava (and none without parkour),
a pool (swum across; impossible without swimming), a ladder up and down a cliff, a tunnel
dug through a dirt wall, a trench filled with blocks, a goal beyond unloaded chunks
(partial path), all goal kinds, verified plans, and 96 fixed random rough terrains
(heights 0–3 per block, slabs, soul sand, holes). An ignored proptest fuzzes more terrains,
64 per enabled version (1.8.9 to 26.4) on average:
`cargo test --release -p ghast-pathfinder -- --ignored`.

`tests/parkour.rs`: trenches 1, 2 and 3 wide (4 deep, no way around), one up and one down,
up onto a one-wide ledge and down again, stepping stones (1×1 pillars over lava) with gaps of
1, 2, 3 and one up, all four directions, a jump between the glass walls of a closed corridor,
a superflat ditch (jumped, not climbed through), and the jumps that must not happen: 4 wide,
4 wide and one up, under a low ceiling, without the option.

`tests/maze.rs` and the follower's unit tests: generated perfect mazes 15, 31 and 63 blocks
wide (corner to corner, and from outside to the centre, whose way is 3–6 times the straight
line), one-shot and in 2000-node slices (the same path), run in the physics; a 127-block maze
in terrain loaded at view distance 10 driven by the `Follower` itself through a simulated
client; a sealed cell and a goal in the air (one search, then `NoPath` at the closest
block); a node budget far too small (ends instead of wandering).

## Performance

`cargo bench -p ghast-pathfinder` (x86_64 WSL, release, 1.8.9, 2026-11-06):

| case | steps | nodes | plan | simulate |
|---|---|---|---|---|
| flat, 100 blocks straight | 101 | 100 | 0.28 ms | 2.2 ms (359 ticks) |
| flat, 50 × 50 diagonal (~71 blocks) | 51 | 50 | 0.12 ms | 2.0 ms (254 ticks) |
| rolling terrain with a long wall, 80 × 60 (detour) | 193 | 27,091 | 57 ms | 24 ms (1,708 ticks) |

About 400–480 k nodes/s. The controller costs ~6–14 µs per tick (physics look-ahead
included).

Per game tick with the follower's default budget (2000 nodes, 5 ms; verification 400
simulated ticks, 5 ms):

| case | search | verification |
|---|---|---|
| flat, 100 blocks straight | 1 tick, 0.34 ms | 1 tick, 2.1 ms |
| flat, ~71-block diagonal | 1 tick, 0.22 ms | 1 tick, 2.3 ms |
| rolling terrain detour (27,091 nodes) | 14 ticks, worst 4.6 ms (a 2000-node slice: 3.7 ms) | 5 ticks, worst 5.3 ms |

So the longest planning work in one tick stays near 5 ms (the clock is read every 64 nodes /
16 simulated ticks); the detour took ~19 ticks (~1 s) of standing still before the bot moved,
which walking while planning now spends walking.

Mazes, driven by the `Follower` with the default budget (x86_64 WSL, release, 1.8.9,
2026-11-07; the bot stands still while it plans):

| maze, loaded terrain | nodes | planned in | worst tick |
|---|---|---|---|
| 31 blocks, view distance 6 | ~12 k | 3 ticks | 5.1 ms |
| 63 blocks, view distance 6 | ~40 k | 19 ticks | 5.2 ms |
| 127 blocks, view distance 10 | ~110 k | 67 ticks | 6.1 ms |

Before this release the last one ran out of its 100 000 nodes and followed partial paths into
dead ends next to the goal.

## Live check

1.8 lab (Paper 1.8.8 + Grim 2.3.73, local, 2026-11-06): the `goto` example of the `ghast`
crate (`--features ext,pathfinder`) walked the test pad's step-up course, wall, fence,
water pool, soul sand, slime, ice and random points: 36 legs in 5 min (with
`--grim-compat`) and 27 legs in 3 min (without), **0 Grim flags, 0 setbacks**. A later run
added a pocket of walls built with `/fill` (a ~60-block way out, 931 nodes) planned with 250
nodes per tick: planned in 4 ticks standing still, then walked out; 23 legs in 3 min, 0 Grim
flags.

Gap jumps and mazes (1.8 lab, Paper 1.8.8 + Grim 2.3.73, local, 2026-11-07,
`lab/pathfinder-course.sh` + `ghast-ext`'s `lab_course` example, vanilla step behaviour):
a closed corridor with trenches 1, 2 and 3 wide (3 deep), a gap one up and one down, and
stepping stones on 1×1 pillars (gaps 2, 1, 3, 2 up, 1 down, 2), run east and west; a
31-block maze (centre, out, centre again); then `Bot::follow_path` after an armor stand moved
through the maze every 15 s, once hanging out of reach in the air (the bot waited under it
after one search). Five sessions, 27 legs, **0 failed, 0 Grim flags, 0 setbacks**; the
corridor takes ~15 s each way.

The same course on the 1.12 lab (Paper 1.12.2 + Grim 2.3.73, local, 2026-11-07, `GhastBot12`,
`... lab_course ... 1.12.2`): two sessions, 16 legs (the corridor 5 times each way, the maze
three times) and `follow_path` after the armor stand, **0 failed, 0 Grim flags, 0 setbacks**.

26.1 lab (Paper 26.1.2 + Grim 2.3.74, local, 2026-11-12, `GhastBot12`,
`lab/pathfinder-course.sh 26.1 build`, `... lab_course -- 127.0.0.1 25626 GhastBot12 640 2 26.1`):
the corridor twice each way (16–17 s per leg), the maze centre, out and back in, then 150 s of
`follow_path` after the armor stand: **7 of 7 legs ok, 0 Grim flags, 0 setbacks**.

The same session on 2026-11-12 on the 1.8 (Paper 1.8.8 + Grim 2.3.73), 1.12 (Paper 1.12.2 +
Grim 2.3.73) and 1.16 (Paper 1.16.5 + Grim 2.3.73) labs: 7 of 7 legs each, 0 Grim flags, 0
setbacks; corridor legs 15.1–15.6 s (1.8), 16.1–16.4 s (1.12), 16.2–16.4 s (1.16), maze legs
27.5–34.2 s on all four versions.

26.3 lab (Paper 26.3 build 263 + Grim 2.3.74, local, 2026-11-27): the pathfinder course,
0 Grim flags.

## Known limits

- Rough terrain: the deterministic sweep of 30,000 random terrains per version
  (`sweep_random_terrain` in `tests/validation.rs`, ignored by default, one version per run)
  ends `Arrived` on all of them on every version; before 0.6.1 about 1 in 850 runs ended
  `Stuck` / `OffPath`. This is a sample, not a proof: a run the controller cannot finish
  still reports `Stuck` / `OffPath`, and `plan_verified` and the follower plan around it.
- Gap jumps go along the four axes (diagonal ones only with `Config::diagonal_jumps`),
  from and onto full-height floors with ordinary friction, never under a ceiling lower
  than the jump's arc; sprint jumps need food above 6 (a hungry player takes a
  walking mode where one lands, otherwise the controller reports `Stuck` and the follower
  plans around the jump).
- Trapdoors are opened only for walks through them (not as hatches over ladders), and only
  where the opened trapdoor is not across the way. Not modelled: entities in the way,
  flight, boats,
  1.16 sprint-swimming, speed / slowness effects in the costs (routes stay vanilla's; the
  gap-jump table is switched off under them).
- Digging, placing and door clicks are validated in the simulation and in a simulated client
  that acts through its crosshair. Places are sent only once the new block's cell is clear
  of the player's box (towering: when the feet, as the server has them, are above it), so
  ghast-client's placed-block prediction puts the block into the client's world at once
  (full single-state blocks such as dirt, cobblestone, stone, planks, logs; 26.x rolls a
  refused place back): the bot lands on its own tower without waiting for the server. With
  a block the client does not predict, towering needs the server's answer within about 7
  ticks of the jump.
- Tools and blocks come from the hotbar only (the main inventory needs window clicks; move
  what the bot needs into the hotbar first). With digging on, each plan prices a dig at the
  break ticks of the hotbar's best tool for that block (vanilla's destroy progress through
  ghast-client, assuming the player stands on the ground out of water; each block state is
  priced when the search first meets it), and the follower selects that slot the tick before
  the dig starts, never during one, and does not switch back afterwards
  (`FollowConfig::with_tools(false)` digs with the held item at the linear `DigCost`
  estimate). Each new block's dig starts no sooner after the last finish than a player
  holding the button would start it (vanilla's 5-tick hit delay; anticheats flag sooner
  starts). A block the server keeps putting back is given up on the third try and the path
  planned around it. A step's job limit grows with its planned break ticks. Without a
  client, `Search::with_dig_ticks` takes break ticks per raw state. With placing on, a plan
  places at most as many blocks as the hotbar holds to build with
  (`Search::with_place_budget`; the count follows each node's way from the start, an
  approximation): a held plain full cube first, then the stacks named by
  `FollowConfig::with_throwaway` (default `FollowConfig::THROWAWAY`: cobblestone, dirt,
  netherrack, stone, deepslate, planks, ...; never falling, opening or hazardous blocks), in
  slot order. The follower selects the stack the tick before it places, takes the next one
  when a stack runs out, and plans again without placing when none is left; it never clicks
  with an item that places no block. The block should be one the client predicts (the full
  single-state cubes above), see the towering note.
- A dig or place the server refuses (a protected region: the block comes back, the placed
  block never shows up) is tried twice per block and goal; the third time the move that needs
  it is avoided and the path planned again (`FollowStats::refused`). Places go only into
  blocks vanilla replaces (air, grass, ferns, dead bushes, one snow layer, ...), never into
  torches, flowers, crops, rails or signs.

Licensed under MIT OR Apache-2.0.
