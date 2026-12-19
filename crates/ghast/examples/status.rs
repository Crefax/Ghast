//! Server list ping: prints a server's status (description, version, players, latency) without
//! logging in, then says which `GameVersion` the library would join it with.
//!
//! ```text
//! cargo run -p ghast --example status -- --host localhost --port 25565 \
//!     [--version 26.4] [--proxy socks5h://user:pass@host:1080] [--timeout 10]
//! ```
//!
//! `--version` is the protocol the ping carries (default: the newest the library knows). A
//! multi-version proxy answers with that number if it accepts it, so the answer is checked
//! against the request (see `ghast::status`).

mod support;

use std::time::Duration;

use ghast::GameVersion;
use ghast::connect::{Connector, TargetAddr};
use ghast::status::{StatusOptions, status_with};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Our own options first; the rest are the shared ones.
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut timeout = None;
    if let Some(i) = args.iter().position(|a| a == "--timeout") {
        let secs: f64 = args.get(i + 1).ok_or("--timeout needs a value")?.parse()?;
        timeout = Some(Duration::from_secs_f64(secs));
        args.drain(i..i + 2);
    }
    let explicit_version = args.iter().any(|a| a == "--version");
    let o = support::Options::parse_from(args);
    support::init_logger(o.verbose);

    let address = TargetAddr::new(&o.host, o.port)?;
    let connector = Connector::new()
        .with_optional_proxy(o.proxy.clone())
        .with_policy(o.policy.clone());
    let mut options = StatusOptions::default();
    if explicit_version {
        options = options.with_version(o.version);
    }
    if let Some(t) = timeout {
        options = options.with_timeout(t);
    }

    let s = status_with(&address, &connector, &options).await?;
    println!("description: {}", s.description.trim());
    println!(
        "version:     {} (protocol {})",
        s.version_name.as_deref().unwrap_or("?"),
        s.protocol.map_or_else(|| "?".to_owned(), |p| p.to_string())
    );
    match &s.players {
        Some(p) => {
            println!("players:     {} / {}", p.online, p.max);
            for player in &p.sample {
                println!("             {}", player.name);
            }
        }
        None => println!("players:     ?"),
    }
    if let Some(l) = s.latency {
        println!("latency:     {} ms", l.as_millis());
    }
    if let Some(f) = &s.favicon {
        println!("favicon:     {} bytes", f.len());
    }
    if let Some(b) = s.enforces_secure_chat {
        println!(
            "secure chat: {}",
            if b { "enforced" } else { "not enforced" }
        );
    }

    let requested = s.requested_protocol.unwrap_or_default();
    match s.game_version() {
        Some(v) if !v.enabled() => println!("join with:   {v} (its cargo feature is off)"),
        Some(v) if s.echoes_request() => println!(
            "join with:   {v} (the server echoed the requested protocol {requested}: a \
             multi-version proxy may accept others too)"
        ),
        Some(v) => println!("join with:   {v}"),
        None => println!(
            "join with:   none: protocol {} is not one of {}",
            s.protocol.map_or_else(|| "?".to_owned(), |p| p.to_string()),
            GameVersion::ALL
                .iter()
                .map(|v| v.name())
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
    Ok(())
}
