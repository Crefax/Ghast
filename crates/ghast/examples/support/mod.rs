//! Shared helpers of the examples: command-line options and a tiny stderr logger.

#![allow(dead_code)]

use std::future::Future;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ghast::connect::{Connector, ProxyPolicy, Socks5Proxy, TargetAddr};
use ghast::{Account, Client, GameVersion};

/// Options shared by the examples.
pub struct Options {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub version: GameVersion,
    pub proxy: Option<Socks5Proxy>,
    pub policy: ProxyPolicy,
    pub minutes: Option<f64>,
    pub reconnect: bool,
    pub verbose: bool,
    pub seed: u64,
    pub sensitivity: Option<f32>,
    pub record: Option<String>,
    pub grim_compat: bool,
    /// `--grim-compat-up`: the narrower step-up-only rule.
    pub grim_compat_up: bool,
    /// `--view-distance`: the client's view distance setting.
    pub view_distance: Option<i8>,
    /// `--entities`: track entities (examples that do not need them otherwise).
    pub entities: bool,
    /// `--burst`: attack: two quick hits (3 ticks apart), no right clicks.
    pub burst: bool,
    /// `--follow-transfers`: follow server transfers (1.20.5+).
    pub follow_transfers: bool,
    /// `--packs`: the resource pack policy.
    pub packs: Option<ghast::packs::ResourcePackPolicy>,
    /// `--pack-timing`: answer, download and load tick ranges.
    pub pack_timing: Option<ghast::packs::PackTiming>,
    /// `--pack-download`: really download the packs (facade feature `resource-pack-download`).
    pub pack_download: bool,
    /// `--pack-download-local`: the download may use local hosts (`PackDownload::allow_local`).
    pub pack_download_local: bool,
    /// `--plugin-channels`: plugin channels to read and register (comma-separated).
    pub plugin_channels: Vec<String>,
    /// `--plugin-send`: a plugin message (`channel=hex`) the examples that support it send
    /// once after the join.
    pub plugin_send: Option<(String, Vec<u8>)>,
}

/// `channel=hex` (an even number of hex digits; empty: no bytes).
fn plugin_send(s: &str) -> Result<(String, Vec<u8>), String> {
    let (channel, hex) = s
        .rsplit_once('=')
        .ok_or("--plugin-send: channel=hex".to_string())?;
    if hex.len() % 2 != 0 {
        return Err("--plugin-send: odd number of hex digits".into());
    }
    let data = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16))
        .collect::<Result<Vec<u8>, _>>()
        .map_err(|e| format!("--plugin-send: {e}"))?;
    Ok((channel.to_string(), data))
}

/// `bytes` as lowercase hex.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// `a-b:c-d:e-f` (or single numbers) as answer, download and load tick ranges.
fn pack_timing(s: &str) -> Result<ghast::packs::PackTiming, String> {
    let r = |p: &str| -> Result<std::ops::RangeInclusive<u32>, String> {
        let (a, b) = p.split_once('-').unwrap_or((p, p));
        let n = |x: &str| x.parse::<u32>().map_err(|e| format!("--pack-timing: {e}"));
        Ok(n(a)?..=n(b)?)
    };
    let parts: Vec<&str> = s.split(':').collect();
    let [a, d, l] = parts[..] else {
        return Err("--pack-timing: answer:download:load".into());
    };
    Ok(ghast::packs::PackTiming::new()
        .answer(r(a)?)
        .download(r(d)?)
        .load(r(l)?))
}

pub const USAGE: &str = "options:
  --host <host>         server host (default localhost)
  --port <port>         server port (default 25565)
  --username <name>     offline username (default GhastBot)
  --version <v>         1.8.9 | 1.12.2 | 1.16.5 | 26.1 | 26.2 | 26.3 | 26.4 | 26.4.1 (default 1.8.9)
  --proxy <url>         socks5h://[user:pass@]host:port
  --policy <p>          except-local (default) | require | prefer | direct
  --minutes <m>         quit after m minutes
  --reconnect           reconnect after the session ends
  --seed <n>            random seed (examples that use one)
  --sensitivity <s>     mouse sensitivity 0..1 (default 0.5)
  --record <file>       record movement in the oracle replay format (1.8.9)
  --grim-compat         send the position on sub-0.03 step-ups (not vanilla)
  --view-distance <n>   client view distance in chunks (default 8)
  --entities            track entities (afk: for measurements)
  --burst               attack: hit every 3 ticks (breaks an armor stand), no right clicks
  --follow-transfers    follow server transfers (1.20.5+ `transfer`)
  --packs <p>           resource packs: decline | required (default) | all
  --pack-timing <t>     answer:download:load ticks, each n or a-b (e.g. 0:16-24:40-60)
  --pack-download       really download the packs (feature resource-pack-download)
  --pack-download-local let the download reach local hosts (a pack served on the lab)
  --plugin-channels <l> plugin channels to read and register, comma-separated (afk prints them)
  --plugin-send <c=hex> afk: send this plugin message once, a second after the join
  -v, --verbose         debug logging (GHAST_TRACE=1: every packet in and out)";

impl Options {
    /// Parses `std::env::args`; prints usage and exits on errors.
    pub fn parse() -> Options {
        match Self::try_parse(std::env::args().skip(1)) {
            Ok(o) => o,
            Err(e) => {
                eprintln!("{e}\n\n{USAGE}");
                std::process::exit(2);
            }
        }
    }

    /// Parses the given arguments (an example that took its own options out first).
    pub fn parse_from(args: Vec<String>) -> Options {
        match Self::try_parse(args.into_iter()) {
            Ok(o) => o,
            Err(e) => {
                eprintln!("{e}\n\n{USAGE}");
                std::process::exit(2);
            }
        }
    }

    fn try_parse(args: impl Iterator<Item = String>) -> Result<Options, String> {
        let mut o = Options {
            host: "localhost".into(),
            port: 25565,
            username: "GhastBot".into(),
            version: GameVersion::V1_8_9,
            proxy: None,
            policy: ProxyPolicy::RequireProxyExceptLocal,
            minutes: None,
            reconnect: false,
            verbose: false,
            seed: 1,
            sensitivity: None,
            record: None,
            grim_compat: false,
            grim_compat_up: false,
            view_distance: None,
            entities: false,
            burst: false,
            follow_transfers: false,
            packs: None,
            pack_timing: None,
            pack_download: false,
            pack_download_local: false,
            plugin_channels: Vec::new(),
            plugin_send: None,
        };
        let mut args = args.peekable();
        while let Some(a) = args.next() {
            let mut val = || args.next().ok_or_else(|| format!("{a} needs a value"));
            match a.as_str() {
                "--host" => o.host = val()?,
                "--port" => o.port = val()?.parse().map_err(|e| format!("--port: {e}"))?,
                "--username" => o.username = val()?,
                "--version" => o.version = val()?.parse().map_err(|e| format!("{e}"))?,
                "--proxy" => o.proxy = Some(val()?.parse().map_err(|e| format!("--proxy: {e}"))?),
                "--policy" => {
                    o.policy = match val()?.as_str() {
                        "except-local" => ProxyPolicy::RequireProxyExceptLocal,
                        "require" => ProxyPolicy::RequireProxy,
                        "prefer" => ProxyPolicy::PreferProxy,
                        "direct" => ProxyPolicy::custom(|_| ghast::connect::Route::Direct),
                        p => return Err(format!("unknown policy {p}")),
                    }
                }
                "--minutes" => {
                    o.minutes = Some(val()?.parse().map_err(|e| format!("--minutes: {e}"))?)
                }
                "--reconnect" => o.reconnect = true,
                "-v" | "--verbose" => o.verbose = true,
                "--record" => o.record = Some(val()?),
                "--grim-compat" => o.grim_compat = true,
                "--grim-compat-up" => o.grim_compat_up = true,
                "--entities" => o.entities = true,
                "--burst" => o.burst = true,
                "--follow-transfers" => o.follow_transfers = true,
                "--packs" => {
                    use ghast::packs::ResourcePackPolicy as P;
                    o.packs = Some(match val()?.as_str() {
                        "decline" => P::DeclineAll,
                        "required" => P::AcceptRequired,
                        "all" => P::AcceptAll,
                        p => return Err(format!("--packs: unknown policy {p}")),
                    });
                }
                "--pack-timing" => o.pack_timing = Some(pack_timing(&val()?)?),
                "--pack-download" => o.pack_download = true,
                "--pack-download-local" => o.pack_download_local = true,
                "--plugin-channels" => {
                    o.plugin_channels = val()?
                        .split(',')
                        .filter(|c| !c.is_empty())
                        .map(str::to_string)
                        .collect();
                }
                "--plugin-send" => o.plugin_send = Some(plugin_send(&val()?)?),
                "--seed" => o.seed = val()?.parse().map_err(|e| format!("--seed: {e}"))?,
                "--view-distance" => {
                    o.view_distance = Some(
                        val()?
                            .parse()
                            .map_err(|e| format!("--view-distance: {e}"))?,
                    );
                }
                "--sensitivity" => {
                    o.sensitivity =
                        Some(val()?.parse().map_err(|e| format!("--sensitivity: {e}"))?);
                }
                "-h" | "--help" => return Err("ghast example".into()),
                _ => return Err(format!("unknown option {a}")),
            }
        }
        Ok(o)
    }

    /// The client for these options.
    pub fn client(&self) -> Result<Client, Box<dyn std::error::Error>> {
        let address = TargetAddr::new(&self.host, self.port)?;
        let connector = Connector::new()
            .with_optional_proxy(self.proxy.clone())
            .with_policy(self.policy.clone());
        let mut c = Client::new(address, self.version, Account::offline(&self.username)?)
            .connector(connector);
        if let Some(s) = self.sensitivity {
            c = c.sensitivity(s);
        }
        if let Some(v) = self.view_distance {
            c = c.settings(ghast::ClientSettings::default().with_view_distance(v));
        }
        if let Some(r) = &self.record {
            c = c.record(r);
        }
        c = c
            .force_step_position(self.grim_compat)
            .follow_transfers(self.follow_transfers);
        if self.grim_compat_up {
            c = c.force_step_position_mode(ghast::ForceStepPosition::StepUpOnly);
        }
        if let Some(p) = &self.packs {
            c = c.resource_packs(p.clone());
        }
        if let Some(t) = self.pack_timing {
            c = c.resource_pack_timing(t);
        }
        if self.pack_download {
            #[cfg(feature = "resource-pack-download")]
            {
                c = c.download_resource_packs(Some(
                    ghast::packs::PackDownload::new().allow_local(self.pack_download_local),
                ));
            }
            #[cfg(not(feature = "resource-pack-download"))]
            return Err("--pack-download needs the resource-pack-download feature".into());
        }
        if !self.plugin_channels.is_empty() {
            c = c
                .plugin_channels(&self.plugin_channels)
                .register_plugin_channels(true)
                .on_configuration_payload(|m| {
                    log::info!(
                        "plugin message (configuration): {} {} {}",
                        m.channel,
                        m.data.len(),
                        hex(&m.data)
                    );
                    Vec::new()
                });
        }
        Ok(c)
    }

    /// The run-time limit, if any.
    pub fn limit(&self) -> Option<Duration> {
        self.minutes.map(|m| Duration::from_secs_f64(m * 60.0))
    }
}

/// Completes on Ctrl-C or SIGTERM (`timeout`, service managers): the `shutdown` of
/// [`Client::run_until`], so the bot logs out instead of dropping the connection.
pub async fn stop_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut term) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = term.recv() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

/// Waits before the next session of `--reconnect`. `false`: do not start one, because `stop`
/// completed or the time limit (`--minutes`, counted from `started`) ends first. The behaviour
/// checks the limit too, but it only runs while the server is up.
pub async fn reconnect_pause(
    started: Instant,
    limit: Option<Duration>,
    stop: impl Future<Output = ()>,
) -> bool {
    const PAUSE: Duration = Duration::from_secs(5);
    if limit.is_some_and(|l| started.elapsed() + PAUSE >= l) {
        log::info!("time limit reached");
        return false;
    }
    tokio::select! {
        () = tokio::time::sleep(PAUSE) => true,
        () = stop => false,
    }
}

/// Logs to stderr: `HH:MM:SS.mmm LEVEL message`.
struct Logger {
    level: log::LevelFilter,
}

impl log::Log for Logger {
    fn enabled(&self, m: &log::Metadata<'_>) -> bool {
        m.level() <= self.level
    }

    fn log(&self, r: &log::Record<'_>) {
        if !self.enabled(r.metadata()) {
            return;
        }
        let ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let s = (ms / 1000) % 86_400;
        eprintln!(
            "{:02}:{:02}:{:02}.{:03} {:5} {}",
            s / 3600,
            (s / 60) % 60,
            s % 60,
            ms % 1000,
            r.level(),
            r.args()
        );
    }

    fn flush(&self) {}
}

/// Installs the logger (info, or debug with `verbose`).
pub fn init_logger(verbose: bool) {
    // GHAST_TRACE=1: also every packet in and out (`ghast::packets` trace lines).
    let level = if std::env::var_os("GHAST_TRACE").is_some() {
        log::LevelFilter::Trace
    } else if verbose {
        log::LevelFilter::Debug
    } else {
        log::LevelFilter::Info
    };
    let logger = Box::leak(Box::new(Logger { level }));
    if log::set_logger(logger).is_ok() {
        log::set_max_level(level);
    }
}
