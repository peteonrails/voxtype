//! Shared `ureq` HTTP client construction with standard proxy environment
//! variable support (#711).
//!
//! Honors `HTTP_PROXY`, `HTTPS_PROXY`, `ALL_PROXY`, `SOCKS_PROXY`, and
//! `NO_PROXY` (each checked case-insensitively, lowercase first, matching
//! `curl` and `reqwest`).

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// Build a `ureq::AgentBuilder` configured with any proxy that applies to
/// `url` from the current process environment.
pub fn agent_builder_for_url(url: &str) -> ureq::AgentBuilder {
    let mut builder = ureq::AgentBuilder::new();
    if let Some(proxy) = proxy_for_url(url) {
        builder = builder.proxy(proxy);
    }
    builder
}

/// Build a `ureq::Agent` configured with any proxy that applies to `url` from
/// the current process environment.
pub fn agent_for_url(url: &str) -> ureq::Agent {
    agent_builder_for_url(url).build()
}

/// Resolve the proxy for `url` from the current process environment.
pub fn proxy_for_url(url: &str) -> Option<ureq::Proxy> {
    proxy_for_url_from_env(url, |name| std::env::var(name).ok())
}

/// Resolve the proxy for `url` using a caller-supplied environment lookup.
///
/// Lookup order:
/// 1. If `no_proxy` / `NO_PROXY` matches the target host (and optional port),
///    returns `None`.
/// 2. Scheme-specific proxy: `https_proxy` / `HTTPS_PROXY` for `https://`,
///    `http_proxy` / `HTTP_PROXY` for `http://`.
/// 3. Fallback proxies: `all_proxy` / `ALL_PROXY`, then `socks_proxy` /
///    `SOCKS_PROXY`.
pub fn proxy_for_url_from_env<F>(url: &str, mut get_env: F) -> Option<ureq::Proxy>
where
    F: FnMut(&str) -> Option<String>,
{
    let parsed = reqwest::Url::parse(url).ok();

    if let Some(ref parsed_url) = parsed {
        if let Some(host) = parsed_url.host_str() {
            if let Some(no_proxy) = lookup_env(&mut get_env, "no_proxy", "NO_PROXY") {
                if matches_no_proxy(host, parsed_url.port_or_known_default(), &no_proxy) {
                    return None;
                }
            }
        }
    }

    let scheme = parsed
        .as_ref()
        .map(|u| u.scheme().to_ascii_lowercase())
        .unwrap_or_else(|| {
            url.split_once("://")
                .map(|(s, _)| s.trim().to_ascii_lowercase())
                .unwrap_or_default()
        });

    let candidates: &[(&str, &str, bool)] = match scheme.as_str() {
        "https" => &[
            ("https_proxy", "HTTPS_PROXY", false),
            ("all_proxy", "ALL_PROXY", false),
            ("socks_proxy", "SOCKS_PROXY", true),
        ],
        "http" => &[
            ("http_proxy", "HTTP_PROXY", false),
            ("all_proxy", "ALL_PROXY", false),
            ("socks_proxy", "SOCKS_PROXY", true),
        ],
        _ => &[
            ("all_proxy", "ALL_PROXY", false),
            ("socks_proxy", "SOCKS_PROXY", true),
            ("https_proxy", "HTTPS_PROXY", false),
            ("http_proxy", "HTTP_PROXY", false),
        ],
    };

    for &(lower, upper, default_socks) in candidates {
        if let Some(raw) = lookup_env(&mut get_env, lower, upper) {
            match parse_proxy_spec(&raw, default_socks) {
                Ok(proxy) => return Some(proxy),
                Err(err) => {
                    // Never log the raw value: it may contain credentials.
                    tracing::warn!(var = upper, %err, "Ignoring invalid proxy environment variable");
                }
            }
        }
    }

    None
}

fn lookup_env<F>(get_env: &mut F, lower: &str, upper: &str) -> Option<String>
where
    F: FnMut(&str) -> Option<String>,
{
    [lower, upper]
        .into_iter()
        .filter_map(get_env)
        .map(|val| val.trim().to_string())
        .find(|val| !val.is_empty())
}

fn parse_proxy_spec(raw: &str, default_socks: bool) -> Result<ureq::Proxy, Box<ureq::Error>> {
    let trimmed = raw.trim();
    let normalized = if let Some((scheme, rest)) = trimmed.split_once("://") {
        let lower_scheme = scheme.to_ascii_lowercase();
        // ureq's SOCKS5 already resolves domain names remotely on the proxy,
        // matching curl's socks5h:// semantics, but Proxy::new rejects "socks5h".
        let mapped_scheme = if lower_scheme == "socks5h" {
            "socks5"
        } else {
            lower_scheme.as_str()
        };
        format!("{mapped_scheme}://{rest}")
    } else if default_socks {
        format!("socks5://{trimmed}")
    } else {
        trimmed.to_string()
    };
    ureq::Proxy::new(&normalized).map_err(Box::new)
}

/// Return whether `host` (and optional effective `port`) is excluded from
/// proxying by a comma-separated `NO_PROXY` list.
pub fn matches_no_proxy(host: &str, port: Option<u16>, no_proxy: &str) -> bool {
    let norm_host = normalize_host(host);
    if norm_host.is_empty() {
        return false;
    }
    let host_ip = norm_host.parse::<IpAddr>().ok();

    for raw_entry in no_proxy.split(',') {
        let entry = raw_entry.trim();
        if entry.is_empty() {
            continue;
        }
        if entry == "*" {
            return true;
        }

        let (pattern, entry_port) = split_host_and_port(entry);
        if let Some(expected_port) = entry_port {
            if port != Some(expected_port) {
                continue;
            }
        }

        if let Some((net_str, prefix_str)) = pattern.split_once('/') {
            if let (Some(ip), Ok(net), Ok(prefix)) = (
                host_ip,
                normalize_host(net_str).parse::<IpAddr>(),
                prefix_str.parse::<u8>(),
            ) {
                if ip_in_cidr(ip, net, prefix) {
                    return true;
                }
            }
            continue;
        }

        let norm_pattern = normalize_host(pattern).trim_start_matches('.').to_string();
        if norm_pattern.is_empty() {
            continue;
        }
        if norm_host == norm_pattern {
            return true;
        }
        // Only perform suffix matching for non-IP hostnames so "1.2.3.4"
        // cannot accidentally match something else, while ".example.com" and
        // "example.com" match "api.example.com" but not "notexample.com".
        if host_ip.is_none()
            && norm_host.len() > norm_pattern.len()
            && norm_host.ends_with(&norm_pattern)
            && norm_host.as_bytes()[norm_host.len() - norm_pattern.len() - 1] == b'.'
        {
            return true;
        }
    }

    false
}

fn normalize_host(host: &str) -> String {
    let trimmed = host.trim();
    let unbracketed = trimmed
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(trimmed);
    unbracketed.trim_end_matches('.').to_ascii_lowercase()
}

fn split_host_and_port(entry: &str) -> (&str, Option<u16>) {
    if let Some(rest) = entry.strip_prefix('[') {
        if let Some((host, tail)) = rest.split_once(']') {
            if let Some(port_str) = tail.strip_prefix(':') {
                if let Ok(port) = port_str.parse::<u16>() {
                    return (host, Some(port));
                }
            }
            return (host, None);
        }
    }

    // Bare IPv6 literals contain multiple colons and no port.
    if entry.matches(':').count() == 1 {
        if let Some((host, port_str)) = entry.split_once(':') {
            if let Ok(port) = port_str.parse::<u16>() {
                return (host, Some(port));
            }
        }
    }

    (entry, None)
}

fn ip_in_cidr(ip: IpAddr, net: IpAddr, prefix: u8) -> bool {
    match (ip, net) {
        (IpAddr::V4(ip), IpAddr::V4(net)) => ipv4_in_cidr(ip, net, prefix),
        (IpAddr::V6(ip), IpAddr::V6(net)) => ipv6_in_cidr(ip, net, prefix),
        _ => false,
    }
}

fn ipv4_in_cidr(ip: Ipv4Addr, net: Ipv4Addr, prefix: u8) -> bool {
    if prefix > 32 {
        return false;
    }
    if prefix == 0 {
        return true;
    }
    let mask = u32::MAX << (32 - prefix);
    (u32::from(ip) & mask) == (u32::from(net) & mask)
}

fn ipv6_in_cidr(ip: Ipv6Addr, net: Ipv6Addr, prefix: u8) -> bool {
    if prefix > 128 {
        return false;
    }
    if prefix == 0 {
        return true;
    }
    let mask = u128::MAX << (128 - prefix);
    (u128::from(ip) & mask) == (u128::from(net) & mask)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    fn env_map(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect()
    }

    fn resolve(url: &str, pairs: &[(&str, &str)]) -> Option<ureq::Proxy> {
        let map = env_map(pairs);
        proxy_for_url_from_env(url, |k| map.get(k).cloned())
    }

    #[test]
    fn no_env_vars_returns_none() {
        assert_eq!(resolve("https://api.openai.com/v1/audio", &[]), None);
        assert_eq!(resolve("http://192.168.1.10:8080/inference", &[]), None);
    }

    #[test]
    fn selects_scheme_specific_proxy_case_insensitively() {
        let http_p = ureq::Proxy::new("http://http-proxy.local:8080").unwrap();
        let https_p = ureq::Proxy::new("http://https-proxy.local:8443").unwrap();

        assert_eq!(
            resolve(
                "http://example.com/path",
                &[
                    ("HTTP_PROXY", "http://http-proxy.local:8080"),
                    ("HTTPS_PROXY", "http://https-proxy.local:8443"),
                ],
            ),
            Some(http_p.clone())
        );
        assert_eq!(
            resolve(
                "https://example.com/path",
                &[
                    ("HTTP_PROXY", "http://http-proxy.local:8080"),
                    ("HTTPS_PROXY", "http://https-proxy.local:8443"),
                ],
            ),
            Some(https_p.clone())
        );

        // Lowercase takes precedence over uppercase (matching curl/reqwest).
        let lower_p = ureq::Proxy::new("http://lower.local:3128").unwrap();
        assert_eq!(
            resolve(
                "https://example.com/path",
                &[
                    ("https_proxy", "http://lower.local:3128"),
                    ("HTTPS_PROXY", "http://https-proxy.local:8443"),
                ],
            ),
            Some(lower_p)
        );
    }

    #[test]
    fn falls_back_to_all_proxy_and_socks_proxy() {
        let all_p = ureq::Proxy::new("http://all.local:8080").unwrap();
        let socks_p = ureq::Proxy::new("socks5://127.0.0.1:1080").unwrap();

        assert_eq!(
            resolve(
                "https://api.openai.com",
                &[
                    ("HTTP_PROXY", "http://http-only.local:8080"),
                    ("ALL_PROXY", "http://all.local:8080"),
                ],
            ),
            Some(all_p)
        );

        assert_eq!(
            resolve(
                "https://api.openai.com",
                &[("SOCKS_PROXY", "socks5://127.0.0.1:1080")],
            ),
            Some(socks_p.clone())
        );

        // socks5h:// and bare host:port under SOCKS_PROXY map to SOCKS5.
        assert_eq!(
            resolve(
                "https://api.openai.com",
                &[("socks_proxy", "socks5h://127.0.0.1:1080")],
            ),
            Some(socks_p.clone())
        );
        assert_eq!(
            resolve(
                "https://api.openai.com",
                &[("SOCKS_PROXY", "127.0.0.1:1080")]
            ),
            Some(socks_p)
        );
    }

    #[test]
    fn no_proxy_bypasses_matching_hosts_domains_ports_and_cidrs() {
        let vars = &[
            ("HTTPS_PROXY", "http://proxy.corp:8080"),
            ("HTTP_PROXY", "http://proxy.corp:8080"),
            (
                "NO_PROXY",
                "localhost, 127.0.0.1, .internal.corp, example.org:8443, 10.0.0.0/8, [::1]",
            ),
        ];

        assert_eq!(resolve("http://localhost:8080/inference", vars), None);
        assert_eq!(resolve("http://127.0.0.1:8080/inference", vars), None);
        assert_eq!(resolve("http://[::1]:8080/inference", vars), None);
        assert_eq!(resolve("https://stt.internal.corp/v1", vars), None);
        assert_eq!(resolve("https://internal.corp/v1", vars), None);
        assert_eq!(resolve("https://example.org:8443/v1", vars), None);
        assert_eq!(resolve("http://10.20.30.40:8080/inference", vars), None);

        // Non-matching hosts and ports still use the proxy.
        let expected = Some(ureq::Proxy::new("http://proxy.corp:8080").unwrap());
        assert_eq!(resolve("https://example.org/v1", vars), expected);
        assert_eq!(resolve("https://notinternal.corp/v1", vars), expected);
        assert_eq!(resolve("https://api.openai.com/v1", vars), expected);
        assert_eq!(resolve("http://192.168.1.5:8080/inference", vars), expected);
    }

    #[test]
    fn no_proxy_wildcard_and_lowercase_bypass_everything() {
        assert_eq!(
            resolve(
                "https://api.openai.com/v1",
                &[("https_proxy", "http://proxy.corp:8080"), ("no_proxy", "*"),],
            ),
            None
        );
    }

    #[test]
    fn invalid_proxy_is_ignored_and_falls_back_to_next_candidate() {
        let fallback = ureq::Proxy::new("http://good.local:8080").unwrap();
        assert_eq!(
            resolve(
                "https://api.openai.com/v1",
                &[
                    ("HTTPS_PROXY", "badscheme://broken"),
                    ("ALL_PROXY", "http://good.local:8080"),
                ],
            ),
            Some(fallback)
        );
    }

    #[test]
    fn built_agent_actually_routes_http_request_through_resolved_proxy() {
        // Spawn a minimal loopback HTTP server acting as an HTTP proxy that
        // records the first request line and returns 200 OK.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 1024];
            let n = stream.read(&mut buf).unwrap();
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok");
            req
        });

        let proxy_url = format!("http://{addr}");
        let proxy = resolve("http://voxtype.invalid/test", &[("HTTP_PROXY", &proxy_url)])
            .expect("proxy should resolve for http://voxtype.invalid");
        let agent = ureq::AgentBuilder::new().proxy(proxy).build();
        let body = agent
            .get("http://voxtype.invalid/test")
            .call()
            .unwrap()
            .into_string()
            .unwrap();
        assert_eq!(body, "ok");

        let received = handle.join().unwrap();
        assert!(
            received.starts_with("GET http://voxtype.invalid/test HTTP/1.1")
                || received.starts_with("CONNECT voxtype.invalid:80 HTTP/1.1"),
            "unexpected proxy request: {received:?}"
        );
    }
}
