//! The publish target: an edge host, its secret and the plugin's
//! `EdgePublisher` for it (ADR-0006).

use std::fmt;

use autumn_plugin_cloudflare::{EdgePublisher, PublishError, PublishSecret};

/// Why a publish target is not valid.
#[derive(Debug, thiserror::Error)]
pub enum TargetError {
    /// The plugin refuses the URL or the secret.
    #[error("bad publish target: {0}")]
    Publish(#[from] PublishError),
    /// The URL has more than a scheme, a host and a port.
    #[error("bad publish target: `{0}` is not http(s)://host[:port]")]
    Url(String),
}

/// Where the confluence publishes: an edge host and a publisher for it.
#[derive(Clone)]
pub struct EdgeTarget {
    url: String,
    host: String,
    publisher: EdgePublisher,
}

impl fmt::Debug for EdgeTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EdgeTarget")
            .field("url", &self.url)
            .finish_non_exhaustive()
    }
}

impl EdgeTarget {
    /// A target at `url` with `secret`.
    ///
    /// # Errors
    ///
    /// [`TargetError::Publish`] when the plugin refuses the URL (not
    /// `https`, and not `http` on loopback) or the secret (less than 16
    /// bytes). [`TargetError::Url`] for a URL with more than a scheme, a
    /// host and a port.
    pub fn new(url: &str, secret: &str) -> Result<Self, TargetError> {
        let publisher = EdgePublisher::new(url, PublishSecret::new(secret)?)?;
        Self::from_publisher(url, publisher)
    }

    /// A target at `url` that sends with `publisher`. The caller makes
    /// `publisher` for the same URL, for example with
    /// [`EdgePublisher::from_env`].
    ///
    /// # Errors
    ///
    /// [`TargetError::Url`] for a URL with more than a scheme, a host and a
    /// port.
    pub fn from_publisher(url: &str, publisher: EdgePublisher) -> Result<Self, TargetError> {
        let url = url.trim_end_matches('/');
        let host = base_host(url).ok_or_else(|| TargetError::Url(url.to_owned()))?;
        Ok(Self {
            url: url.to_owned(),
            host,
            publisher,
        })
    }

    /// The URL.
    #[must_use]
    pub fn url(&self) -> &str {
        &self.url
    }

    /// The host, in lower case, with no brackets and no port.
    #[must_use]
    pub fn host(&self) -> &str {
        &self.host
    }

    /// `true` when the host is `localhost` or a loopback address.
    #[must_use]
    pub fn is_loopback(&self) -> bool {
        self.host == "localhost"
            || self
                .host
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.to_canonical().is_loopback())
    }

    /// The publisher.
    #[must_use]
    pub const fn publisher(&self) -> &EdgePublisher {
        &self.publisher
    }
}

/// The host of `base` when it is `http(s)://host[:port]` and nothing more.
fn base_host(base: &str) -> Option<String> {
    let authority = base
        .strip_prefix("http://")
        .or_else(|| base.strip_prefix("https://"))?;
    let (host, port) = if let Some(rest) = authority.strip_prefix('[') {
        let (host, after) = rest.split_once(']')?;
        let valid = !host.is_empty() && host.chars().all(|c| c.is_ascii_hexdigit() || c == ':');
        let port = match after {
            "" => None,
            _ => Some(after.strip_prefix(':')?),
        };
        (valid.then_some(host)?, port)
    } else {
        let (host, port) = authority
            .split_once(':')
            .map_or((authority, None), |(h, p)| (h, Some(p)));
        let valid = !host.is_empty()
            && host
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.'));
        (valid.then_some(host)?, port)
    };
    if let Some(port) = port {
        port.parse::<u16>().ok()?;
    }
    Some(host.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::base_host;

    #[test]
    fn a_target_url_is_a_scheme_a_host_and_a_port_only() {
        for bad in [
            "http://evil.example/path",
            "http://evil.example#frag",
            "http://user@127.0.0.1:9",
            "http://127.0.0.1:99999",
            "http://127.0.0.1:",
            "http://[::1]junk",
            "http://",
            "ftp://x",
        ] {
            assert_eq!(base_host(bad), None, "{bad}");
        }
        assert_eq!(base_host("http://[::1]:8787").as_deref(), Some("::1"));
        assert_eq!(
            base_host("https://Edge.Example").as_deref(),
            Some("edge.example")
        );
        assert_eq!(
            base_host("http://localhost:9").as_deref(),
            Some("localhost")
        );
    }
}
