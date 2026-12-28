// SPDX-License-Identifier: MPL-2.0

use std::net::{Ipv4Addr, Ipv6Addr};
use url::{Host, Url};

#[cfg(not(feature = "mse"))]
pub const USAGE: &str = "Usage: webrust2-native <HTTPS URL or HTTP loopback IP URL>";

pub fn allowed(url: &Url) -> bool {
    if !url.username().is_empty() || url.password().is_some() || !url.has_host() {
        return false;
    }
    match (url.scheme(), url.host()) {
        ("https", _) => true,
        ("http", Some(Host::Ipv4(ip))) => ip.is_loopback(),
        ("http", Some(Host::Ipv6(ip))) => ip.is_loopback(),
        _ => false,
    }
}

pub fn parse(raw: &str) -> Option<Url> {
    if raw.contains(|c: char| c.is_control() || c.is_whitespace() || c == '\\') {
        return None;
    }
    let (_, rest) = raw.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    if !allowed(&url) {
        return None;
    }
    // The URL parser accepts legacy numeric hosts such as 127.1 and 2130706433.
    // Require an explicit IPv4 or bracketed IPv6 literal for the HTTP exception.
    if url.scheme() == "http" {
        let loopback = if let Some(v6) = authority.strip_prefix('[') {
            v6.split_once(']')?
                .0
                .parse::<Ipv6Addr>()
                .ok()?
                .is_loopback()
        } else {
            authority
                .split(':')
                .next()?
                .parse::<Ipv4Addr>()
                .ok()?
                .is_loopback()
        };
        if !loopback {
            return None;
        }
    }
    Some(url)
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn accepts_explicit_destinations() {
        for url in [
            "https://example.org/path?q=a%20b#anchor",
            "https://example.org/@person",
            "http://127.0.0.1:8000/",
            "http://[::1]:8080/",
        ] {
            assert!(parse(url).is_some(), "{url}");
        }
    }

    #[test]
    fn rejects_implicit_or_unsafe_destinations() {
        for url in [
            "",
            "https:example.org",
            "https:///example.org",
            "file:///C:/example",
            "data:text/plain,example",
            "javascript:void(0)",
            "https://user@example.org",
            "https://@example.org",
            "https://user:pass@example.org",
            "http://example.org",
            "http://localhost:8000/",
            "http://127.1",
            "http://2130706433",
            "http://[::2]",
            "https://example.org\\@host",
            "https://example.\norg",
            "http://127.0.0.1.example/",
        ] {
            assert!(parse(url).is_none(), "{url}");
        }
    }
}
