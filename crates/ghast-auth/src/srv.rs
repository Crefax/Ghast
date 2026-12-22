//! `_minecraft._tcp` SRV records: the [`ResolveSrv`] hook of the [`Connector`] and a small
//! built-in DNS client.
//!
//! A server owner can publish `_minecraft._tcp.<name> SRV <priority> <weight> <port> <target>`
//! so players type `<name>` while the server runs on another host or port. The real client
//! looks the record up before it connects; [`Connector::connect_server`] does the same (see
//! [the connect module](crate::connect#srv-records) for when, and which host the handshake then
//! carries).
//!
//! # What the real client does
//!
//! Every version from 1.8.9 to 26.4 asks the same question (`ServerAddress.parse` /
//! `resolveSrv` up to 1.16.5, `ServerRedirectHandler.createDnsSrvRedirectHandler` from 26.1
//! on): a JNDI `dns:` lookup of `_minecraft._tcp.<typed host>` with one round over the system's
//! name servers (`com.sun.jndi.dns.timeout.retries = 1`, one second per server), only when the
//! port is 25565 (typed or the default). It takes the **first** SRV record of the answer, as the
//! server sent them: no ordering by priority or weight. The target keeps the trailing dot JNDI
//! gives absolute names (`mc.example.net.`). Any failure (no record, no name server, a time-out,
//! a malformed answer) means "no redirect".
//!
//! [`DnsSrvResolver`] reproduces that: one question over UDP (TCP when the answer is truncated),
//! the system's name servers in order, one second each, the records in answer order with
//! absolute targets. [`Connector::connect_server`] takes the first record.
//!
//! # Name servers
//!
//! [`DnsSrvResolver::system`] reads the `nameserver` lines of `/etc/resolv.conf` on Unix at each
//! lookup (port 53; link-local IPv6 servers with a `%scope` are skipped). Other platforms have
//! no built-in list: on Windows the servers live in the registry / IP helper API, which needs
//! either a system-bindings crate or hand-written FFI, so there [`DnsSrvResolver::system`]
//! finds no server and never redirects. Give the servers explicitly with
//! [`DnsSrvResolver::with_nameservers`], or plug in your own [`ResolveSrv`].
//!
//! # Through a proxy
//!
//! A SOCKS5 proxy only forwards TCP connections to a name, it cannot answer DNS questions, and
//! asking the local name servers would tell them which server a proxied bot joins. So the
//! [`Connector`] does not look SRV records up for proxied connections unless the caller opted in
//! with [`Connector::with_proxied_srv_resolver`]: either its own [`ResolveSrv`] or, with the
//! cargo feature `dns-over-https`, a `DohSrvResolver` that sends the question to a
//! DNS-over-HTTPS endpoint the caller names, through the proxy.
//!
//! [`Connector`]: crate::connect::Connector
//! [`Connector::connect_server`]: crate::connect::Connector::connect_server
//! [`Connector::with_proxied_srv_resolver`]: crate::connect::Connector::with_proxied_srv_resolver

use std::future::Future;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::pin::Pin;
use std::time::Duration;

use rand_core::{OsRng, RngCore};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UdpSocket};

/// The prefix of the name the client asks for: `_minecraft._tcp.<host>`.
pub const SRV_PREFIX: &str = "_minecraft._tcp.";

/// How long [`DnsSrvResolver`] waits for each name server (JNDI's initial DNS time-out, which
/// the real client keeps).
pub const DEFAULT_NAMESERVER_TIMEOUT: Duration = Duration::from_secs(1);

/// One SRV record (RFC 2782).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SrvRecord {
    /// Lower is preferred (the real client ignores it, see the [module docs](self)).
    pub priority: u16,
    /// Relative weight among records of the same priority (ignored by the real client too).
    pub weight: u16,
    /// The port the server listens on.
    pub port: u16,
    /// The host to connect to. [`DnsSrvResolver`] returns absolute names with a trailing dot
    /// (`mc.example.net.`), like the real client's resolver; the client connects to that name
    /// and sends it in the handshake unchanged.
    pub target: String,
}

/// The future returned by [`ResolveSrv::resolve_srv`].
pub type SrvFuture<'a> = Pin<Box<dyn Future<Output = io::Result<Vec<SrvRecord>>> + Send + 'a>>;

/// SRV lookups for the [`Connector`](crate::connect::Connector).
///
/// The built-in implementations are [`DnsSrvResolver`] and (feature `dns-over-https`)
/// `DohSrvResolver`; applications can plug in their own (a static table, a resolver library,
/// a counter in tests).
///
/// ```
/// use ghast_auth::srv::{ResolveSrv, SrvFuture, SrvRecord};
///
/// /// Sends `_minecraft._tcp.play.example` to port 25570 of the same host.
/// struct Table;
///
/// impl ResolveSrv for Table {
///     fn resolve_srv<'a>(&'a self, name: &'a str) -> SrvFuture<'a> {
///         let records = match name {
///             "_minecraft._tcp.play.example" => vec![SrvRecord {
///                 priority: 0,
///                 weight: 0,
///                 port: 25570,
///                 target: "play.example.".into(),
///             }],
///             _ => Vec::new(),
///         };
///         Box::pin(async move { Ok(records) })
///     }
/// }
/// ```
pub trait ResolveSrv: Send + Sync {
    /// The SRV records of `name` (the whole question, for example
    /// `_minecraft._tcp.mc.example.net`) in the order the answer listed them. No record (also
    /// "no such name") is an empty list; errors mean the lookup itself failed. The connector
    /// treats both the same way: it connects to the name it was given.
    fn resolve_srv<'a>(&'a self, name: &'a str) -> SrvFuture<'a>;
}

/// A minimal DNS client for SRV questions (see the [module docs](self)).
///
/// No caching and no search domains (the real client asks the absolute name too).
#[derive(Debug, Clone)]
pub struct DnsSrvResolver {
    /// `None`: the system's list, read at each lookup.
    nameservers: Option<Vec<SocketAddr>>,
    timeout: Duration,
}

impl Default for DnsSrvResolver {
    fn default() -> Self {
        Self::system()
    }
}

impl DnsSrvResolver {
    /// Asks the system's name servers ([`system_nameservers`]), one second each.
    pub fn system() -> Self {
        Self {
            nameservers: None,
            timeout: DEFAULT_NAMESERVER_TIMEOUT,
        }
    }

    /// Asks these name servers, in order, one second each.
    pub fn with_nameservers(nameservers: Vec<SocketAddr>) -> Self {
        Self {
            nameservers: Some(nameservers),
            timeout: DEFAULT_NAMESERVER_TIMEOUT,
        }
    }

    /// Sets how long to wait for each name server (UDP question plus, for a truncated answer,
    /// the TCP retry). Default [`DEFAULT_NAMESERVER_TIMEOUT`].
    #[must_use]
    pub fn with_timeout(mut self, per_nameserver: Duration) -> Self {
        self.timeout = per_nameserver;
        self
    }
}

impl ResolveSrv for DnsSrvResolver {
    fn resolve_srv<'a>(&'a self, name: &'a str) -> SrvFuture<'a> {
        Box::pin(async move {
            let servers = match &self.nameservers {
                Some(s) => s.clone(),
                None => system_nameservers(),
            };
            let id = OsRng.next_u32() as u16;
            let query = wire::query(id, name)?;
            let mut last_err = None;
            for server in servers {
                match ask(server, &query, id, name, self.timeout).await {
                    Ok(records) => return Ok(records),
                    Err(e) => last_err = Some(e),
                }
            }
            match last_err {
                Some(e) => Err(e),
                // No name server known: nothing to ask, no redirect.
                None => Ok(Vec::new()),
            }
        })
    }
}

/// One name server: UDP, then TCP if the answer was truncated.
async fn ask(
    server: SocketAddr,
    query: &[u8],
    id: u16,
    name: &str,
    limit: Duration,
) -> io::Result<Vec<SrvRecord>> {
    let exchange = async {
        let answer = wire::parse(&udp(server, query, id).await?, id, name)?;
        if !answer.truncated {
            return answer.into_records();
        }
        wire::parse(&tcp(server, query).await?, id, name)?.into_records()
    };
    match tokio::time::timeout(limit, exchange).await {
        Ok(r) => r,
        Err(_) => Err(io::Error::new(
            io::ErrorKind::TimedOut,
            format!("DNS server {server} did not answer"),
        )),
    }
}

async fn udp(server: SocketAddr, query: &[u8], id: u16) -> io::Result<Vec<u8>> {
    let local: SocketAddr = match server.ip() {
        IpAddr::V4(_) => (Ipv4Addr::UNSPECIFIED, 0).into(),
        IpAddr::V6(_) => (Ipv6Addr::UNSPECIFIED, 0).into(),
    };
    let socket = UdpSocket::bind(local).await?;
    // Connected: datagrams from other addresses are dropped by the kernel.
    socket.connect(server).await?;
    socket.send(query).await?;
    let mut buf = vec![0u8; 4096];
    loop {
        let n = socket.recv(&mut buf).await?;
        // A datagram for another question (a late answer, a spoofing attempt): keep waiting.
        if n >= 2 && u16::from_be_bytes([buf[0], buf[1]]) == id {
            buf.truncate(n);
            return Ok(buf);
        }
    }
}

async fn tcp(server: SocketAddr, query: &[u8]) -> io::Result<Vec<u8>> {
    let mut stream = TcpStream::connect(server).await?;
    let mut framed = Vec::with_capacity(query.len() + 2);
    framed.extend_from_slice(&(query.len() as u16).to_be_bytes());
    framed.extend_from_slice(query);
    stream.write_all(&framed).await?;
    let len = stream.read_u16().await? as usize;
    let mut answer = vec![0u8; len];
    stream.read_exact(&mut answer).await?;
    Ok(answer)
}

/// The system's name servers: the `nameserver` lines of `/etc/resolv.conf` on Unix (port 53),
/// none elsewhere (see the [module docs](self#name-servers)).
pub fn system_nameservers() -> Vec<SocketAddr> {
    #[cfg(unix)]
    {
        std::fs::read_to_string("/etc/resolv.conf")
            .map(|text| parse_resolv_conf(&text))
            .unwrap_or_default()
    }
    #[cfg(not(unix))]
    {
        Vec::new()
    }
}

/// The `nameserver` entries of a `resolv.conf` text, port 53, in order.
#[cfg_attr(not(unix), allow(dead_code))]
pub(crate) fn parse_resolv_conf(text: &str) -> Vec<SocketAddr> {
    text.lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            if words.next()? != "nameserver" {
                return None;
            }
            // A `%scope` would need the interface index: skipped.
            let ip: IpAddr = words.next()?.parse().ok()?;
            Some(SocketAddr::new(ip, 53))
        })
        .collect()
}

#[cfg(feature = "dns-over-https")]
pub use doh::{DEFAULT_DOH_TIMEOUT, DohSrvResolver};

#[cfg(feature = "dns-over-https")]
mod doh {
    use std::io;
    use std::time::Duration;

    use super::{ResolveSrv, SrvFuture, wire};
    use crate::socks5::Socks5Proxy;

    /// SRV lookups over DNS-over-HTTPS (RFC 8484, `POST` with an `application/dns-message`
    /// body), optionally through a SOCKS5 proxy with remote DNS (cargo feature
    /// `dns-over-https`).
    ///
    /// This is the way to follow SRV records for proxied connections without telling the local
    /// name servers anything: the endpoint's own name is resolved by the proxy, and the question
    /// travels encrypted to the endpoint. No provider is chosen for you: name the endpoint
    /// (for example your own resolver, or a public one whose terms suit you).
    ///
    /// ```no_run
    /// use std::sync::Arc;
    /// use ghast_auth::connect::Connector;
    /// use ghast_auth::socks5::Socks5Proxy;
    /// use ghast_auth::srv::DohSrvResolver;
    ///
    /// # fn run() -> Result<(), Box<dyn std::error::Error>> {
    /// let proxy: Socks5Proxy = "socks5h://user:secret@proxy.example:1080".parse()?;
    /// let doh = DohSrvResolver::new("https://doh.example/dns-query", Some(&proxy))?;
    /// let connector = Connector::new()
    ///     .with_proxy(proxy)
    ///     .with_proxied_srv_resolver(Some(Arc::new(doh)));
    /// # drop(connector); Ok(()) }
    /// ```
    #[derive(Debug, Clone)]
    pub struct DohSrvResolver {
        client: reqwest::Client,
        endpoint: reqwest::Url,
    }

    /// The time limit of one DoH request, from connecting to the end of the answer.
    pub const DEFAULT_DOH_TIMEOUT: Duration = Duration::from_secs(5);

    /// The largest DoH answer read: a DNS message has at most 65535 bytes.
    pub(crate) const MAX_DOH_ANSWER: usize = 64 * 1024;

    /// The response body, refused once it passes [`MAX_DOH_ANSWER`].
    async fn read_capped(mut response: reqwest::Response) -> io::Result<Vec<u8>> {
        let too_big = || {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "DoH answer larger than a DNS message",
            )
        };
        if response
            .content_length()
            .is_some_and(|n| n > MAX_DOH_ANSWER as u64)
        {
            return Err(too_big());
        }
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(io::Error::other)? {
            if body.len() + chunk.len() > MAX_DOH_ANSWER {
                return Err(too_big());
            }
            body.extend_from_slice(&chunk);
        }
        Ok(body)
    }

    impl DohSrvResolver {
        /// A resolver that posts its questions to `endpoint` (an `https://` URL; plain `http://`
        /// works too but leaks the question to everyone on the path), through `proxy` when
        /// given (`socks5h`: the proxy resolves the endpoint's name). The environment's proxy
        /// variables are ignored.
        pub fn new(endpoint: &str, proxy: Option<&Socks5Proxy>) -> io::Result<Self> {
            let invalid = |e: String| io::Error::new(io::ErrorKind::InvalidInput, e);
            let endpoint =
                reqwest::Url::parse(endpoint).map_err(|e| invalid(format!("DoH endpoint: {e}")))?;
            if !matches!(endpoint.scheme(), "https" | "http") {
                return Err(invalid("DoH endpoint: not an http(s) URL".to_owned()));
            }
            let mut b = reqwest::Client::builder()
                .no_proxy()
                .timeout(DEFAULT_DOH_TIMEOUT)
                .redirect(reqwest::redirect::Policy::none());
            if let Some(proxy) = proxy {
                let mut url = reqwest::Url::parse(&format!("socks5h://{}", proxy.addr()))
                    .map_err(|e| invalid(format!("proxy address: {e}")))?;
                if let Some(auth) = proxy.auth() {
                    url.set_username(auth.username())
                        .and_then(|()| url.set_password(Some(auth.password().expose())))
                        .map_err(|()| invalid("proxy credentials".to_owned()))?;
                }
                let proxy = reqwest::Proxy::all(url).map_err(|e| invalid(format!("proxy: {e}")))?;
                b = b.proxy(proxy);
            }
            let client = b.build().map_err(io::Error::other)?;
            Ok(Self { client, endpoint })
        }
    }

    impl ResolveSrv for DohSrvResolver {
        fn resolve_srv<'a>(&'a self, name: &'a str) -> SrvFuture<'a> {
            Box::pin(async move {
                // RFC 8484 4.1: id 0, so answers can be cached by HTTP caches.
                let query = wire::query(0, name)?;
                let response = self
                    .client
                    .post(self.endpoint.clone())
                    .header("content-type", "application/dns-message")
                    .header("accept", "application/dns-message")
                    .body(query)
                    .send()
                    .await
                    .map_err(io::Error::other)?;
                if !response.status().is_success() {
                    return Err(io::Error::other(format!(
                        "DoH endpoint answered HTTP {}",
                        response.status()
                    )));
                }
                let body = read_capped(response).await?;
                wire::parse(&body, 0, name)?.into_records()
            })
        }
    }
}

/// DNS messages (RFC 1035): one SRV question out, the SRV records of the answer in.
pub(crate) mod wire {
    use std::io;

    use super::SrvRecord;

    const TYPE_SRV: u16 = 33;
    const TYPE_CNAME: u16 = 5;
    const CLASS_IN: u16 = 1;
    /// CNAME links followed in one answer, at most.
    const MAX_CNAMES: usize = 16;
    const RCODE_NXDOMAIN: u8 = 3;
    /// Compression pointers followed per name, at most (each one must be legal; this only
    /// stops loops).
    const MAX_JUMPS: usize = 64;

    fn bad(what: &str) -> io::Error {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("malformed DNS answer: {what}"),
        )
    }

    /// A standard query, recursion desired, one `IN SRV` question for `name`.
    pub(crate) fn query(id: u16, name: &str) -> io::Result<Vec<u8>> {
        let invalid = |what: &str| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("DNS name {name:?}: {what}"),
            )
        };
        let mut q = Vec::with_capacity(name.len() + 18);
        q.extend_from_slice(&id.to_be_bytes());
        q.extend_from_slice(&[0x01, 0x00]); // RD
        q.extend_from_slice(&[0, 1, 0, 0, 0, 0, 0, 0]); // QD 1, AN 0, NS 0, AR 0
        let name = name.strip_suffix('.').unwrap_or(name);
        if name.is_empty() {
            return Err(invalid("empty"));
        }
        for label in name.split('.') {
            if label.is_empty() || label.len() > 63 {
                return Err(invalid("a label is empty or longer than 63 bytes"));
            }
            q.push(label.len() as u8);
            q.extend_from_slice(label.as_bytes());
        }
        q.push(0);
        if q.len() - 12 > 255 {
            return Err(invalid("longer than 255 bytes"));
        }
        q.extend_from_slice(&TYPE_SRV.to_be_bytes());
        q.extend_from_slice(&CLASS_IN.to_be_bytes());
        Ok(q)
    }

    /// A parsed answer.
    #[derive(Debug)]
    pub(crate) struct Answer {
        pub(crate) truncated: bool,
        pub(crate) rcode: u8,
        pub(crate) records: Vec<SrvRecord>,
    }

    impl Answer {
        /// The records; "no such name" is an empty list, other error codes an error.
        pub(crate) fn into_records(self) -> io::Result<Vec<SrvRecord>> {
            match self.rcode {
                0 => Ok(self.records),
                RCODE_NXDOMAIN => Ok(Vec::new()),
                code => Err(io::Error::other(format!(
                    "DNS server answered with error code {code}"
                ))),
            }
        }
    }

    fn u16_at(msg: &[u8], pos: usize) -> io::Result<u16> {
        msg.get(pos..pos + 2)
            .map(|b| u16::from_be_bytes([b[0], b[1]]))
            .ok_or_else(|| bad("cut short"))
    }

    /// `name` as [`read_name`] gives it (absolute, trailing dot), in lower case: DNS names
    /// compare without regard to ASCII case.
    fn canonical(name: &str) -> String {
        let mut name = name.strip_suffix('.').unwrap_or(name).to_ascii_lowercase();
        name.push('.');
        name
    }

    /// Parses a response to the `IN SRV` question for `name` with this `id`: the SRV records
    /// of the answer section in order. The response must echo the question (name, type and
    /// class); only records owned by `name`, or by a name it is a CNAME of (a chain in the
    /// answer), count. Other record types are skipped.
    pub(crate) fn parse(msg: &[u8], id: u16, name: &str) -> io::Result<Answer> {
        if msg.len() < 12 {
            return Err(bad("shorter than a header"));
        }
        if u16_at(msg, 0)? != id {
            return Err(bad("answer to another question"));
        }
        let flags = u16_at(msg, 2)?;
        if flags & 0x8000 == 0 {
            return Err(bad("not a response"));
        }
        let truncated = flags & 0x0200 != 0;
        let rcode = (flags & 0x000F) as u8;
        let questions = u16_at(msg, 4)?;
        let answers = u16_at(msg, 6)?;
        // Exactly our one question, echoed (RFC 1035 4.1.2; every server copies it).
        if questions != 1 {
            return Err(bad("the question is not echoed"));
        }
        let asked = canonical(name);
        let (echoed, after_question) = read_name(msg, 12)?;
        if canonical(&echoed) != asked
            || u16_at(msg, after_question)? != TYPE_SRV
            || u16_at(msg, after_question + 2)? != CLASS_IN
        {
            return Err(bad("answer to another question"));
        }
        let mut pos = after_question + 4;
        // The names the answer may speak for: the asked one and its CNAME targets in the chain.
        let mut owners = vec![asked];
        let mut records = Vec::new();
        for _ in 0..answers {
            match read_record(msg, pos, &mut owners, &mut records) {
                Ok(end) => pos = end,
                // A truncated answer may end anywhere, also inside a record's header or before
                // records it counts; the caller retries over TCP.
                Err(_) if truncated => break,
                Err(e) => return Err(e),
            }
        }
        Ok(Answer {
            truncated,
            rcode,
            records,
        })
    }

    /// Reads the answer record at `pos` and gives the position after it: an SRV record of one of
    /// `owners` goes to `records`, a CNAME of one adds its target to `owners`.
    fn read_record(
        msg: &[u8],
        pos: usize,
        owners: &mut Vec<String>,
        records: &mut Vec<SrvRecord>,
    ) -> io::Result<usize> {
        let (owner, after_name) = read_name(msg, pos)?;
        let owned = owners.contains(&canonical(&owner));
        let rtype = u16_at(msg, after_name)?;
        let class = u16_at(msg, after_name + 2)?;
        let len = u16_at(msg, after_name + 8)? as usize;
        let start = after_name + 10;
        let end = start + len;
        if end > msg.len() {
            return Err(bad("record runs past the end"));
        }
        if owned && rtype == TYPE_CNAME && class == CLASS_IN && owners.len() < MAX_CNAMES {
            let (alias, alias_end) = read_name(msg, start)?;
            if alias_end != end {
                return Err(bad("CNAME target does not fill the record"));
            }
            owners.push(canonical(&alias));
        }
        if owned && rtype == TYPE_SRV && class == CLASS_IN {
            if len < 7 {
                return Err(bad("SRV record too short"));
            }
            let (target, target_end) = read_name(msg, start + 6)?;
            if target_end != end {
                return Err(bad("SRV target does not fill the record"));
            }
            records.push(SrvRecord {
                priority: u16_at(msg, start)?,
                weight: u16_at(msg, start + 2)?,
                port: u16_at(msg, start + 4)?,
                target,
            });
        }
        Ok(end)
    }

    /// Reads a (possibly compressed) name at `pos`: the absolute name with a trailing dot (`.`
    /// for the root) and the position after it in the message.
    pub(crate) fn read_name(msg: &[u8], mut pos: usize) -> io::Result<(String, usize)> {
        let mut name = Vec::new();
        let mut after = None;
        let mut jumps = 0;
        loop {
            let len = *msg.get(pos).ok_or_else(|| bad("name cut short"))?;
            match len & 0xC0 {
                0x00 if len == 0 => {
                    pos += 1;
                    break;
                }
                0x00 => {
                    let label = msg
                        .get(pos + 1..pos + 1 + len as usize)
                        .ok_or_else(|| bad("label cut short"))?;
                    name.extend_from_slice(label);
                    name.push(b'.');
                    if name.len() > 255 {
                        return Err(bad("name longer than 255 bytes"));
                    }
                    pos += 1 + len as usize;
                }
                0xC0 => {
                    let low = *msg.get(pos + 1).ok_or_else(|| bad("pointer cut short"))?;
                    after.get_or_insert(pos + 2);
                    jumps += 1;
                    if jumps > MAX_JUMPS {
                        return Err(bad("compression loop"));
                    }
                    pos = usize::from(len & 0x3F) << 8 | usize::from(low);
                }
                _ => return Err(bad("unknown label type")),
            }
        }
        if name.is_empty() {
            name.push(b'.');
        }
        let name = String::from_utf8(name).map_err(|_| bad("name is not UTF-8"))?;
        Ok((name, after.unwrap_or(pos)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_bytes() {
        let q = wire::query(0xBEEF, "_minecraft._tcp.mc.example.net").unwrap();
        let mut want = vec![0xBE, 0xEF, 0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0];
        for label in ["_minecraft", "_tcp", "mc", "example", "net"] {
            want.push(label.len() as u8);
            want.extend_from_slice(label.as_bytes());
        }
        want.extend_from_slice(&[0, 0, 33, 0, 1]);
        assert_eq!(q, want);
        // A trailing dot names the same question.
        assert_eq!(
            wire::query(0xBEEF, "_minecraft._tcp.mc.example.net.").unwrap(),
            want
        );
        assert!(wire::query(1, "a..b").is_err());
        assert!(wire::query(1, "").is_err());
        assert!(wire::query(1, &"a".repeat(64)).is_err());
        assert!(wire::query(1, &["a"; 130].join(".")).is_err());
    }

    #[test]
    fn names_with_compression() {
        // "example.net." at 0, "mc" + pointer to 0 at 13.
        let mut msg = vec![7];
        msg.extend_from_slice(b"example");
        msg.push(3);
        msg.extend_from_slice(b"net");
        msg.push(0);
        msg.extend_from_slice(&[2, b'm', b'c', 0xC0, 0]);
        assert_eq!(
            wire::read_name(&msg, 0).unwrap(),
            ("example.net.".to_owned(), 13)
        );
        assert_eq!(
            wire::read_name(&msg, 13).unwrap(),
            ("mc.example.net.".to_owned(), 18)
        );
        assert_eq!(wire::read_name(&[0], 0).unwrap(), (".".to_owned(), 1));
        // A pointer to itself.
        assert!(wire::read_name(&[0xC0, 0], 0).is_err());
        assert!(wire::read_name(&[5, b'a'], 0).is_err());
        assert!(wire::read_name(&[0x80], 0).is_err());
    }

    fn name_bytes(name: &str) -> Vec<u8> {
        let mut out = Vec::new();
        for label in name.trim_end_matches('.').split('.') {
            out.push(label.len() as u8);
            out.extend_from_slice(label.as_bytes());
        }
        out.push(0);
        out
    }

    /// A response with id 7: the question (`qname`, `qtype`, class IN) and the records
    /// (owner, type, RDATA), all names uncompressed.
    fn message(qname: &str, qtype: u16, records: &[(&str, u16, Vec<u8>)]) -> Vec<u8> {
        let mut m = vec![0, 7, 0x81, 0x80, 0, 1];
        m.extend_from_slice(&(records.len() as u16).to_be_bytes());
        m.extend_from_slice(&[0, 0, 0, 0]);
        m.extend_from_slice(&name_bytes(qname));
        m.extend_from_slice(&qtype.to_be_bytes());
        m.extend_from_slice(&[0, 1]);
        for (owner, rtype, rdata) in records {
            m.extend_from_slice(&name_bytes(owner));
            m.extend_from_slice(&rtype.to_be_bytes());
            m.extend_from_slice(&[0, 1, 0, 0, 1, 0]);
            m.extend_from_slice(&(rdata.len() as u16).to_be_bytes());
            m.extend_from_slice(rdata);
        }
        m
    }

    fn srv(port: u16, target: &str) -> Vec<u8> {
        let mut r = vec![0, 0, 0, 0];
        r.extend_from_slice(&port.to_be_bytes());
        r.extend_from_slice(&name_bytes(target));
        r
    }

    const Q: &str = "_minecraft._tcp.mc.example.net";

    #[test]
    fn answers_must_echo_the_question() {
        let records =
            |m: &[u8], name: &str| wire::parse(m, 7, name).and_then(wire::Answer::into_records);
        let good = message(Q, 33, &[(Q, 33, srv(1, "a.example.net"))]);
        assert_eq!(records(&good, Q).unwrap()[0].target, "a.example.net.");
        // Case and a trailing dot do not matter.
        let upper = message(&Q.to_uppercase(), 33, &[(Q, 33, srv(1, "a.example.net"))]);
        assert_eq!(records(&upper, &format!("{Q}.")).unwrap().len(), 1);
        // Another name, another type, no question at all.
        assert!(records(&good, "_minecraft._tcp.other.net").is_err());
        let a_question = message(Q, 1, &[(Q, 33, srv(1, "a.example.net"))]);
        assert!(records(&a_question, Q).is_err());
        let mut no_question = message(Q, 33, &[]);
        no_question[5] = 0;
        no_question.truncate(12);
        assert!(records(&no_question, Q).is_err());
        // A record of another owner is not ours.
        let foreign = message(
            Q,
            33,
            &[
                ("_minecraft._tcp.evil.net", 33, srv(2, "evil.net")),
                (Q, 33, srv(1, "a.example.net")),
            ],
        );
        let r = records(&foreign, Q).unwrap();
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].port, 1);
        // A CNAME chain in the answer: the alias's records count.
        let chain = message(
            Q,
            33,
            &[
                (Q, 5, name_bytes("srv.example.net")),
                ("SRV.example.net", 33, srv(3, "b.example.net")),
                ("unrelated.net", 33, srv(4, "c.example.net")),
            ],
        );
        let r = records(&chain, Q).unwrap();
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].port, 3);
    }

    /// With TC set the answer may be cut anywhere (the TCP retry follows); without it a cut
    /// answer is malformed.
    #[test]
    fn truncated_answers_may_end_anywhere() {
        let two = [
            (Q, 33, srv(1, "a.example.net")),
            (Q, 33, srv(2, "b.example.net")),
        ];
        let whole = message(Q, 33, &two);
        let question = message(Q, 33, &[]).len();
        for cut in question..whole.len() {
            let mut m = whole[..cut].to_vec();
            assert!(wire::parse(&m, 7, Q).is_err(), "cut at {cut}, no TC");
            m[2] |= 0x02;
            let answer = wire::parse(&m, 7, Q).expect("a truncated answer");
            assert!(answer.truncated, "cut at {cut}");
        }
    }

    #[test]
    fn resolv_conf() {
        let text = "# comment\nsearch lan\nnameserver 10.0.0.1\nnameserver  ::1 \n\
                    nameserver fe80::1%eth0\nnameserver nonsense\noptions ndots:1\n";
        assert_eq!(
            parse_resolv_conf(text),
            vec![
                "10.0.0.1:53".parse::<SocketAddr>().unwrap(),
                "[::1]:53".parse().unwrap()
            ]
        );
    }

    #[test]
    fn rcodes() {
        let answer = |rcode| wire::Answer {
            truncated: false,
            rcode,
            records: Vec::new(),
        };
        assert!(answer(0).into_records().unwrap().is_empty());
        assert!(answer(3).into_records().unwrap().is_empty());
        assert!(answer(2).into_records().is_err());
    }
}
