//! Web addresses of the scenario files that the desk may open in the player's browser.

/// `s` if it is a plain http(s) address. The browser is given nothing else: no other scheme,
/// no user name before the host, nothing that is not ASCII (look-alike hosts) or that a shell
/// or a terminal could read as something else.
pub fn web_url(s: &str) -> Option<&str> {
    let rest = s
        .strip_prefix("https://")
        .or_else(|| s.strip_prefix("http://"))?;
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let plain = s
        .bytes()
        .all(|b| b.is_ascii_graphic() && !b"\"'<>\\`{}|^".contains(&b));
    let host_ok = host.split('.').count() >= 2
        && host.split('.').all(|label| !label.is_empty())
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
    (plain && host_ok).then_some(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_web_addresses_pass() {
        for s in [
            "https://ec.europa.eu/eurostat/web/products-euro-indicators/w/2-03032026-ap",
            "http://example.org",
            "https://example.org/a?b=c&d=%20#e",
        ] {
            assert_eq!(web_url(s), Some(s));
        }
    }

    #[test]
    fn anything_else_is_refused() {
        for s in [
            "",
            "x",
            "Eurostat euro indicators 2-03032026-ap",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "ftp://example.org/a",
            "HTTPS://example.org",
            "https://",
            "https:///path",
            "https://localhost/a",
            "https://example..org",
            "https://user@example.org",
            "https://user:pw@example.org/",
            "https://example.org:8080/",
            "https://example.org/a b",
            "https://example.org/a\nb",
            "https://example.org/`id`",
            "https://example.org/$(id)|x",
            "https://exämple.org/",
            " https://example.org",
        ] {
            assert_eq!(web_url(s), None, "{s}");
        }
    }
}
