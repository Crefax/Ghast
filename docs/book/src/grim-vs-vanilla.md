# Grim and vanilla

[Grim](https://github.com/GrimAnticheat/Grim) is an open-source anticheat that predicts the
vanilla client's movement and compares it with the packets a player sends. ghast's target is the
vanilla client, not an anticheat: where the two disagree, **the library keeps the vanilla
behaviour by default** and documents the case. ghast's lab sessions (local Paper servers with
Grim; `lab/README.md`) run at 0 flags per version; the cases below are the situations found where
Grim flags the *vanilla* client too. Grim's support for 26.4 and 26.4.1 is still alpha (December
2026), so none of these cases has been checked there.

## How a case is established

A case is listed only when it is proven that the real client sends the same packets:

1. the flagged session is recorded (`Client::record`), or the scene is written as an oracle
   scenario;
2. the oracle replays it through the vanilla client of that version (`oracle/run.sh replay
   --in`, see [the oracle chapter](oracle.md)) and through ghast's engine;
3. the packets match bit for bit — positions, rotations, ground flags, order.

Then the flag is Grim's prediction differing from the vanilla client, not ghast's. Each case in
the `ghast-client` README ("Grim compatibility") names its oracle scenarios and tests.

## The cases

| # | versions | situation | Grim | what to do |
|---|---|---|---|---|
| 1 | 1.8.9, 1.16.5 (seen in the lab) | a landing step-up onto a 1/8-higher block (soul sand → grass) that moves less than the 0.03 resend threshold: vanilla sends only look / on-ground | Simulation setback | `Client::force_step_position(true)` (not vanilla) sends the position; 0 setbacks in the lab |
| 2 | 1.16.5 | walking on slime (on-ground alternates every tick) | GroundSpoof | avoid walking on slime |
| 3 | 26.2, 26.3 | an idle fall onto slime whose landing moves less than the threshold | Simulation ≈ 0.0417 | do not stand still through a long slime bounce |
| 4 | 1.8.9, 1.12.2 | a use restarted by the held right button in the tick it finished: the client ends it when the server's slot update arrives | NoSlow | release the button for one tick on the finish event |
| 5 | 26.x | a dismount that places the player above the ground next to the mount | Simulation 0.0046 | none while staying vanilla |
| 6 | 26.x | a strider stepping from a one-deep lava pool up onto grass | Simulation | none while staying vanilla |
| 7 | 1.16.5 | getting off a floating boat onto its top: the server's teleport loop | (0 flags, 21 teleports) | step off sideways |
| 8 | 1.8.9 | a dismount above the ground on or beside the mount | Simulation 0.0046 | none while staying vanilla |
| 9 | 1.12.2 | getting off a minecart: the first free tick after the server's placement | Simulation 0.15 | none while staying vanilla |
| 10 | 1.8.9, 1.12.2, 1.16.5 | boarding a mount the server is moving | Simulation, vehicle setback | none while staying vanilla |
| 11 | 26.x | boarding a mount the server moves | Simulation, AimModulo360 | none while staying vanilla |
| 12 | 1.8.9 | signing a book: vanilla writes each page as a bare JSON string | an exception in Grim's ExploitB (no flag) | none needed |
| 13 | 1.8.9 | a slow first position: the terrain screen's keep-alive with id 0 every 20th tick | BadPacketsO | `Client::terrain_screen_keep_alive(false)` (not vanilla) |
| 14 | 1.8.9 | items the server gives while a container is open stay unknown to Grim; after the close, a click on such a slot makes it resend the whole inventory ~5 ticks later, which ends an item use started in between (client and server agree; a vanilla client is hit the same way) | a cancelled use (no flag) | check the food / item count after a use and retry it (as AutoEat does) |
| 15 | 1.12.1, 1.12.2 | a dig started right after a place while standing still: vanilla sends no movement packet in a tick where nothing changed, and Grim adds the block to its own world only at the next one (or once the client has answered its confirmation of the server's block update) | AirLiquidBreak (`block=air`) | turn or move in the tick of the place (one look packet is enough); waiting two ticks before the dig also gave 0 flags in the lab |

Grim versions, exact values and lab conditions are in the `ghast-client` README; they change
with Grim releases.

## Opt-in deviations

Two switches trade vanilla behaviour for fewer flags, both **off by default** because they are
not what the vanilla client does:

- `Client::force_step_position(true)` (or `force_step_position_mode` with a narrower rule such
  as `ForceStepPosition::StepUpOnly`): case 1.
- `Client::terrain_screen_keep_alive(false)`: case 13.

A third, `Client::entity_push(false)`, keeps entity tracking without the client-side entity
pushes; also not vanilla. Most other cases are best handled in the behaviour (avoid the scene,
or add one tick of ordinary input), which keeps every packet vanilla.
