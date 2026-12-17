//! A typed line that arrives whole (public #939). One SendInput burst can
//! lose or repeat characters in Windows 11 Notepad, and pacing every
//! character at 15 ms was slow and still not enough. So a line goes in
//! chunks: after each one the text just before the caret is read back (UI
//! Automation, `win::caret`), and a chunk that landed short or doubled is
//! taken back with Backspace (only the characters it put there) and typed
//! again. A field that cannot be read is typed as before, in one burst.
//!
//! Pure: the field, the keys and the clock are closures, tested on any OS.

/// Characters per chunk: a URL or a short line is one chunk.
pub const CHUNK: usize = 40;
/// Characters read before the caret to find where a chunk starts.
pub const CONTEXT: usize = 24;
/// Read-back polling: every POLL_MS, a mismatch counts once it has held
/// still for STILL_MS (the app finished with the keys), and never longer
/// than SETTLE_MS for one chunk.
pub const POLL_MS: u64 = 10;
pub const STILL_MS: u64 = 60;
pub const SETTLE_MS: u64 = 400;
/// Times one chunk is taken back and typed again before Flick accepts it.
pub const RETRIES: u32 = 2;

/// What to send: text (line breaks and tabs as their keys), or Backspace
/// pressed N times.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Piece {
    Text(String),
    Backspace(usize),
}

/// How a line went, for the log and the tests.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Report {
    /// Chunks typed with a read-back check.
    pub checked: usize,
    /// Chunks taken back and typed again.
    pub retyped: usize,
    /// The field could not be read (no text pattern, a password field,
    /// another app): typed without checks.
    pub unchecked: bool,
}

/// Text split into chunks of up to CHUNK characters; a line break or tab is
/// a piece of its own (it can move focus or indent, so it is not checked).
pub fn pieces(text: &str) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let text = text.replace("\r\n", "\n");
    for ch in text.chars() {
        if matches!(ch, '\n' | '\r' | '\t') {
            if !cur.is_empty() {
                out.push((std::mem::take(&mut cur), true));
            }
            out.push((ch.to_string(), false));
            continue;
        }
        cur.push(ch);
        if cur.chars().count() == CHUNK {
            out.push((std::mem::take(&mut cur), true));
        }
    }
    if !cur.is_empty() {
        out.push((cur, true));
    }
    out
}

fn len(s: &str) -> usize {
    s.chars().count()
}

/// The last `n` characters of `s`.
fn tail(s: &str, n: usize) -> String {
    let skip = len(s).saturating_sub(n);
    s.chars().skip(skip).collect()
}

/// The focused field around its caret: `at`, the characters before the
/// caret (the start of the selection: an address bar's suggestion or a
/// closing bracket lies after it); `before`, the last of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Caret {
    pub at: usize,
    pub before: String,
}

/// `field(n)`: the caret, with up to n characters before it. None: the
/// field cannot be read.
pub type Field<'a> = dyn FnMut(usize) -> Option<Caret> + 'a;

/// `a`'s characters appear in `b` in order (a lost or a repeated character).
fn subsequence(a: &str, b: &str) -> bool {
    let mut b = b.chars();
    a.chars().all(|c| b.any(|d| d == c))
}

enum Landed {
    /// The chunk is there, exactly.
    Whole,
    /// Something else is there, these characters, still for STILL_MS.
    Other(String),
    /// The field cannot be read now, the caret went back, or the text
    /// before the chunk changed.
    Unknown,
}

/// What the chunk put before the caret, read from `start` (the caret before
/// the chunk was sent, with `pre` just before it).
fn landed(chunk: &str, start: &Caret, field: &mut Field, sleep: &mut dyn FnMut(u64)) -> Landed {
    let pre = &start.before;
    let (mut last, mut still, mut waited) = (None::<String>, 0, 0);
    loop {
        let Some(now) = field(len(pre) + 2 * len(chunk) + 2) else {
            return Landed::Unknown;
        };
        let Some(added) = now.at.checked_sub(start.at) else {
            return Landed::Unknown;
        };
        // The caret's move says how many characters arrived; the text read
        // says which, and that the text before them is still `pre`.
        let chars: Vec<char> = now.before.chars().collect();
        let Some(cut) = chars.len().checked_sub(added) else {
            return Landed::Other(now.before); // far more than the chunk: the app's doing
        };
        let head: String = chars[..cut].iter().collect();
        if !head.ends_with(pre.as_str()) {
            return Landed::Unknown;
        }
        let got: String = chars[cut..].iter().collect();
        if got == chunk {
            return Landed::Whole;
        }
        if got.is_empty() {
            // Nothing yet: the app is busy, not done. If the keys never
            // show, typing again could double them when they do.
            if waited >= SETTLE_MS {
                return Landed::Unknown;
            }
        } else {
            if last.as_deref() == Some(got.as_str()) {
                still += POLL_MS;
            } else {
                still = 0;
                last = Some(got);
            }
            if still >= STILL_MS || waited >= SETTLE_MS {
                return Landed::Other(last.unwrap_or_default());
            }
        }
        sleep(POLL_MS);
        waited += POLL_MS;
    }
}

/// Wait until the caret is back where the chunk started (Backspace took it
/// back) with the same text before it.
fn back_at(start: &Caret, field: &mut Field, sleep: &mut dyn FnMut(u64)) -> bool {
    let mut waited = 0;
    loop {
        if field(len(&start.before)).is_some_and(|now| now == *start) {
            return true;
        }
        if waited >= SETTLE_MS {
            return false;
        }
        sleep(POLL_MS);
        waited += POLL_MS;
    }
}

/// Type `text` into the focused field. `send` types a piece (and refuses
/// when the user took over). A chunk that cannot be put right after
/// RETRIES tries is left as the app keeps it; only a failed take-back is an
/// error, since then the field holds something Flick cannot account for.
pub fn type_checked(
    text: &str,
    field: &mut Field,
    send: &mut dyn FnMut(Piece) -> Result<(), String>,
    sleep: &mut dyn FnMut(u64),
) -> Result<Report, String> {
    let mut report = Report::default();
    // The caret, kept up to date as chunks land.
    let mut caret = field(CONTEXT);
    if caret.is_none() {
        report.unchecked = true;
        send(Piece::Text(text.to_string()))?;
        return Ok(report);
    }
    for (chunk, check) in pieces(text) {
        let Some(start) = caret.clone().filter(|_| check) else {
            send(Piece::Text(chunk))?;
            // A line break or tab can move the caret anywhere: read again.
            caret = field(CONTEXT);
            continue;
        };
        let mut tries = 0;
        loop {
            send(Piece::Text(chunk.clone()))?;
            match landed(&chunk, &start, field, sleep) {
                Landed::Whole => {
                    report.checked += 1;
                    caret = Some(Caret {
                        at: start.at + len(&chunk),
                        before: tail(&format!("{}{chunk}", start.before), CONTEXT),
                    });
                    break;
                }
                Landed::Other(got)
                    if tries < RETRIES
                        && len(&got) <= 2 * len(&chunk)
                        && (subsequence(&got, &chunk) || subsequence(&chunk, &got)) =>
                {
                    // Lost or repeated characters: take back exactly what
                    // this chunk put there, then type it again.
                    send(Piece::Backspace(len(&got)))?;
                    if !back_at(&start, field, sleep) {
                        return Err("typing: could not take back a garbled part of the line".into());
                    }
                    tries += 1;
                    report.retyped += 1;
                }
                // The app changed the text its own way (autocorrect): keep
                // it, and read where the caret is now.
                Landed::Other(_) | Landed::Unknown => {
                    report.checked += 1;
                    caret = field(CONTEXT);
                    break;
                }
            }
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// A field with a caret at the end; `drop_every` loses every Nth typed
    /// character on the first `bad_sends` sends, `double` repeats one.
    struct Fake {
        text: String,
        sends: usize,
        bad_sends: usize,
        drop_every: usize,
        double: bool,
        readable: bool,
    }

    fn caret(text: &str, n: usize) -> Caret {
        Caret {
            at: len(text),
            before: tail(text, n),
        }
    }

    impl Fake {
        fn new(text: &str) -> RefCell<Fake> {
            RefCell::new(Fake {
                text: text.into(),
                sends: 0,
                bad_sends: 0,
                drop_every: 0,
                double: false,
                readable: true,
            })
        }
    }

    fn run(f: &RefCell<Fake>, text: &str) -> (Result<Report, String>, Vec<Piece>) {
        let sent = RefCell::new(Vec::new());
        let r = type_checked(
            text,
            &mut |n| {
                let f = f.borrow();
                f.readable.then(|| caret(&f.text, n))
            },
            &mut |p| {
                sent.borrow_mut().push(p.clone());
                let mut f = f.borrow_mut();
                match p {
                    Piece::Text(t) => {
                        f.sends += 1;
                        let bad = f.sends <= f.bad_sends;
                        for (i, c) in t.chars().enumerate() {
                            if bad && f.drop_every > 0 && (i + 1) % f.drop_every == 0 {
                                continue;
                            }
                            f.text.push(c);
                            if bad && f.double && i == 1 {
                                f.text.push(c);
                            }
                        }
                    }
                    Piece::Backspace(n) => {
                        for _ in 0..n {
                            f.text.pop();
                        }
                    }
                }
                Ok(())
            },
            &mut |_| {},
        );
        (r, sent.into_inner())
    }

    #[test]
    fn a_line_goes_in_chunks_each_checked() {
        let f = Fake::new("Dear team,");
        let line = "x".repeat(CHUNK * 2 + 5);
        let (r, sent) = run(&f, &line);
        let r = r.unwrap();
        assert_eq!(f.borrow().text, format!("Dear team,{line}"));
        assert_eq!((r.checked, r.retyped, r.unchecked), (3, 0, false));
        assert_eq!(sent.len(), 3);
    }

    #[test]
    fn lost_characters_are_taken_back_and_typed_again() {
        let f = Fake::new("hello ");
        f.borrow_mut().bad_sends = 1;
        f.borrow_mut().drop_every = 7;
        let (r, sent) = run(&f, "the quick brown fox");
        assert_eq!(f.borrow().text, "hello the quick brown fox");
        assert_eq!(r.unwrap().retyped, 1);
        // Backspace only over what the chunk put there: 19 typed, 2 lost.
        assert_eq!(sent[1], Piece::Backspace(17));
    }

    #[test]
    fn a_repeated_character_is_put_right_too() {
        let f = Fake::new("");
        f.borrow_mut().bad_sends = 1;
        f.borrow_mut().double = true;
        let (r, sent) = run(&f, "abc");
        assert_eq!(f.borrow().text, "abc");
        assert_eq!(sent[1], Piece::Backspace(4));
        assert_eq!(r.unwrap().retyped, 1);
    }

    #[test]
    fn text_already_in_the_field_is_never_taken_back() {
        // Every send loses characters: after RETRIES Flick keeps what landed
        // and never backspaces into the user's own text.
        let f = Fake::new("KEEP THIS ");
        f.borrow_mut().bad_sends = 99;
        f.borrow_mut().drop_every = 2;
        let (r, sent) = run(&f, "abcdef");
        r.unwrap();
        assert!(f.borrow().text.starts_with("KEEP THIS "));
        let back: usize = sent
            .iter()
            .map(|p| if let Piece::Backspace(n) = p { *n } else { 0 })
            .sum();
        assert_eq!(back, 3 * RETRIES as usize);
    }

    #[test]
    fn an_unreadable_field_is_typed_in_one_burst() {
        let f = Fake::new("");
        f.borrow_mut().readable = false;
        let (r, sent) = run(&f, "a long line\nand more");
        assert!(r.unwrap().unchecked);
        assert_eq!(sent, vec![Piece::Text("a long line\nand more".into())]);
    }

    #[test]
    fn text_the_app_rewrote_is_kept() {
        // Autocorrect turns "teh" into "the": not a lost or repeated
        // character, so Flick does not fight it.
        let f = Fake::new("");
        let sent = RefCell::new(0);
        let r = type_checked(
            "teh",
            &mut |n| Some(caret(&f.borrow().text, n)),
            &mut |p| {
                *sent.borrow_mut() += 1;
                if let Piece::Text(_) = p {
                    f.borrow_mut().text.push_str("the");
                }
                Ok(())
            },
            &mut |_| {},
        )
        .unwrap();
        assert_eq!((r.retyped, *sent.borrow()), (0, 1));
    }

    #[test]
    fn repeated_text_is_followed_correctly() {
        let f = Fake::new(&"-".repeat(60));
        f.borrow_mut().bad_sends = 1;
        f.borrow_mut().drop_every = 10;
        let line = "-".repeat(CHUNK);
        let (r, _) = run(&f, &line);
        assert_eq!(f.borrow().text, "-".repeat(60 + CHUNK));
        assert_eq!(r.unwrap().retyped, 1);
    }

    #[test]
    fn keys_that_arrive_late_are_waited_for_never_typed_twice() {
        // The app takes its time: the keys land after several reads.
        let f = Fake::new("");
        let reads = RefCell::new(0);
        let pending = RefCell::new(String::new());
        let r = type_checked(
            "slow app",
            &mut |n| {
                *reads.borrow_mut() += 1;
                if *reads.borrow() == 20 {
                    let p = pending.take();
                    f.borrow_mut().text.push_str(&p);
                }
                Some(caret(&f.borrow().text, n))
            },
            &mut |p| {
                if let Piece::Text(t) = p {
                    pending.borrow_mut().push_str(&t);
                }
                Ok(())
            },
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(f.borrow().text, "slow app");
        assert_eq!(r.retyped, 0);
    }

    #[test]
    fn line_breaks_and_tabs_go_as_their_own_pieces() {
        assert_eq!(
            pieces("ab\r\ncd\te"),
            vec![
                ("ab".into(), true),
                ("\n".into(), false),
                ("cd".into(), true),
                ("\t".into(), false),
                ("e".into(), true)
            ]
        );
        let f = Fake::new("");
        let (r, _) = run(&f, "one\ntwo");
        assert_eq!(f.borrow().text, "one\ntwo");
        assert_eq!(r.unwrap().checked, 2);
    }
}
