//! Release text is display-only. Never pass it to the planner or open links.
use flick_windows::update::Version;
use std::time::{Duration, Instant};

const FALLBACK: &str = "See what's new in this version of Flick.";

pub fn summary(body: &str) -> String {
    let mut fenced = false;
    for line in body.lines().map(str::trim) {
        if line.starts_with("~~~") || line.starts_with("\x60\x60\x60") {
            fenced = !fenced;
            continue;
        }
        if fenced || line.starts_with(['#', '<', '>', '|']) || line.starts_with("![") {
            continue;
        }
        let mut plain = String::new();
        let mut chars = line.trim_start_matches(['-', '*', '+', ' ']).chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                ']' if chars.peek() == Some(&'(') => {
                    chars.next();
                    let mut depth = 1;
                    for ch in chars.by_ref() {
                        match ch {
                            '(' => depth += 1,
                            ')' => depth -= 1,
                            _ => (),
                        }
                        if depth == 0 {
                            break;
                        }
                    }
                }
                '<' => {
                    for ch in chars.by_ref() {
                        if ch == '>' {
                            break;
                        }
                    }
                }
                '*' | '_' | '~' | '\x60' | '[' | ']' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => (),
                _ if c.is_whitespace() => plain.push(' '),
                _ if !c.is_control() => plain.push(c),
                _ => (),
            }
        }
        let text = plain
            .split_whitespace()
            .filter(|w| !w.contains("://") && !w.starts_with("www."))
            .collect::<Vec<_>>()
            .join(" ");
        if text.chars().any(char::is_alphanumeric) {
            return text.chars().take(160).collect();
        }
    }
    FALLBACK.into()
}

type Day = (u16, u16, u16);
#[derive(Default)]
pub struct Notice {
    muted: Option<(Version, Day)>,
    shown: Option<(Version, bool, Instant)>,
    hovered: bool,
}
impl Notice {
    pub fn reopen(&mut self) {
        self.shown = None;
    }

    pub fn later(&mut self, day: Day) {
        if let Some((v, _, _)) = self.shown.take() {
            self.muted = Some((v, day));
        }
    }

    pub fn display(
        &mut self,
        offer: Option<(Version, String, bool)>,
        idle: bool,
        hover: bool,
        day: Day,
        now: Instant,
    ) -> Option<(String, String, bool)> {
        let (v, notes, failed) = offer?;
        if !idle || self.muted == Some((v, day)) {
            return None;
        }
        if self.shown.is_none_or(|(last, bad, _)| last != v || bad != failed) || (hover && !self.hovered) {
            self.shown = Some((v, failed, now));
        }
        self.hovered = hover;
        let compact = !hover && now.duration_since(self.shown?.2) >= Duration::from_secs(20);
        let title = if failed {
            format!("Could not update Flick to {v}")
        } else {
            format!("Flick {v} is out")
        };
        Some((
            title,
            if failed {
                "Choose Update now to try again.".into()
            } else {
                notes
            },
            compact,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plain_text_only() {
        assert_eq!(
            summary("# News\n\n- **Faster** [typing](https://test.invalid) https://x"),
            "Faster typing"
        );
        assert_eq!(summary("## Notes\nhttps://x\n"), FALLBACK);
        assert_eq!(summary(&"x".repeat(200)).len(), 160);
    }
    #[test]
    fn failed_install_reopens_even_after_collapse() {
        let mut n = Notice::default();
        let v = Version(0, 3, 2);
        let now = Instant::now();
        let day = (2026, 12, 18);
        let offer = |failed| Some((v, "Changes".into(), failed));
        assert_eq!(n.display(offer(false), true, false, day, now).unwrap().0, "Flick 0.3.2 is out");
        let later = now + Duration::from_secs(40);
        assert!(n.display(offer(false), true, false, day, later).unwrap().2);
        let (title, line, compact) = n.display(offer(true), true, false, day, later).unwrap();
        assert!(!compact && title.contains("Could not") && line.contains("try again"));
    }

    #[test]
    fn later_and_hover() {
        let mut n = Notice::default();
        let now = Instant::now();
        let after = now + Duration::from_secs(21);
        let offer = |v| Some((Version(0, 3, v), String::new(), false));
        let d = (2026, 12, 19);
        assert!(n.display(offer(2), false, false, d, now).is_none());
        assert!(!n.display(offer(2), true, false, d, now).unwrap().2);
        assert!(n.display(offer(2), true, false, d, after).unwrap().2);
        assert!(!n.display(offer(2), true, true, d, after).unwrap().2);
        n.later(d);
        assert!(n.display(offer(2), true, true, d, after).is_none());
        assert!(n.display(offer(3), true, false, d, after).is_some());
        assert!(n.display(offer(2), true, false, (2026, 12, 20), after).is_some());
    }
}
