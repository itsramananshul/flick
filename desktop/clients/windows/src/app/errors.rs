//! What went wrong, as the strip says it: one plain sentence with what to do
//! next, never an error code. The codes stay in the logs. OS-neutral.

/// What `error` means for the user: a command's refusal or failure as the
/// client reports it, `code` or `code: detail`.
pub fn plain(error: &str) -> String {
    let error = error.trim();
    let (code, detail) = error.split_once(':').map_or((error, ""), |(c, d)| (c.trim(), d.trim()));
    let has = |s: &str| detail.contains(s);
    match code {
        "off_target_app" => "Private mode keeps Flick in one app. Pick Whole screen in Settings > Privacy.",
        "open_not_found" => {
            return match quoted(detail) {
                Some(name) => format!("No app here is called {name}. Say its name as the Start menu shows it."),
                None => "That is not an app on this PC. Say its name as the Start menu shows it.".into(),
            };
        }
        "open_failed" if has("no window") => "The app showed no window. Look for it on the taskbar, then ask again.",
        "open_failed" if has("browser") => "The browser did not open the address. Open the browser, then ask again.",
        "open_failed" => "The app did not start. Open it from the Start menu, then ask again.",
        "open_scheme_refused" => "Flick opens only web addresses. Ask for one like example.com.",
        "open_invalid_url" => "That web address does not look right. Check it, then ask again.",
        "stale_target" | "no_frame_mapping" | "no_target_app" | "wrong_element" => {
            "The screen changed before Flick could act. Ask again."
        }
        "covered_target" => "Another window covers it. Move that window away, then ask again.",
        "element_disabled" => "That control is greyed out. Fill in what it needs, then ask again.",
        "address_bar_missed" => "The page kept the keyboard. Click the address bar, then ask again.",
        "off_target_window" | "target_changed" => "The app is not in front. Click its window, then ask again.",
        "takeover" | "user_input" => TOOK_OVER,
        "stopped" => "Stopped",
        "bad_command" if has("interrupted by the user") => TOOK_OVER,
        "bad_command" if has("stopped by the user") => "Stopped",
        "bad_command" if has("release Shift") => "Let go of Shift, Ctrl, Alt and Win, then ask again.",
        "bad_command" if has("secure") => "Flick never types into password fields. Type it yourself, then ask for the rest.",
        "bad_command" if has("read-only") || has("takes no text") => "That field takes no text. Pick another one, then ask again.",
        "bad_command" if has("guide mode") => "Guide mode only points. Switch to Drive in the tray menu to let Flick act.",
        "input" => "Windows blocked Flick there. If the app runs as administrator, do this step yourself.",
        "capture" | "jpeg" => "Flick cannot see the screen. Unlock it or show the app's window, then ask again.",
        "typing" => "The text did not arrive whole. Check the field, then ask again.",
        "uia" => "The app closed or stopped answering. Open it again, then ask again.",
        "monitor" => "Flick cannot watch for Esc, so it did not start. Quit Flick and start it again.",
        "mode_unavailable" => "That mode is not available. Pick Drive in the tray menu, then ask again.",
        _ => "That step did not work. Ask again, or do that step yourself.",
    }
    .into()
}

const TOOK_OVER: &str = "You used the mouse or keyboard, so Flick stopped. Ask again when you are ready.";

/// The user said nothing after the microphone opened.
pub const NOTHING_HEARD: &str = "I didn't hear anything. Click the microphone and try again.";

/// The name in `no installed app is called "X"`, when it is short.
fn quoted(detail: &str) -> Option<&str> {
    let name = detail.split('"').nth(1)?.trim();
    (!name.is_empty() && name.chars().count() <= 30 && !detail.contains("is not an app name")).then_some(name)
}

/// `word` is an error code: lowercase words joined by underscores.
fn is_code(word: &str) -> bool {
    word.contains('_') && word.chars().all(|c| c.is_ascii_lowercase() || c == '_')
}

/// A message of the brain: its own words, unless an error code is in them.
pub fn from_brain(message: &str) -> String {
    let word = |w: &str| w.trim_matches(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).to_string();
    match message.split_whitespace().find(|w| is_code(&word(w))) {
        Some(w) => {
            let at = message.find(w).unwrap_or(0);
            plain(message[at..].trim_start_matches(|c: char| !c.is_ascii_alphanumeric()))
        }
        None => message.to_string(),
    }
}

/// Why a session ended. Sentences written for the user pass; anything from
/// Windows, the connection or the protocol becomes what to do about it.
pub fn ended(error: &str) -> String {
    const CODES: [&str; 8] =
        ["bad_command", "capture", "jpeg", "uia", "monitor", "input", "off_target_window", "open_failed"];
    let code = error.split(':').next().unwrap_or_default().trim();
    if CODES.contains(&code) || is_code(code) {
        return plain(error);
    }
    let sentence = error.starts_with(|c: char| c.is_uppercase()) && error.ends_with('.') && !error.contains("0x");
    if sentence { error.into() } else { "Flick lost its connection to the agent. Ask again, or quit Flick and start it.".into() }
}

/// How a task ended badly, from its state, when nothing says more.
pub fn task(state: &str) -> &'static str {
    match state {
        "timeout" => "That took too long, so Flick stopped. Ask for a smaller step.",
        "stuck" => "Flick got stuck. Do the next step yourself, then ask for the rest.",
        "stopped" | "dismissed" => "Stopped",
        _ => "That did not work. Ask again, or ask for one step at a time.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every error the client can report: from core/src and windows/src.
    const ALL: [&str; 39] = [
        "off_target_app",
        "no_target_app",
        "open_not_found: no installed app is called \"Foo\"",
        "open_not_found: \"C:\\\\x\" is not an app name (open takes the name the Start menu shows)",
        "open_failed: Foo did not start (Access is denied. (0x80070005))",
        "open_failed: Foo started but showed no window",
        "open_failed: the browser did not open the address (x)",
        "open_failed: cannot list the installed apps (x)",
        "open_failed: the app this session shares has no window open any more",
        "open_scheme_refused",
        "open_invalid_url",
        "stale_target",
        "covered_target",
        "element_disabled",
        "no_frame_mapping",
        "address_bar_missed: the page kept the keyboard",
        "off_target_window",
        "off_target_window: the target app did not come to the front",
        "target_changed",
        "user_input",
        "mode_unavailable",
        "stopped: Esc pressed twice",
        "takeover: you used the keyboard or mouse, so Flick stopped typing",
        "typing: could not take back a garbled part of the line",
        "uia: the target app exited",
        "input: SendInput was blocked part way (UIPI or a secure desktop); held keys released",
        "input: Windows blocked releasing ctrl",
        "monitor: cannot install the low-level hooks",
        "capture: no window of the target app on screen",
        "jpeg: encoder wrote no JPEG",
        "bad_command: interrupted by the user",
        "bad_command: stopped by the user",
        "bad_command: release Shift, Ctrl, Alt and Win before Flick types",
        "bad_command: secure text fields are never read or typed by element",
        "bad_command: the field is read-only",
        "bad_command: element takes no text",
        "bad_command: element has no press action",
        "bad_command: guide mode never acts",
        "something_new: 0xC0000005",
    ];

    fn check(said: &str, error: &str) {
        assert!(!said.contains('_') && !said.contains("0x"), "{error}: {said}");
        assert!(said.chars().count() <= 92, "{error}: too long for the strip: {said}");
        assert!(said.starts_with(|c: char| c.is_uppercase()), "{said}");
        assert!(said == "Stopped" || said.ends_with('.'), "{said}");
    }

    #[test]
    fn every_error_is_a_sentence_with_what_to_do() {
        for error in ALL {
            check(&plain(error), error);
            check(&ended(error), error);
        }
        assert!(plain("open_not_found: no installed app is called \"Foo\"").contains("called Foo"));
        for state in ["failed", "error", "timeout", "stuck", "stopped", "dismissed"] {
            check(task(state), state);
        }
        check(NOTHING_HEARD, "silence");
    }

    #[test]
    fn the_brains_own_words_pass_and_its_codes_do_not() {
        let own = "\u{201C}open x\u{201D} did not run: the screen changed; try again";
        assert_eq!(from_brain(own), own);
        for m in [
            "\u{201C}open x\u{201D} did not run: open_failed: Foo started but showed no window",
            "command failed (no_frame_mapping)",
        ] {
            check(&from_brain(m), m);
        }
        assert!(from_brain("did not run: open_failed: Foo started but showed no window").contains("taskbar"));
    }

    #[test]
    fn a_lost_connection_is_not_shown_raw() {
        for e in ["IO error: os error 10054", "handshake failed: x", "no session.created from the brain"] {
            check(&ended(e), e);
        }
        assert_eq!(ended("The brain did not start."), "The brain did not start.");
        assert_eq!(ended(NOTHING_HEARD), NOTHING_HEARD);
    }
}
