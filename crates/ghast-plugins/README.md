# ghast-plugins

Ready-made plugins for ghast bots, installed next to the main task with ghast-ext's plugin API
(`Ext::plugin`).

**Experimental: may change in any release before 1.0.**

- `AutoEat`: eats when the bot gets hungry. It takes the controls only for the few seconds it
  eats (a walk of the main task pauses and goes on afterwards), picks the food by hunger points,
  skips poisonous food, keeps golden apples for low health, restores the held slot and backs off
  after failures. Service methods through `bot.get::<AutoEat>()`: `pause`, `resume`,
  `eat_now`, `is_eating`; typed events with `bot.subscribe::<AutoEatEvent>()`.

The bot screen of ghast-viewer is a plugin too (its feature `plugin`).

Through the facade: `cargo add ghast --features plugins` (`ghast::plugins`). How plugins share
the player's controls with the main task, and how to write your own, is in the guide's
[Plugins chapter](https://github.com/Crefax/Ghast/blob/main/docs/book/src/plugins.md); the
facade's `plugin_template` example is a complete plugin to copy.

```rust,no_run
use ghast_client::{Account, Client, GameVersion};
use ghast_ext::Ext;
use ghast_plugins::AutoEat;

# async fn run() -> Result<(), Box<dyn std::error::Error>> {
let mut bot = Ext::new(|bot| async move {
    bot.wait_ticks(20 * 60 * 10).await; // ten minutes; AutoEat eats meanwhile
    Ok(())
})
.plugin(AutoEat::new().low_health(8.0).deny("cookie"));

let client = Client::new("localhost:25565".parse()?, GameVersion::V1_8_9, Account::offline("Bot")?);
client.run(&mut bot).await?;
# Ok(()) }
```

Versions: one cargo feature each, `v1_8`, `v1_12_2`, `v1_16_5`, `v26_1`, `v26_2`, `v26_3`,
`v26_4` (default: all), forwarded to ghast-client and ghast-ext.

## License

MIT OR Apache-2.0.
