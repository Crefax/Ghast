//! The pack download's own small HTTP/1.1 GET client: the request head the real client's
//! `HttpURLConnection` writes (`sun.net.www.protocol.http.HttpURLConnection.writeRequests`:
//! the request line, the properties the game set in its map's iteration order, then the
//! runtime's `User-Agent` if the game set none, `Host`, `Accept` and `Connection`), and a
//! response reader for `Content-Length`, chunked and close-delimited bodies.

use std::io;
use std::sync::{Arc, OnceLock};

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite};
use url::{Position, Url};

/// A connection: plain TCP, a SOCKS5 tunnel or TLS over either.
pub(super) trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

/// The Java runtime a version's client ran on: what `HttpURLConnection` adds by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Runtime<'a> {
    /// `User-Agent` when the game sets none (`Java/<java.version>`).
    pub(super) agent: &'a str,
    /// The `Accept` line.
    pub(super) accept: &'static str,
}

/// The launcher's `jre-legacy`: 1.8 – 1.16. Its Windows x64 build is 8u51 (the runtime
/// manifest's `release` file: `JAVA_VERSION="1.8.0_51"`); Linux and macOS get other updates.
pub(super) const JAVA_8: Runtime<'static> = Runtime {
    agent: "Java/1.8.0_51",
    accept: "text/html, image/gif, image/jpeg, *; q=.2, */*; q=.2",
};

/// Java 25 (`java-runtime-epsilon`): 26.x. The game always sets its own `User-Agent` there.
pub(super) const JAVA_25: Runtime<'static> = Runtime {
    agent: "Java/25",
    accept: "*/*",
};

/// The head of a GET of `url`: `props` are the request properties in the order the game set
/// them. Fails on a value with a line break (`HttpURLConnection` refuses those too).
pub(super) fn request_head(
    url: &Url,
    props: &[(&'static str, String)],
    runtime: Runtime<'_>,
) -> Result<Vec<u8>, String> {
    let target = &url[Position::BeforePath..Position::AfterQuery];
    let target = if target.is_empty() { "/" } else { target };
    let host = url.host_str().ok_or("URL without a host")?;
    let mut head = format!("GET {target} HTTP/1.1\r\n");
    let mut line = |name: &str, value: &str| -> Result<(), String> {
        if value.contains(['\r', '\n']) {
            return Err(format!("the {name} header holds a line break"));
        }
        head.push_str(name);
        head.push_str(": ");
        head.push_str(value);
        head.push_str("\r\n");
        Ok(())
    };
    for (name, value) in props {
        line(name, value)?;
    }
    if !props
        .iter()
        .any(|(n, _)| n.eq_ignore_ascii_case("User-Agent"))
    {
        line("User-Agent", runtime.agent)?;
    }
    // `url` leaves the port out when it is the scheme's default, like `HttpURLConnection`.
    match url.port() {
        Some(port) => line("Host", &format!("{host}:{port}"))?,
        None => line("Host", host)?,
    }
    line("Accept", runtime.accept)?;
    line("Connection", "keep-alive")?;
    head.push_str("\r\n");
    Ok(head.into_bytes())
}

/// The statuses `HttpURLConnection` follows (`followRedirect`: 300 – 307 but 304, 305 and 306;
/// 308 is not one of them).
pub(super) const fn is_redirect(status: u16) -> bool {
    matches!(status, 300..=303 | 307)
}

/// The largest response head read.
const MAX_HEAD: usize = 64 * 1024;
/// The largest chunk-size or trailer line read.
const MAX_LINE: usize = 4096;
/// The most interim (1xx) heads skipped before the response's own.
const MAX_INTERIM: usize = 5;
/// The most trailer lines after a chunked body.
const MAX_TRAILERS: u16 = 100;

#[cfg(test)]
thread_local! {
    /// How often this thread ran the head parser.
    static PARSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A response: its status line and headers are read, the body is next.
pub(super) struct Response {
    pub(super) status: u16,
    pub(super) location: Option<String>,
    /// `Content-Length`, when the body is framed by it.
    pub(super) length: Option<u64>,
    pub(super) body: Body,
}

/// How the body ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Framing {
    /// This many bytes are left.
    Length(u64),
    /// At the connection's close.
    Close,
    /// Chunked: a size line is next.
    ChunkSize,
    /// Chunked: this many bytes of the current chunk are left.
    ChunkData(u64),
    /// Chunked: the line break after a chunk is next.
    ChunkEnd,
    /// Chunked: trailer lines up to the empty one are next; this many were read.
    Trailers(u16),
    /// The body has ended.
    Done,
}

/// A response body being read.
pub(super) struct Body {
    io: Box<dyn Io>,
    /// Received bytes; those before `start` are consumed.
    buf: Vec<u8>,
    start: usize,
    framing: Framing,
}

/// Reads the response head from `io`.
pub(super) async fn read_response(io: Box<dyn Io>) -> Result<Response, String> {
    let mut body = Body {
        io,
        buf: Vec::with_capacity(16 * 1024),
        start: 0,
        framing: Framing::Close,
    };
    // Interim (1xx) heads skipped so far.
    let mut interim = 0;
    // The start of `buf` searched for the head's end without finding it.
    let mut scanned = 0;
    loop {
        // Parse only once the head can be complete: a trickled head is scanned once, not
        // parsed again after every read.
        let Some(end) = head_end(&body.buf, scanned) else {
            if body.buf.len() >= MAX_HEAD {
                return Err("bad response: head too long".to_owned());
            }
            scanned = body.buf.len().saturating_sub(2);
            if !body.fill().await.map_err(|e| e.to_string())? {
                return Err("the connection closed before the response head".to_owned());
            }
            continue;
        };
        let mut headers = [httparse::EMPTY_HEADER; 100];
        let mut r = httparse::Response::new(&mut headers);
        #[cfg(test)]
        PARSES.with(|p| p.set(p.get() + 1));
        match r
            .parse(&body.buf)
            .map_err(|e| format!("bad response: {e}"))?
        {
            httparse::Status::Complete(n) => {
                let status = r.code.ok_or("bad response: no status")?;
                if matches!(status, 100 | 102..=199) {
                    // `HttpClient` drops an interim answer (`100 Continue`, `103 Early Hints`)
                    // and reads the next head; 101 is not one.
                    interim += 1;
                    if interim > MAX_INTERIM {
                        return Err("bad response: too many interim heads".to_owned());
                    }
                    body.buf.drain(..n);
                    scanned = 0;
                    continue;
                }
                let mut location = None;
                let mut length = None;
                let mut chunked = false;
                let mut encoded = false;
                for h in r.headers.iter() {
                    // Only the headers read here are decoded, as ISO-8859-1 like Java; the
                    // bytes of every other header do not matter.
                    let read = ["Location", "Content-Length", "Transfer-Encoding"];
                    if !read.iter().any(|n| h.name.eq_ignore_ascii_case(n)) {
                        continue;
                    }
                    let value = latin1(h.value);
                    let value = value.trim();
                    if h.name.eq_ignore_ascii_case("Location") {
                        location = Some(value.to_owned());
                    } else if h.name.eq_ignore_ascii_case("Content-Length") {
                        let len: u64 = value
                            .parse()
                            .map_err(|_| format!("bad response: Content-Length {value}"))?;
                        if length.is_some_and(|l| l != len) {
                            return Err("bad response: two Content-Lengths".to_owned());
                        }
                        length = Some(len);
                    } else if h.name.eq_ignore_ascii_case("Transfer-Encoding") {
                        encoded = true;
                        chunked = value
                            .rsplit(',')
                            .next()
                            .is_some_and(|c| c.trim().eq_ignore_ascii_case("chunked"));
                    }
                }
                body.start = n;
                body.framing = if matches!(status, 100..=199 | 204 | 304) {
                    Framing::Done
                } else if chunked {
                    Framing::ChunkSize
                } else if encoded {
                    Framing::Close
                } else {
                    length.map_or(Framing::Close, Framing::Length)
                };
                let length = match body.framing {
                    Framing::Length(n) => Some(n),
                    Framing::Done => Some(0),
                    _ => None,
                };
                return Ok(Response {
                    status,
                    location,
                    length,
                    body,
                });
            }
            // The empty line found does not end the head: search on after it.
            httparse::Status::Partial => scanned = end + 1,
        }
    }
}

/// Where the first empty line at or after `from` starts (the `\n` ending the line before
/// it): the head can be complete only from there on. Like the parser, a line may end in
/// `\r\n` or a bare `\n`.
fn head_end(buf: &[u8], from: usize) -> Option<usize> {
    let tail = buf.get(from..)?;
    tail.iter()
        .enumerate()
        .find(|&(i, &b)| {
            b == b'\n' && (tail[i + 1..].starts_with(b"\n") || tail[i + 1..].starts_with(b"\r\n"))
        })
        .map(|(i, _)| from + i)
}

/// A header value read as ISO-8859-1.
fn latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| char::from(b)).collect()
}

impl Body {
    /// The bytes received and not yet consumed.
    fn pending(&self) -> &[u8] {
        &self.buf[self.start..]
    }

    /// Reads more from the connection; `false` at its end.
    async fn fill(&mut self) -> io::Result<bool> {
        if self.start == self.buf.len() {
            self.buf.clear();
            self.start = 0;
        } else if self.start >= 32 * 1024 {
            self.buf.drain(..self.start);
            self.start = 0;
        }
        self.buf.reserve(16 * 1024);
        Ok(self.io.read_buf(&mut self.buf).await? > 0)
    }

    /// Like [`Body::fill`], but the connection's end is an error.
    async fn need_more(&mut self) -> Result<(), String> {
        if self.fill().await.map_err(|e| e.to_string())? {
            Ok(())
        } else {
            Err("the connection closed before the end of the body".to_owned())
        }
    }

    /// Consumes up to `max` pending bytes and returns their range in `buf`.
    fn take(&mut self, max: u64) -> (usize, usize) {
        let n = usize::try_from(max).map_or(self.pending().len(), |m| m.min(self.pending().len()));
        let s = self.start;
        self.start += n;
        (s, s + n)
    }

    /// Consumes one line (without its `\r\n`) once it is pending.
    async fn line(&mut self) -> Result<(usize, usize), String> {
        loop {
            if let Some(i) = self.pending().windows(2).position(|w| w == b"\r\n") {
                let s = self.start;
                self.start += i + 2;
                return Ok((s, s + i));
            }
            if self.pending().len() > MAX_LINE {
                return Err("bad chunked body: line too long".to_owned());
            }
            self.need_more().await?;
        }
    }

    /// The next piece of the body, `None` at its end.
    pub(super) async fn chunk(&mut self) -> Result<Option<&[u8]>, String> {
        loop {
            match self.framing {
                Framing::Done | Framing::Length(0) => return Ok(None),
                Framing::Length(left) => {
                    if self.pending().is_empty() {
                        self.need_more().await?;
                    }
                    let (s, e) = self.take(left);
                    self.framing = Framing::Length(left - (e - s) as u64);
                    return Ok(Some(&self.buf[s..e]));
                }
                Framing::Close => {
                    if self.pending().is_empty() && !self.fill().await.map_err(|e| e.to_string())? {
                        self.framing = Framing::Done;
                        return Ok(None);
                    }
                    let (s, e) = self.take(u64::MAX);
                    return Ok(Some(&self.buf[s..e]));
                }
                Framing::ChunkSize => {
                    let (s, e) = self.line().await?;
                    let line = &self.buf[s..e];
                    let digits = line.split(|&b| b == b';').next().unwrap_or_default();
                    let size = std::str::from_utf8(digits)
                        .ok()
                        .and_then(|d| u64::from_str_radix(d.trim(), 16).ok())
                        .ok_or("bad chunked body: chunk size")?;
                    self.framing = if size == 0 {
                        Framing::Trailers(0)
                    } else {
                        Framing::ChunkData(size)
                    };
                }
                Framing::ChunkData(left) => {
                    if self.pending().is_empty() {
                        self.need_more().await?;
                    }
                    let (s, e) = self.take(left);
                    let left = left - (e - s) as u64;
                    self.framing = if left == 0 {
                        Framing::ChunkEnd
                    } else {
                        Framing::ChunkData(left)
                    };
                    return Ok(Some(&self.buf[s..e]));
                }
                Framing::ChunkEnd => {
                    let (s, e) = self.line().await?;
                    if s != e {
                        return Err("bad chunked body: no line break after a chunk".to_owned());
                    }
                    self.framing = Framing::ChunkSize;
                }
                Framing::Trailers(read) => {
                    let (s, e) = self.line().await?;
                    self.framing = if s == e {
                        Framing::Done
                    } else if read >= MAX_TRAILERS {
                        return Err("bad chunked body: too many trailer lines".to_owned());
                    } else {
                        Framing::Trailers(read + 1)
                    };
                }
            }
        }
    }
}

/// TLS for https: the bundled web PKI roots, rustls with ring, no ALPN (http/1.1 only, like
/// `HttpsURLConnection`). Built once per process.
pub(super) fn tls() -> tokio_rustls::TlsConnector {
    static CONFIG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
    let config = CONFIG.get_or_init(|| {
        let roots = rustls::RootCertStore {
            roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
        };
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        Arc::new(
            rustls::ClientConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .expect("ring supports the default TLS versions")
                .with_root_certificates(roots)
                .with_no_client_auth(),
        )
    });
    tokio_rustls::TlsConnector::from(config.clone())
}

#[cfg(test)]
mod tests;
