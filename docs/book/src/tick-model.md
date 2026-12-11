# The tick model

Anticheats do not judge a bot by what it means to do; they judge the packets, in order, against
a simulation of the vanilla client. So the order in which ghast writes packets inside a tick is
not an implementation detail: it is the vanilla client's order, taken from
`MinecraftClient.tick` and checked against packet traces of the real client.

## One tick

1. **Inbound packets are applied on arrival**, like vanilla's per-frame task queue that runs
   before each tick. Keep-alives, teleports and window confirms are answered at once. A
   keep-alive's answer goes ahead of replies still pending from earlier packets of the same read
   (vanilla answers keep-alives on its network thread, the rest on the game thread's next
   frame). Before a tick the loop also drains whatever the socket already holds.
2. **`Behavior::tick(ctx)` runs** (`start` first, on the first tick). **Actions** — `chat`,
   `select_slot`, `place`, `dig`, `attack`, clicks, `swing`, `respawn` — are written
   **immediately, in call order**. `set_aim`, `set_controls`, `set_buttons` and `set_flying`
   only record intent.
3. **The client's own tick**, in vanilla's order: the rotation step (vanilla turns at frame
   time; only on ticks the behaviour aimed, in whole mouse counts) → held-slot sync → key
   processing (held buttons and queued presses, picking with the turned look) → `set_flying`'s
   abilities → the movement step (`ghast-physics`) → the sprint and sneak entity actions →
   **exactly one** movement packet (`flying` / `position` / `look` / `position_look`, chosen as
   vanilla chooses it: moved more than 0.03, turned, or the periodic position refresh).

## Why actions precede movement

Because step 2 writes before step 3, **the server judges this tick's actions with the
previous tick's sent pose**. A dig or place is checked against where the server believes the
player stands and looks — the pose of the last movement packet — not against the look the
behaviour is turning to in this tick.

So a behaviour **aims first and acts on a later tick**:

- tick *n*: `set_aim(yaw, pitch)` toward the block; the rotation step turns (a few degrees per
  tick, whole mouse counts) and this tick's movement packet carries the new look;
- tick *n + k*: once `ctx.sent()` (the pose the server has) looks at the block, `dig` / `place`.

`ctx.pose()` is the client's pose at the start of the tick; `ctx.sent()` is the last pose
written to the server. The crosshair checks of `dig` and `place` use the sent pose for exactly
this reason. `ghast-ext`'s helpers follow this rule for you.

Two consequences that look surprising at first:

- The turn is **held for one tick** when it would take the crosshair off a block the behaviour
  dug or placed in that tick (`Client::hold_turn_on_action`, on by default): anticheats re-check
  a dig / place with the look of the movement packet that follows it, and a player holds the
  mouse still on the clicked block anyway.
- **Exactly one movement packet per tick**, never a burst: the tick schedule skips missed ticks
  after a stall instead of catching up (a burst trips timer checks).

## Rotation in mouse counts

Vanilla turns the player by `mouse delta × sensitivity factor`, so every real rotation is an
integer multiple of a sensitivity-dependent step (the "GCD" anticheats check). ghast turns in
whole mouse counts with Java `float` arithmetic reproduced exactly (`ghast_physics::rotation`),
at most a configurable number of degrees per tick (`Client::turn_rate`, default 14° yaw and
10.5° pitch; `TickContext::set_turn_rate`).

## When the behaviour runs

The behaviour only runs once the player has its first position from the server and its chunk
column is loaded (vanilla does not tick a player outside a loaded column). Nothing is sent before
the first position, except 1.8.9's terrain-screen keep-alive (see
[Grim and vanilla](grim-vs-vanilla.md), case 13).

**Silent-server guard:** after 1.5 s without inbound bytes (`Client::silent_hold`) the behaviour
is frozen — keys released, events kept — while the vanilla movement packet continues; it
resumes when data arrives. A dead proxy would otherwise turn unanswered digs into reverts.
The server's movement check allows only about 10 blocks for everything a stalled client sends,
so a sprinting bot can still be set back within the 1.5 s: the opt-in `Client::silent_budget`
(about 6 blocks) releases the movement keys earlier, once the bot has moved that far since the
server's last packet, and lets the behaviour run on. After the read timeout (30 s, vanilla's) the session ends with `ClientError::Timeout`.

## Testing a behaviour against the order

The engine has no I/O and no clock, so the tick order is unit-tested without a socket
(`crates/ghast-client/src/engine/tests/`). `Client::record(path)` writes a movement recording in
the oracle's replay format, which the vanilla client can replay (see
[the oracle chapter](oracle.md)). `crates/ghast-client/PARITY.md` describes the behaviour
contract member by member and the trace replays that check it packet for packet.
