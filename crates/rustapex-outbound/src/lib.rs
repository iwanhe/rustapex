//! Outbound HTTP with SSRF protection (E11-003, ADR-0028).
//!
//! Every request the platform makes to an address chosen by a user (webhooks today, REST data
//! sources later) goes through [`OutboundClient`]. It refuses:
//!
//! - schemes other than `https` (plain `http` only for hosts listed as private, for local
//!   development and tests), and URLs with a user name or password;
//! - hosts outside the allowlist, when one is configured;
//! - loopback, private, link-local (including the cloud metadata address `169.254.169.254`),
//!   shared, multicast, documentation and reserved addresses, written as literals or reached
//!   through DNS, unless the host is listed as private.
//!
//! The name is resolved once, every address is checked, and the connection is pinned to the
//! checked addresses, so a DNS answer that changes between check and connect (DNS rebinding)
//! cannot reach an internal address. Redirects are never followed, environment proxies are
//! ignored, and connect and total timeouts always apply. Response bodies are read up to
//! [`MAX_RESPONSE_BYTES`] and discarded: callers only learn the status code.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use reqwest::redirect::Policy;
use url::Host;
use url::Url;

/// Most bytes of a response body read before the connection is dropped.
pub const MAX_RESPONSE_BYTES: usize = 64 * 1024;

/// Why an outbound request was refused or failed.
#[derive(Debug, thiserror::Error)]
pub enum OutboundError {
    /// The URL is malformed or a policy setting is invalid.
    #[error("{0}")]
    Invalid(String),
    /// The policy refuses this destination.
    #[error("blocked: {0}")]
    Blocked(String),
    /// The host name could not be resolved.
    #[error("could not resolve {0}")]
    Resolve(String),
    /// Connecting or receiving the response took too long.
    #[error("timed out")]
    Timeout,
    /// The connection failed or the response could not be read.
    #[error("request failed: {0}")]
    Request(String),
}

/// Which destinations outbound requests may reach.
#[derive(Debug, Clone)]
pub struct OutboundPolicy {
    /// Lower-case host names (`example.com`), suffix patterns (`*.example.com`) or IP literals.
    /// Empty means any public host.
    allowed_hosts: Vec<String>,
    /// Lower-case host names or IP literals that may resolve to non-public addresses and may
    /// use plain `http`. For development and tests; empty in production.
    private_hosts: Vec<String>,
    connect_timeout: Duration,
    timeout: Duration,
}

impl Default for OutboundPolicy {
    fn default() -> Self {
        Self {
            allowed_hosts: Vec::new(),
            private_hosts: Vec::new(),
            connect_timeout: Duration::from_secs(5),
            timeout: Duration::from_secs(10),
        }
    }
}

/// A URL the policy accepts, before DNS resolution.
#[derive(Debug, Clone)]
pub struct CheckedUrl {
    url: Url,
    host: String,
    private: bool,
}

impl CheckedUrl {
    #[must_use]
    pub fn url(&self) -> &Url {
        &self.url
    }

    /// The lower-case host name or IP literal.
    #[must_use]
    pub fn host(&self) -> &str {
        &self.host
    }
}

/// Whether `host` (lower case) matches `pattern`: the same host name or IP literal, or for
/// `*.example.com` a subdomain of `example.com` (not `example.com` itself).
#[must_use]
pub fn host_matches(pattern: &str, host: &str) -> bool {
    pattern
        .strip_prefix("*.")
        .map_or(pattern == host, |suffix| {
            host.len() > suffix.len()
                && host.ends_with(suffix)
                && host.as_bytes()[host.len() - suffix.len() - 1] == b'.'
        })
}

impl OutboundPolicy {
    /// A policy with the given allowlist and private hosts (see the field docs). Entries are
    /// trimmed and lower-cased; an entry with a scheme, port, path or user name is refused.
    pub fn new<A, P>(allowed_hosts: A, private_hosts: P) -> Result<Self, OutboundError>
    where
        A: IntoIterator,
        A::Item: AsRef<str>,
        P: IntoIterator,
        P::Item: AsRef<str>,
    {
        let allowed_hosts = normalise(allowed_hosts, true)?;
        let private_hosts = normalise(private_hosts, false)?;
        Ok(Self {
            allowed_hosts,
            private_hosts,
            ..Self::default()
        })
    }

    /// Replaces the total request timeout (connect timeout is the smaller of 5 s and this).
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self.connect_timeout = self.connect_timeout.min(timeout);
        self
    }

    #[must_use]
    pub fn timeout(&self) -> Duration {
        self.timeout
    }

    #[must_use]
    pub fn allowed_hosts(&self) -> &[String] {
        &self.allowed_hosts
    }

    #[must_use]
    pub fn private_hosts(&self) -> &[String] {
        &self.private_hosts
    }

    /// Checks everything that does not need DNS: scheme, credentials, allowlist and literal
    /// addresses. Used when a webhook is registered and again before every request.
    pub fn check_url(&self, raw: &str) -> Result<CheckedUrl, OutboundError> {
        let url = Url::parse(raw.trim())
            .map_err(|e| OutboundError::Invalid(format!("invalid URL: {e}")))?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err(OutboundError::Blocked(format!(
                "scheme `{}` is not allowed; use https",
                url.scheme()
            )));
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(OutboundError::Blocked(
                "URLs must not contain a user name or password".to_owned(),
            ));
        }
        let (host, literal) = match url.host() {
            Some(Host::Domain(d)) => (d.trim_end_matches('.').to_ascii_lowercase(), None),
            Some(Host::Ipv4(ip)) => (ip.to_string(), Some(IpAddr::V4(ip))),
            Some(Host::Ipv6(ip)) => (ip.to_string(), Some(IpAddr::V6(ip))),
            None => return Err(OutboundError::Invalid("the URL has no host".to_owned())),
        };
        if host.is_empty() {
            return Err(OutboundError::Invalid("the URL has no host".to_owned()));
        }
        let private = self.private_hosts.contains(&host);
        match url.scheme() {
            "https" => {}
            "http" if private => {}
            "http" => {
                return Err(OutboundError::Blocked(format!(
                    "plain http is not allowed for {host}; use https"
                )));
            }
            other => {
                return Err(OutboundError::Blocked(format!(
                    "scheme `{other}` is not allowed; use https"
                )));
            }
        }
        if !private && !self.allowed_hosts.is_empty() && !self.allows(&host) {
            return Err(OutboundError::Blocked(format!(
                "{host} is not in the outbound host allowlist"
            )));
        }
        if !private {
            if let Some(ip) = literal {
                if !is_public(ip) {
                    return Err(OutboundError::Blocked(format!(
                        "{ip} is not a public address"
                    )));
                }
            } else if host == "localhost" || host.ends_with(".localhost") {
                return Err(OutboundError::Blocked(format!(
                    "{host} is not a public host"
                )));
            }
        }
        Ok(CheckedUrl { url, host, private })
    }

    fn allows(&self, host: &str) -> bool {
        self.allowed_hosts.iter().any(|p| host_matches(p, host))
    }

    /// Resolves a checked URL's host and returns the addresses to connect to (empty for an IP
    /// literal). Every resolved address must be public unless the host is listed as private.
    pub async fn resolve(&self, checked: &CheckedUrl) -> Result<Vec<SocketAddr>, OutboundError> {
        let Some(Host::Domain(_)) = checked.url.host() else {
            return Ok(Vec::new());
        };
        let port = checked.url.port_or_known_default().unwrap_or(443);
        let addrs: Vec<SocketAddr> = tokio::time::timeout(
            self.connect_timeout,
            tokio::net::lookup_host((checked.host.as_str(), port)),
        )
        .await
        .map_err(|_| OutboundError::Timeout)?
        .map_err(|_| OutboundError::Resolve(checked.host.clone()))?
        .collect();
        if addrs.is_empty() {
            return Err(OutboundError::Resolve(checked.host.clone()));
        }
        if !checked.private
            && let Some(bad) = addrs.iter().find(|a| !is_public(a.ip()))
        {
            return Err(OutboundError::Blocked(format!(
                "{} resolves to {}, which is not a public address",
                checked.host,
                bad.ip()
            )));
        }
        Ok(addrs)
    }
}

/// Trims and lower-cases host patterns (names, `*.` suffix patterns, IP literals), refusing an
/// entry with a scheme, port, path or user name: the form [`host_matches`] expects.
pub fn host_patterns<I>(entries: I) -> Result<Vec<String>, OutboundError>
where
    I: IntoIterator,
    I::Item: AsRef<str>,
{
    normalise(entries, true)
}

fn normalise<I>(entries: I, patterns: bool) -> Result<Vec<String>, OutboundError>
where
    I: IntoIterator,
    I::Item: AsRef<str>,
{
    let mut out = Vec::new();
    for entry in entries {
        let e = entry
            .as_ref()
            .trim()
            .trim_end_matches('.')
            .to_ascii_lowercase();
        if e.is_empty() {
            continue;
        }
        let name = if patterns {
            e.strip_prefix("*.").unwrap_or(&e)
        } else {
            &e
        };
        let literal = name.parse::<IpAddr>().is_ok();
        let valid = !name.is_empty()
            && (literal
                || name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.'));
        if !valid || (literal && name != e) {
            return Err(OutboundError::Invalid(format!(
                "`{e}` is not a host name{}",
                if patterns {
                    ", `*.` suffix pattern or IP address"
                } else {
                    " or IP address"
                }
            )));
        }
        out.push(e);
    }
    Ok(out)
}

/// Whether `ip` is a globally routable unicast address.
#[must_use]
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => is_public_v6(v6),
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(a == 0                                   // "this" network
        || a == 10                             // private
        || a == 127                            // loopback
        || (a == 100 && (64..128).contains(&b)) // shared address space (CGNAT)
        || (a == 169 && b == 254)              // link-local, cloud metadata
        || (a == 172 && (16..32).contains(&b)) // private
        || (a == 192 && b == 0 && c == 0)      // IETF protocol assignments
        || (a == 192 && b == 0 && c == 2)      // documentation
        || (a == 192 && b == 88 && c == 99)    // 6to4 relay anycast
        || (a == 192 && b == 168)              // private
        || (a == 198 && (b == 18 || b == 19))  // benchmarking
        || (a == 198 && b == 51 && c == 100)   // documentation
        || (a == 203 && b == 0 && c == 113)    // documentation
        || a >= 224) // multicast, reserved, broadcast
}

fn is_public_v6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_public_v4(v4);
    }
    let s = ip.segments();
    // NAT64 well-known prefix carries an IPv4 address in its last 32 bits.
    if s[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
        return is_public_v4(Ipv4Addr::new(
            (s[6] >> 8) as u8,
            s[6] as u8,
            (s[7] >> 8) as u8,
            s[7] as u8,
        ));
    }
    !(ip.is_unspecified()
        || ip.is_loopback()
        || s[..6] == [0; 6]                    // IPv4-compatible (deprecated)
        || (s[0] == 0x64 && s[1] == 0xff9b)    // local-use NAT64 64:ff9b:1::/48
        || s[..4] == [0x100, 0, 0, 0]          // discard-only
        || (s[0] == 0x2001 && s[1] < 0x200)    // IETF protocol assignments, Teredo
        || (s[0] == 0x2001 && s[1] == 0xdb8)   // documentation
        || s[0] == 0x2002                      // 6to4 (embeds an IPv4 address)
        || (s[0] & 0xfe00) == 0xfc00           // unique local
        || (s[0] & 0xffc0) == 0xfe80           // link-local
        || (s[0] & 0xffc0) == 0xfec0           // site-local (deprecated)
        || (s[0] & 0xff00) == 0xff00) // multicast
}

/// The part of a response the caller learns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutboundResponse {
    pub status: u16,
}

impl OutboundResponse {
    #[must_use]
    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

/// Sends requests within an [`OutboundPolicy`].
#[derive(Debug, Clone)]
pub struct OutboundClient {
    policy: Arc<OutboundPolicy>,
    user_agent: String,
}

impl OutboundClient {
    #[must_use]
    pub fn new(policy: OutboundPolicy, user_agent: impl Into<String>) -> Self {
        Self {
            policy: Arc::new(policy),
            user_agent: user_agent.into(),
        }
    }

    #[must_use]
    pub fn policy(&self) -> &OutboundPolicy {
        &self.policy
    }

    /// POSTs `body` to `url` with `headers`. Any status is a response; only refusals,
    /// timeouts and transport failures are errors.
    pub async fn post(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        body: Vec<u8>,
    ) -> Result<OutboundResponse, OutboundError> {
        let checked = self.policy.check_url(url)?;
        let addrs = self.policy.resolve(&checked).await?;

        let mut builder = reqwest::Client::builder()
            .no_proxy()
            .redirect(Policy::none())
            .connect_timeout(self.policy.connect_timeout)
            .timeout(self.policy.timeout)
            .user_agent(self.user_agent.clone());
        if !addrs.is_empty() {
            // Connect only to the checked addresses, whatever DNS answers later.
            builder = builder.resolve_to_addrs(&checked.host, &addrs);
        }
        let client = builder
            .build()
            .map_err(|e| OutboundError::Request(e.without_url().to_string()))?;

        let mut map = HeaderMap::new();
        for (name, value) in headers {
            let name = HeaderName::from_bytes(name.as_bytes())
                .map_err(|_| OutboundError::Invalid(format!("invalid header name `{name}`")))?;
            let value = HeaderValue::from_str(value).map_err(|_| {
                OutboundError::Invalid(format!("invalid value for header `{name}`"))
            })?;
            map.insert(name, value);
        }

        let mut res = client
            .post(checked.url.clone())
            .headers(map)
            .body(body)
            .send()
            .await
            .map_err(transport_error)?;
        let status = res.status().as_u16();
        let mut read = 0usize;
        while read < MAX_RESPONSE_BYTES {
            match res.chunk().await {
                Ok(Some(chunk)) => read += chunk.len(),
                Ok(None) => break,
                // The status is known; a body that fails to arrive does not change it.
                Err(e) if e.is_timeout() => return Err(OutboundError::Timeout),
                Err(_) => break,
            }
        }
        Ok(OutboundResponse { status })
    }
}

fn transport_error(e: reqwest::Error) -> OutboundError {
    if e.is_timeout() {
        OutboundError::Timeout
    } else {
        let e = e.without_url();
        let mut message = e.to_string();
        let mut source = std::error::Error::source(&e);
        while let Some(s) = source {
            message.push_str(": ");
            message.push_str(&s.to_string());
            source = s.source();
        }
        OutboundError::Request(message)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    fn blocked(policy: &OutboundPolicy, url: &str) -> bool {
        matches!(policy.check_url(url), Err(OutboundError::Blocked(_)))
    }

    #[test]
    fn classifies_addresses() {
        for public in [
            "8.8.8.8",
            "1.1.1.1",
            "2606:4700:4700::1111",
            "100.63.255.255",
        ] {
            assert!(is_public(public.parse().unwrap()), "{public} is public");
        }
        for internal in [
            "0.0.0.0",
            "10.1.2.3",
            "127.0.0.1",
            "100.64.0.1",
            "169.254.169.254",
            "172.16.0.1",
            "172.31.255.255",
            "192.0.0.8",
            "192.0.2.1",
            "192.168.1.1",
            "198.18.0.1",
            "224.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "::ffff:127.0.0.1",
            "::ffff:169.254.169.254",
            "::127.0.0.1",
            "64:ff9b::a9fe:a9fe",
            "2001:db8::1",
            "2002:7f00:1::",
            "fc00::1",
            "fd12:3456::1",
            "fe80::1",
            "ff02::1",
        ] {
            assert!(
                !is_public(internal.parse().unwrap()),
                "{internal} is not public"
            );
        }
        assert!(is_public("64:ff9b::808:808".parse().unwrap()));
    }

    #[test]
    fn blocks_internal_literals_and_obfuscated_forms() {
        let p = OutboundPolicy::default();
        for url in [
            "https://169.254.169.254/latest/meta-data/",
            "https://127.0.0.1/",
            "https://2130706433/", // 127.0.0.1 as a number
            "https://0x7f.0.0.1/", // hexadecimal
            "https://0177.0.0.1/", // octal
            "https://10.0.0.1:8443/hook",
            "https://[::1]/",
            "https://[::ffff:a9fe:a9fe]/",
            "https://localhost/",
            "https://api.localhost/",
        ] {
            assert!(blocked(&p, url), "{url} must be blocked");
        }
        assert!(p.check_url("https://hooks.example.com/x?y=1").is_ok());
        assert!(p.check_url("https://8.8.8.8/").is_ok());
    }

    #[test]
    fn requires_https_and_no_credentials() {
        let p = OutboundPolicy::default();
        assert!(blocked(&p, "http://hooks.example.com/"));
        assert!(blocked(&p, "ftp://hooks.example.com/"));
        assert!(blocked(&p, "file:///etc/passwd"));
        assert!(blocked(&p, "https://user:pass@hooks.example.com/"));
        assert!(blocked(&p, "https://token@hooks.example.com/"));
        assert!(matches!(
            p.check_url("not a url"),
            Err(OutboundError::Invalid(_))
        ));
    }

    #[test]
    fn allowlist_matches_names_and_suffixes() {
        let p = OutboundPolicy::new(["hooks.example.com", "*.partner.test"], [""; 0]).unwrap();
        assert!(p.check_url("https://hooks.example.com/a").is_ok());
        assert!(p.check_url("https://HOOKS.example.com./a").is_ok());
        assert!(p.check_url("https://a.partner.test/").is_ok());
        assert!(p.check_url("https://a.b.partner.test/").is_ok());
        assert!(blocked(&p, "https://partner.test/"));
        assert!(blocked(&p, "https://evilpartner.test/"));
        assert!(blocked(&p, "https://example.com/"));
        assert!(blocked(&p, "https://hooks.example.com.evil.test/"));
    }

    #[test]
    fn private_hosts_may_use_http_and_internal_addresses() {
        let p = OutboundPolicy::new([""; 0], ["receiver", "127.0.0.1"]).unwrap();
        assert!(p.check_url("http://receiver:8080/hook").is_ok());
        assert!(p.check_url("http://127.0.0.1:9/").is_ok());
        assert!(blocked(&p, "http://127.0.0.2/"));
        assert!(blocked(&p, "http://other/"));
        // Private hosts are allowed even when an allowlist exists.
        let p = OutboundPolicy::new(["hooks.example.com"], ["receiver"]).unwrap();
        assert!(p.check_url("http://receiver/").is_ok());
    }

    #[tokio::test]
    async fn names_resolving_to_internal_addresses_are_blocked() {
        // Bypasses the `localhost` shortcut in `check_url` to exercise the DNS check itself.
        let p = OutboundPolicy::default();
        let checked = CheckedUrl {
            url: Url::parse("https://localhost/").unwrap(),
            host: "localhost".to_owned(),
            private: false,
        };
        assert!(matches!(
            p.resolve(&checked).await,
            Err(OutboundError::Blocked(m)) if m.contains("not a public address")
        ));
        let listed = CheckedUrl {
            private: true,
            ..checked
        };
        let addrs = p.resolve(&listed).await.unwrap();
        assert!(!addrs.is_empty() && addrs.iter().all(|a| a.ip().is_loopback()));
    }

    #[test]
    fn refuses_malformed_settings() {
        for bad in [
            "https://x.test",
            "x.test:443",
            "x.test/path",
            "user@x.test",
            "*",
            "*.",
            "a b",
        ] {
            assert!(
                OutboundPolicy::new([bad], [""; 0]).is_err(),
                "`{bad}` must be refused"
            );
        }
        assert!(OutboundPolicy::new([""; 0], ["*.x.test"]).is_err());
        assert!(OutboundPolicy::new([" ", "Hooks.Example.com", "10.0.0.1"], ["::1"]).is_ok());
    }
}
