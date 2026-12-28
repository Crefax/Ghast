# Plugins

> **Experimental.** The plugin API (feature `plugins`) and the ready-made plugins in
> `ghast-plugins` may change in any release before 1.0. Everything else in this guide follows
> the normal versioning rules.

A bot built with `ghast::ext` has one *main task*: the async closure you give `Ext::new`. A
**plugin** is a reusable part of a bot that runs next to it: eating when hungry, showing the
bot in a browser, answering a chat command. Each plugin gets its own task every session, can
offer methods that other code calls, can send and receive typed events, and can watch every
tick read-only.

When two parts of a bot want to drive the player at the same time (the main task walks, a
plugin wants to eat), they share the player's controls through **leases**: whoever holds a
control drives it, the others wait or ask the holder to give way at a safe moment. The rules
are at the end of this chapter.

## Installing a plugin

Turn on the facade's `plugins` feature (it implies `ext`):

```toml
[dependencies]
ghast = { version = "0.9", features = ["plugins"] }
tokio = { version = "1", features = ["rt", "macros"] }
```

and install plugins on the `Ext` with `plugin`, in any order:

```rust,no_run
use ghast::ext::Ext;
use ghast::plugins::AutoEat;
use ghast::{Account, Client, GameVersion};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut bot = Ext::new(|bot| async move {
        bot.chat("hello");
        bot.wait_ticks(20 * 60 * 10).await; // the main task: ten idle minutes
        Ok(())
    })
    .plugin(AutoEat::new());
    bot.check_plugins()?; // optional: dependencies and settings, before connecting

    let client = Client::new("localhost:25565".parse()?, GameVersion::V1_8_9, Account::offline("Bot")?);
    client.run(&mut bot).await?;
    Ok(())
}
```

Each session (and again after a reconnect) every plugin's task starts before the main task. A
plugin whose task fails or panics is logged and stopped for the rest of that session; its
controls are released and the main task and the other plugins go on. A task that ends with
`Error::Disconnected` (the session ended under it) has not failed: it is not logged as one.
Plugins do not keep a
session open: with `WhenDone::Disconnect` the session ends when the main task ends, whatever
the plugins are doing.

With the `viewer` feature too, the bot screen is a plugin: `.plugin(viewer.clone())` instead
of wrapping the bot with `Viewer::watch`. It then shows the path the bot walks with `goto` or
`follow_path` and its goal, too (`ViewerConfig::walks(false)` switches that off). Any plugin can read the
same with `bot.walk()`.

## Using one: AutoEat

`AutoEat` eats when the food level gets low. When it decides to eat, it takes all of the
player's controls for the few seconds the meal lasts (eating slows the player, so it never
eats on the move), holds the best food, eats, selects the hotbar slot that was selected
before and gives the controls back (if it had to look up, away from a block a right click
would use, it turns back first). A walk of the main task
stops at its next safe moment, waits, and goes on from where the bot stands.

What it does by default:

- it eats as soon as the most nourishing food it may eat fits without waste, and at a food
  level of 14 at the latest (`start_at` changes that);
- it never eats rotten flesh, spider eyes, raw chicken and other food that hurts, and keeps
  golden apples for low health (`allow` / `deny` change the lists);
- it asks the main task to give way at its next safe moment and never takes the controls by
  force (priority HIGH, see below); at 10 health or less (`low_health`) it insists (priority
  URGENT) and eats at any food level below 20;
- it only starts while the player stands on the ground, out of water and off ladders: letting
  go of the keys in a lake or on a ladder is worse than hunger;
- it does not eat while a window is open (a chest the main task is filling), except at low
  health: then it puts the cursor's stack back, closes the window and eats.

Other code reaches it with `bot.get::<AutoEat>()` (pause it while trading, force a meal) and
hears what it did through its events:

```rust,no_run
use ghast::ext::pathfinder::Goal;
use ghast::ext::{Error, Ext};
use ghast::plugins::AutoEat;
use ghast::plugins::auto_eat::AutoEatEvent;

let bot = Ext::new(|bot| async move {
    // A task of the main task that reports every meal.
    let reporter = bot.clone();
    let _log = bot.spawn(async move {
        let mut events = reporter.subscribe::<AutoEatEvent>();
        while let Some(ev) = events.recv().await {
            if let AutoEatEvent::Ate { item, food } = ev {
                println!("ate {item}, food level {food}");
            }
        }
    });

    // A long walk: AutoEat interrupts it when hungry, then the walk goes on by itself.
    match bot.goto(Goal::Xz { x: 200, z: -40 }).await {
        Ok(()) | Err(Error::NoPath) => {}
        Err(e) => return Err(e),
    }

    // Not while trading.
    if let Some(eat) = bot.get::<AutoEat>() {
        eat.pause();
        // ... trade ...
        eat.resume();
    }
    Ok(())
})
.plugin(AutoEat::new().low_health(8.0).deny("cookie"));
```

The `auto_eat` example (`crates/ghast/examples/auto_eat.rs`) walks back and forth between two
points with AutoEat and the viewer installed.

## Writing a plugin

A plugin is a value of a type that implements `Plugin`. Only `name` is required; every other
method has a default, so you write only the parts you need.

### 1. The type and its task

```rust,no_run
use std::sync::Arc;
use ghast::ext::{Bot, Error, Plugin};

struct Greeter;

impl Plugin for Greeter {
    fn name(&self) -> &str {
        "greeter"
    }

    // Called once per session, before the main task; its `Bot` acts for this plugin.
    async fn run(self: Arc<Self>, bot: Bot) -> Result<(), Error> {
        bot.wait_ticks(40).await;
        bot.chat("hello");
        Ok(())
    }
}
```

`run` takes the plugin as `Arc<Self>`: the same value is shared by its task, the executor and
every `bot.get` caller, so state that changes belongs in atomics or behind a `Mutex`. The
future `run` returns must be `Send`: do not hold a `MutexGuard` (or an `Rc`) across an
`.await`. If you do, the compiler reports that the future returned by `run` "cannot be sent
between threads safely" and points at the value.

Other optional methods:

- `interests()`: the packet groups the plugin needs (joined with the main task's; see
  [Interests and lazy decoding](interests.md)). A plugin that looks for players asks for
  `Interests::ENTITIES`.
- `raw_packets(version)`: packet ids to copy undecoded (joined with the others).
- `priority()`: the priority of the plugin's leases (default NORMAL).
- `stop(reason)`: called once when the session ends.
- `configuration_dialog(dialog)`: answer a server dialog in the configuration state (26.1+).

### 2. Service methods and typed events

A plugin's `pub` methods are its service: other code finds the plugin by type with
`bot.get::<P>()`, which returns `Option<Arc<P>>`. To tell others what happened, a plugin sends
a value of its own type with `bot.emit(value)`; every `bot.subscribe::<T>()` made before
receives it, in the order of the emits. The type must be `Clone + Send + 'static`. A
subscription buffers until it is read and ends with the session.

Service methods run on whatever task or thread calls them, without a `Bot` of their own. To
wake the plugin's own task they use a `Notify` kept in the plugin. The same `Notify` can also
be raised by the bot itself: `bot.watch(&notify, changes)` raises it whenever one of the listed
kinds of change (health, inventory, held slot, window, death, respawn, game mode, sleep,
teleport) happens in a tick. So one `wait` covers "a command came, something I care about
changed, or n ticks passed", and nothing is copied per event.

```rust,no_run
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use ghast::ext::{Bot, Changes, Error, Notify, Plugin};

/// Sent when the health falls below 6.
#[derive(Clone, Debug)]
pub struct LowHealth {
    pub health: f32,
}

#[derive(Default)]
pub struct Alarm {
    muted: AtomicBool,
    wake: Notify,
}

impl Alarm {
    /// The service: `bot.get::<Alarm>().unwrap().mute(true)`.
    pub fn mute(&self, on: bool) {
        self.muted.store(on, Ordering::Relaxed);
        self.wake.notify(); // the task's wait returns Changes::NOTIFIED
    }
}

impl Plugin for Alarm {
    fn name(&self) -> &str {
        "alarm"
    }

    async fn run(self: Arc<Self>, bot: Bot) -> Result<(), Error> {
        // Watches belong to a session: set them at the start of `run`.
        bot.watch(&self.wake, Changes::HEALTH);
        let mut last = bot.health().health;
        loop {
            // A health change, a service call, or five seconds. Once the session has ended
            // the wait fails with Error::Disconnected, and `?` ends the task normally.
            let why = self.wake.wait(&bot, Some(100)).await?;
            let health = bot.health().health;
            // HEALTH is raised on every change of health or food, also when they rise:
            // compare with the last value to see a hurt.
            let hurt = health < last;
            last = health;
            if why.contains(Changes::HEALTH)
                && hurt
                && health < 6.0
                && !bot.is_dead()
                && !self.muted.load(Ordering::Relaxed)
            {
                bot.emit(LowHealth { health });
            }
        }
    }
}
```

A `Notify` remembers what was raised until the next `wait`, so nothing is lost while the task
is busy. It is for one waiting task: give each waiting task its own. `wait` gives
`Ok(Changes::NONE)` when only the ticks passed, and fails with `Error::Disconnected` once the
session has ended; the host treats a plugin task that returns `Error::Disconnected` as a normal
end, not as a failed plugin, so `?` is all a plugin needs.

### 3. Dependencies

A plugin that needs another one says so in `check`, which runs before each session and in
`Ext::check_plugins`. A failed check ends the session at its first tick with `Error::Plugin`,
before the main task runs; two plugins of the same type are refused the same way.

```rust,no_run
# use std::sync::Arc;
# use ghast::ext::{Bot, Error, Plugin};
# #[derive(Clone, Debug)] pub struct LowHealth { pub health: f32 }
# #[derive(Default)] pub struct Alarm;
# impl Plugin for Alarm { fn name(&self) -> &str { "alarm" } }
use ghast::ext::{CheckError, Installed};

struct CallForHelp;

impl Plugin for CallForHelp {
    fn name(&self) -> &str {
        "call-for-help"
    }

    fn check(&self, installed: &Installed<'_>) -> Result<(), CheckError> {
        installed.require::<Alarm>()?; // CheckError::Missing("...Alarm")
        Ok(())
    }

    async fn run(self: Arc<Self>, bot: Bot) -> Result<(), Error> {
        let mut low = bot.subscribe::<LowHealth>();
        while let Some(l) = low.recv().await {
            bot.chat(format!("help, {:.0} health left", l.health));
        }
        Ok(())
    }
}
```

`CheckError::other("...")` reports anything else, such as a bad setting.

### 4. Observers: `after_tick`

A plugin that only watches (a recorder, a map, statistics) needs no task: `after_tick` is
called after every tick's movement step with a read-only view of the tick. It must be quick,
and it cannot act. A panic in it is logged and turns it off for the rest of the session.

```rust,no_run
use std::sync::Mutex;
use ghast::TickView;
use ghast::ext::Plugin;

/// The distance walked, measured on the ground.
#[derive(Default)]
struct Odometer {
    state: Mutex<(Option<(f64, f64)>, f64)>,
}

impl Plugin for Odometer {
    fn name(&self) -> &str {
        "odometer"
    }

    fn after_tick(&self, view: &TickView<'_>) {
        let p = view.pose();
        let mut s = self.state.lock().unwrap();
        if let Some((x, z)) = s.0 {
            s.1 += ((p.pos.x - x).powi(2) + (p.pos.z - z).powi(2)).sqrt();
        }
        s.0 = Some((p.pos.x, p.pos.z));
    }
}
```

### 5. Driving the player: a lease

A plugin that moves, turns, uses items or clicks takes a lease on what it drives, and calls a
checkpoint at every moment when it could stop:

```rust,no_run
use ghast::Vec3;
use ghast::ext::{Bot, Control, Error, Resume, turn_toward, yaw_pitch};

async fn turn_to(bot: &Bot, target: Vec3) -> Result<(), Error> {
    let lease = bot.acquire(Control::LOOK).await?; // waits while someone else holds the look
    for _ in 0..40 {
        // Safe: nothing is half done between two ticks of a turn. If someone with a higher
        // priority asked for the look, they get it here, and this waits until it is back.
        if lease.checkpoint(true).await? == Resume::Regained {
            return Ok(()); // the bot was turned by someone else meanwhile: start over later
        }
        let done = lease
            .with(move |ctx| {
                let (yaw, pitch) = yaw_pitch(ctx.eyes(ctx.pose()), target);
                // One tick of the turn; true once the server has the final look.
                turn_toward(ctx, yaw, pitch)
            })
            .await;
        match done {
            Ok(true) => return Ok(()),
            Ok(false) | Err(Error::ControlLost) => bot.next_tick().await,
            Err(e) => return Err(e),
        }
    }
    Ok(()) // the lease is dropped here: the look is free again
}
```

`turn_toward(ctx, yaw, pitch)` is one tick of the turn `bot.look` makes: it sets the aim and
says whether the look has arrived (the turn is planned out and the server has the final look).
It is a plain function of the tick context, so it works the same in `lease.with` and in
`bot.with`; with `yaw_pitch` it turns toward a point.

The helpers (`look_at`, `dig`, `goto`, ...) take their own leases at the handle's priority, so
a plugin can also simply call them: inside one owner, leases nest and are granted at once.

The `plugin_template` example (`crates/ghast/examples/plugin_template.rs`) is a complete plugin
to copy: it looks at the nearest player from time to time with a lease, gives way to the main
task, and has a service method, a typed event and a `Notify` with a watch. Run it with
`cargo run -p ghast --features plugins --example plugin_template -- --host ... --version 1.8.9`.

## Controls and leases

### Owners and controls

The main task and each plugin are **owners**. A `Bot` handle carries its owner: clones of it
and tasks started with `bot.spawn` act for the same owner. The player's controls come in four
parts:

| `Control` | what |
|---|---|
| `MOVE` | the movement keys: walk, jump, sneak, sprint |
| `LOOK` | the aim (yaw and pitch) |
| `HANDS` | the mouse buttons, the held slot, swings, using items, digging and placing |
| `WINDOW` | inventory windows: clicks, opening and closing containers |

`bot.acquire(controls)` returns a `Lease` on them. While an owner holds a lease, its
`lease.with(...)` closures reach the game; others wait.

### Priorities

`Priority::LOW`, `NORMAL` (the main task's and a plugin's default), `HIGH` and `URGENT`. A plugin
sets its own with `Plugin::priority`; `bot.with_priority(p)` gives a handle whose leases (also
those of the helpers called through it) use another one.

### What each helper takes

Every helper of `ghast::ext` takes the controls it uses for as long as it runs:

| helpers | controls |
|---|---|
| `look`, `look_at`, `look_at_block` | LOOK |
| `dig` / `dig_with`, `place`, `activate_block`, `attack`, `interact`, `fill_bucket` | LOOK, HANDS (`dig_with` from the inventory: also WINDOW) |
| `consume`, `right_click`, `drop_held`, `cast`, `reel_in`, `boost`, `equip`, `equip_for_block` | HANDS (equipping from the main inventory: also WINDOW) |
| `click`, `close_window`, `stow_cursor`, `swap_to_hotbar`, `drop_slot`, `move_items`, `put_item`, `toss`, `deposit`, `withdraw`, sign and bed screens | WINDOW (`edit_book`: also HANDS) |
| `open_container` | LOOK, HANDS, WINDOW; WINDOW stays taken until the container is closed |
| `walk_straight_to`, `follow_straight` | MOVE, LOOK |
| `goto*`, `follow_path*` | MOVE, LOOK; HANDS only when the path may click doors, dig or place (`Config::with_doors(false)` and no digging or placing leave the hands free) |
| `mount` | MOVE, LOOK, HANDS |
| `dismount` | MOVE, HANDS; `ride_jump` / `dash`: MOVE |

When a helper is interrupted it goes on by itself once the controls are back: a dig or a short
helper starts over, a walk plans again from where the bot stands.

### The rules

1. **Leases arbitrate between owners only.** Inside one owner they nest and are granted at
   once; two tasks of one owner that aim in the same tick override each other (the last
   `set_aim` wins), as without plugins. A lease gets all its controls at once or none.
2. **Waiters are served by priority, then by arrival.** A waiter reserves its controls: a later
   waiter that shares one is not served before it, even if its own controls are free.
3. **A higher priority asks; it does not take.** A waiter with a higher priority than the holder
   asks it to give way. The holder gives the controls away at its next **safe checkpoint**
   (`lease.checkpoint(true)`: a moment when nothing is half done, such as standing still, no
   dig in progress, no click in flight) and waits there to get them back. An equal or lower
   priority waits until the holder drops its lease.
4. **Only URGENT forces.** If the holder ignores an URGENT ask for `Ext::yield_limit` ticks
   (default 40, two seconds), the controls are taken anyway. HIGH and below never force, so a
   holder that never reaches a safe checkpoint (a swim, a ladder, a long bridge) can only be
   interrupted by URGENT. Use URGENT for what cannot wait: eating at low health, fleeing.
5. **No deadlock.** If the holder itself waits for more controls, every owner that started
   waiting before it asks it to give way, and that ask may force after the limit. Before
   asking for more controls, pass a safe checkpoint when nothing is half done; then nothing is
   taken by force.
6. **A safe checkpoint speaks for the whole owner.** Giving way gives away every lease of that
   owner that shares a control, also another task's in the middle of its work. Let one task of
   an owner drive at a time.
7. **After a loss, re-plan.** A lease that lost its controls refuses its closures
   (`Error::ControlLost`) until its holder calls a checkpoint, which waits for the controls and
   answers `Resume::Regained`. The world may have changed meanwhile: plan again from where the
   bot stands.
8. **Release your own keys.** The hand-over itself releases the keys and buttons of the moved
   controls, so the next owner starts clean. Dropping a lease does not: release what you
   pressed (and select back a slot you changed) through the lease before you drop it, also on
   error paths.
9. **Fire-and-forget calls wait their turn.** `bot.set_controls`, `bot.activate_item` and
   `bot.select_slot` made without a lease while another owner holds that control are applied
   once it is free (the latest value wins). Values an owner set inside its own lease never come
   back later. `bot.swing` and `bot.left_click` are dropped while another owner holds the
   hands. Raw `bot.with` / `bot.act` closures are not arbitrated: inside a plugin, write
   through a lease (debug builds warn once when a raw closure writes to a control another owner
   holds).
10. **Open windows.** An open container keeps WINDOW for the owner that opened it until it is
    closed. An URGENT owner gets it at the first tick with an empty cursor and no click in
    flight; whoever takes WINDOW from another owner calls `bot.stow_cursor()` before closing
    the window, or the game throws the cursor's stack on the ground. The owner that had the
    window then sees it closed, as if the server had closed it.

Waiting for a lease or at a checkpoint fails with `Error::Disconnected` when the session ends,
and with `Error::Died` / `Error::Teleported` when the player dies or is teleported meanwhile;
nothing hangs. `Notify::wait` fails with `Error::Disconnected` too, so a plugin passes all of
them on with `?`: a plugin task that ends with `Error::Disconnected` ended normally.

## What a bot without plugins pays

Nothing changes for a bot that installs no plugin, with or without the `plugins` feature: every
helper's lease is granted at once, nothing is checked in the tick, and the packets are the same,
tick for tick. Installing a plugin turns the arbitration on, which costs a few lock operations
per helper call; an idle plugin that waits on a `Notify` costs a few comparisons per tick.
