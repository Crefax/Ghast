//! What the viewer fetches itself (the client jar, player skins and capes): directly, or through
//! the SOCKS5 proxy of [`Viewer::with_download_proxy`](crate::Viewer::with_download_proxy).

use ghast_client::connect::Socks5Proxy;
use ureq::config::ConfigBuilder;
use ureq::typestate::AgentScope;

/// An agent that connects through `proxy`, when there is one. The proxy resolves the host names
/// (nothing is looked up here but the proxy itself). There is no way back to a direct connection:
/// a proxy that does not work is an error. The errors never name the credentials.
pub(crate) fn agent(
    config: ConfigBuilder<AgentScope>,
    proxy: Option<&Socks5Proxy>,
) -> Result<ureq::Agent, String> {
    let Some(p) = proxy else {
        return Ok(config.build().into());
    };
    let host = p.addr().host();
    let host = if host.contains(':') {
        format!("[{host}]")
    } else {
        host
    };
    let mut b = ureq::Proxy::builder(ureq::ProxyProtocol::Socks5h)
        .host(&host)
        .port(p.addr().port());
    if let Some(a) = p.auth() {
        b = b.username(a.username()).password(a.password().expose());
    }
    let proxy = b.build().map_err(|e| format!("the download proxy: {e}"))?;
    Ok(config.proxy(Some(proxy)).build().into())
}
