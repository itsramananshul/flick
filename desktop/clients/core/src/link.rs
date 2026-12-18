//! Web addresses for `open`: what counts as one, and what is refused.
//!
//! The brain checks a link before it sends it (`flick/open_links.py`); this
//! checks again on the machine that opens it, and more strictly. Only `http`
//! and `https`, only plain ASCII with every escape complete, so the address
//! is one word that starts with its scheme wherever it ends up: never an
//! option, a second argument, a path or another program's scheme
//! (`file:`, `ms-settings:`, `javascript:`, `C:`). No DNS and no network.

use std::net::Ipv6Addr;
use std::sync::OnceLock;

pub const REFUSED: &str = "open_scheme_refused: only http and https addresses open here";
pub const INVALID: &str = "open_invalid_url: check the address and encode spaces as %20";

/// The longest address opened (the shell takes 2083 characters).
pub const MAX_LINK: usize = 2000;

/// The brain's list of real top-level domains, so both sides agree on which
/// names are hosts ("wikipedia.org") and which are files ("budget.csv").
const TLDS: &str = include_str!("../../../src/flick/tlds.py");

/// Names that end like a domain but are files or apps on this computer.
const LOCAL: [&str; 7] = [".app", ".exe", ".txt", ".md", ".pdf", ".docx", ".xlsx"];

/// `open` of a name with a scheme: its address, checked. `None` is a name
/// without one (an app, or a [`bare`] host).
pub fn explicit(name: &str) -> Result<Option<String>, String> {
    let name = name.trim();
    let Some(colon) = scheme_end(name) else { return Ok(None) };
    if bare(name).is_some() {
        return Ok(None); // example.org:8080
    }
    let scheme = name[..colon].to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return Err(REFUSED.into());
    }
    let rest = &name[colon + 1..];
    if !rest_ok(rest) {
        return Err(INVALID.into());
    }
    Ok(Some(format!("{scheme}:{rest}")))
}

/// The https address of a host written without a scheme (`wikipedia.org`,
/// `example.org/a?b`), when its top-level domain is a real one.
pub fn bare(name: &str) -> Option<String> {
    let name = name.trim();
    let authority = &name[..name.find(['/', '?', '#']).unwrap_or(name.len())];
    let host = authority.split(':').next()?.to_ascii_lowercase();
    let (before, tld) = host.rsplit_once('.')?;
    let labels = before.split('.').all(|l| {
        (1..=63).contains(&l.len())
            && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && !l.starts_with('-')
            && !l.ends_with('-')
    });
    let local = LOCAL.iter().any(|end| host.ends_with(end));
    let rest = format!("//{name}");
    (labels && !local && tlds().any(|t| t == tld) && rest_ok(&rest)).then(|| format!("https:{rest}"))
}

fn tlds() -> impl Iterator<Item = &'static str> {
    static LIST: OnceLock<&str> = OnceLock::new();
    LIST.get_or_init(|| {
        let (_, set) = TLDS.split_once("frozenset(").unwrap_or_default();
        set.split("\"\"\"").nth(1).unwrap_or_default()
    })
    .split_whitespace()
}

/// `^[a-zA-Z][a-zA-Z0-9+.-]*:`: the index of the colon.
fn scheme_end(name: &str) -> Option<usize> {
    let colon = name.find(':')?;
    let b = &name.as_bytes()[..colon];
    let ok = b.first()?.is_ascii_alphabetic()
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'.' | b'-'));
    ok.then_some(colon)
}

/// What follows `https:`: `//host[:port]` and the path, query and fragment.
fn rest_ok(rest: &str) -> bool {
    let Some(after) = rest.strip_prefix("//") else {
        return false;
    };
    let b = after.as_bytes();
    let escape = |i: usize| {
        let hex = |j: usize| b.get(j).and_then(|c| (*c as char).to_digit(16));
        // A control character may not hide in an escape either.
        matches!((hex(i + 1), hex(i + 2)), (Some(hi), Some(lo)) if (0x20..0x7f).contains(&(hi << 4 | lo)) || hi >= 8)
    };
    let chars = b.iter().enumerate().all(|(i, c)| match c {
        b'%' => escape(i),
        b'"' | b'<' | b'>' | b'\\' | b'^' | b'`' | b'{' | b'|' | b'}' => false,
        c => c.is_ascii_graphic(),
    });
    let authority = &after[..after.find(['/', '?', '#']).unwrap_or(after.len())];
    rest.len() <= MAX_LINK && chars && authority_ok(authority)
}

/// A host and maybe a port: never a user name or password.
fn authority_ok(authority: &str) -> bool {
    let (host, port) = match authority.strip_prefix('[') {
        Some(v6) => {
            let Some((host, after)) = v6.split_once(']') else {
                return false;
            };
            if host.parse::<Ipv6Addr>().is_err() {
                return false;
            }
            (
                host,
                after
                    .strip_prefix(':')
                    .or(if after.is_empty() { None } else { Some("") }),
            )
        }
        None => {
            let (host, port) = authority
                .split_once(':')
                .map_or((authority, None), |(h, p)| (h, Some(p)));
            let ok = host.starts_with(|c: char| c.is_ascii_alphanumeric())
                && !host.contains("..")
                && host
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'));
            if !ok {
                return false;
            }
            (host, port)
        }
    };
    let port_ok = port.is_none_or(|p| p.bytes().all(|b| b.is_ascii_digit()) && p.parse::<u16>().is_ok_and(|n| n > 0));
    !host.is_empty() && port_ok
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_addresses_pass_with_their_scheme_in_small_letters() {
        for (name, url) in [
            ("https://wikipedia.org", "https://wikipedia.org"),
            (" HTTPS://Wikipedia.org/wiki/Cats ", "https://Wikipedia.org/wiki/Cats"),
            (
                "http://example.org:8080/a?b=c&d=e#f",
                "http://example.org:8080/a?b=c&d=e#f",
            ),
            (
                "https://www.youtube.com/results?search_query=lofi+music",
                "https://www.youtube.com/results?search_query=lofi+music",
            ),
            (
                "https://example.org/M%C3%BCnchen%20a",
                "https://example.org/M%C3%BCnchen%20a",
            ),
            ("http://localhost:3000/", "http://localhost:3000/"),
            ("http://127.0.0.1/", "http://127.0.0.1/"),
            ("http://[::1]:8080/", "http://[::1]:8080/"),
        ] {
            assert_eq!(explicit(name), Ok(Some(url.to_string())), "{name}");
        }
    }

    #[test]
    fn every_other_scheme_is_refused() {
        for name in [
            "file:///C:/Windows/System32/calc.exe",
            "FILE:///etc/passwd",
            "ms-settings:privacy",
            "javascript:alert(1)",
            "data:text/html,x",
            "mailto:a@example.org",
            "shell:AppsFolder",
            "search-ms:query=x",
            "ftp://example.org",
            "view-source:https://example.org",
            "microsoft-edge:https://example.org",
            r"C:\Windows\notepad.exe",
            "chrome://settings",
        ] {
            assert_eq!(explicit(name), Err(REFUSED.to_string()), "{name}");
        }
    }

    #[test]
    fn nothing_that_reads_as_a_command_line_or_hides_its_host() {
        let long = format!("https://example.org/{}", "a".repeat(MAX_LINK));
        for name in [
            "https://example.org --new-window",
            "https://example.org/\" --load-extension=x",
            "https://example.org/a\tb",
            "https://example.org/a\nb",
            r"https://example.org\a",
            "https://example.org/%",
            "https://example.org/%PATH%",
            "https://example.org/%00",
            "https://example.org/%0a",
            "https://example.org/%7f",
            "https://example.org/<a>",
            "https://example.org/a|b",
            "https://example.org/a^b",
            "https://example.org/`a`",
            "https://example.org/münchen",
            "https://ex\u{ff0f}ample.org",
            "https://",
            "https:///a",
            "https:example.org",
            "https:--app=x",
            "https://-example.org",
            "https://.example.org",
            "https://example..org",
            "https://user@example.org",
            "https://user:pass@example.org",
            "https://example.org%2f@evil.example",
            "https://example.org:",
            "https://example.org:0",
            "https://example.org:+80",
            "https://example.org:65536",
            "https://example.org:80:80",
            "https://[::1",
            "https://[::1]x",
            "https://[::1]:",
            "https://[1.2.3.4]",
            long.as_str(),
        ] {
            assert_eq!(explicit(name), Err(INVALID.to_string()), "{name}");
        }
    }

    #[test]
    fn a_bare_host_gets_https_and_a_file_or_app_name_does_not() {
        for (name, url) in [
            ("wikipedia.org", "https://wikipedia.org"),
            (" en.wikipedia.org/wiki/Cats ", "https://en.wikipedia.org/wiki/Cats"),
            ("example.org:8080", "https://example.org:8080"),
            ("example.co.uk?a=b", "https://example.co.uk?a=b"),
        ] {
            assert_eq!(bare(name).as_deref(), Some(url), "{name}");
            assert_eq!(explicit(name), Ok(None), "{name}");
        }
        for name in [
            "Notepad",
            "Visual Studio Code",
            "budget.csv",
            "notepad.exe",
            "Notes.app",
            "readme.md",
            "localhost",
            "",
            ".",
            ".org",
            "-a.org",
            "wikipedia.org --x",
            "a@wikipedia.org",
            "wikipedia.org:0",
            "wikipedia.org/a b",
            r"wikipedia.org\a",
            "..\\wikipedia.org",
            "//wikipedia.org",
            "münchen.org",
        ] {
            assert_eq!(bare(name), None, "{name}");
        }
    }

    #[test]
    fn the_top_level_domains_are_the_brains() {
        let all: Vec<&str> = tlds().collect();
        assert!(all.len() > 1000, "{}", all.len());
        assert!(all.contains(&"org") && all.contains(&"uk") && !all.contains(&"csv"));
    }
}
