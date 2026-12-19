//! Low-level keyboard and mouse hook data to the core's user events, pure.
//! The real monitor (`win::monitor`) installs WH_KEYBOARD_LL and WH_MOUSE_LL
//! on a thread of its own, never swallows an event (always CallNextHookEx),
//! and feeds these to the session: Esc twice stops everything, other user
//! input while the agent works takes over.
//!
//! The agent's own SendInput records carry `EVENT_TAG` in dwExtraInfo, so the
//! arbiter ignores them. Input injected by any other program has another tag
//! and counts as the user's, which is the safe side.

use flick_client_core::safety::{UserEvent, UserEventKind};

pub const WM_KEYDOWN: u32 = 0x0100;
pub const WM_KEYUP: u32 = 0x0101;
pub const WM_SYSKEYDOWN: u32 = 0x0104;
pub const WM_SYSKEYUP: u32 = 0x0105;
pub const WM_MOUSEMOVE: u32 = 0x0200;
pub const WM_LBUTTONDOWN: u32 = 0x0201;
pub const WM_LBUTTONUP: u32 = 0x0202;
pub const WM_RBUTTONDOWN: u32 = 0x0204;
pub const WM_RBUTTONUP: u32 = 0x0205;
pub const WM_MBUTTONDOWN: u32 = 0x0207;
pub const WM_MBUTTONUP: u32 = 0x0208;
pub const WM_MOUSEWHEEL: u32 = 0x020A;
pub const WM_XBUTTONDOWN: u32 = 0x020B;
pub const WM_XBUTTONUP: u32 = 0x020C;
pub const WM_MOUSEHWHEEL: u32 = 0x020E;
pub const VK_ESCAPE: u32 = 0x1B;

/// `MOD_*` bits, as `RegisterHotKey` takes them, for the modifiers held.
pub const MOD_ALT: u32 = 1;
pub const MOD_CONTROL: u32 = 2;
pub const MOD_SHIFT: u32 = 4;
pub const MOD_WIN: u32 = 8;

/// Shift, Ctrl, Alt and the Windows keys, either side.
pub fn is_modifier(vk: u32) -> bool {
    matches!(vk, 0x10 | 0x11 | 0x12 | 0x5B | 0x5C | 0xA0..=0xA5)
}

/// One of Flick's own shortcuts: `MOD_*` bits and the key (the talk key,
/// Ctrl+Alt+Space by default).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shortcut {
    pub modifiers: u32,
    pub vk: u32,
}

/// What a GetMessageW return value means for a message loop: a message to
/// dispatch (non-zero), WM_QUIT (0), or an error (-1). Treating -1 as a
/// message, as `BOOL::as_bool` does, spins the loop forever.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pumped {
    Message,
    Quit,
    Failed,
}

pub fn pumped(get_message: i32) -> Pumped {
    match get_message {
        0 => Pumped::Quit,
        -1 => Pumped::Failed,
        _ => Pumped::Message,
    }
}

/// When the hook thread dies, Esc twice can no longer be seen: the session
/// stops as if the user pressed it (fail-safe), and the run ends.
pub fn hooks_lost(t: f64) -> [UserEvent; 2] {
    let esc = |t| UserEvent {
        kind: UserEventKind::KeyDown { escape: true },
        tag: 0,
        t,
    };
    [esc(t), esc(t + 0.01)]
}

/// Input that stops a typed line in drive mode: a key or button press or a
/// scroll by the user, not the agent's own tagged input. Releases and plain
/// pointer moves do not count.
pub fn counts_as_user_input(e: &UserEvent) -> bool {
    e.tag != flick_client_core::safety::EVENT_TAG
        && matches!(
            e.kind,
            UserEventKind::KeyDown { .. } | UserEventKind::MouseDown | UserEventKind::Scroll
        )
}

/// The same event in one of Flick's own windows (its text field, its
/// buttons): not the user taking over. Esc stays Esc everywhere.
pub fn in_own_window(e: UserEvent) -> UserEvent {
    match e.kind {
        UserEventKind::KeyDown { escape: false } | UserEventKind::MouseDown | UserEventKind::Scroll => UserEvent {
            kind: UserEventKind::OwnShortcut,
            ..e
        },
        _ => e,
    }
}

/// KBDLLHOOKSTRUCT fields to an event. Input another program sends counts as
/// the user's, as on macOS: only Flick's own tag is left out. `extra` is dwExtraInfo; `held` the
/// `MOD_*` bits held as the key went down or up; `own` Flick's shortcuts.
/// A modifier alone is `Modifier` and a key of Flick's own shortcut (with its
/// modifiers held, auto-repeat included) is `OwnShortcut`: neither is the
/// user taking over.
pub fn keyboard(wparam: u32, vk: u32, extra: usize, held: u32, own: &[Shortcut], t: f64) -> Option<UserEvent> {
    let down = match wparam {
        WM_KEYDOWN | WM_SYSKEYDOWN => true,
        WM_KEYUP | WM_SYSKEYUP => false,
        _ => return None,
    };
    let kind = if vk == VK_ESCAPE && down {
        UserEventKind::KeyDown { escape: true }
    } else if is_modifier(vk) {
        UserEventKind::Modifier
    } else if own.iter().any(|s| s.vk == vk && s.modifiers == held) {
        UserEventKind::OwnShortcut
    } else if down {
        UserEventKind::KeyDown { escape: false }
    } else {
        UserEventKind::KeyUp
    };
    Some(UserEvent {
        kind,
        tag: extra as i64,
        t,
    })
}

/// MSLLHOOKSTRUCT fields to an event. `extra` is dwExtraInfo; (`x`, `y`)
/// where the pointer is (physical pixels).
pub fn mouse(wparam: u32, extra: usize, x: i32, y: i32, t: f64) -> Option<UserEvent> {
    let kind = match wparam {
        WM_MOUSEMOVE => UserEventKind::MouseMoveTo { x, y },
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN => UserEventKind::MouseDown,
        WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP | WM_XBUTTONUP => UserEventKind::MouseUp,
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => UserEventKind::Scroll,
        _ => return None,
    };
    Some(UserEvent {
        kind,
        tag: extra as i64,
        t,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::EXTRA_INFO;
    use flick_client_core::safety::{Decision, InputArbiter};

    #[test]
    fn user_escape_twice_kills_and_agent_input_is_ignored() {
        let mut a = InputArbiter::new();
        let esc = |t| keyboard(WM_KEYDOWN, VK_ESCAPE, 0, 0, &[], t).unwrap();
        assert_eq!(a.observe(esc(0.0), true), Decision::Interrupt);
        assert_eq!(a.observe(esc(0.4), true), Decision::KillAll);
        // The agent's own Esc (tagged) never counts toward Esc twice.
        let mut a = InputArbiter::new();
        let ours = |t| keyboard(WM_KEYDOWN, VK_ESCAPE, EXTRA_INFO, 0, &[], t).unwrap();
        assert_eq!(a.observe(ours(0.0), true), Decision::Ignore);
        assert_eq!(a.observe(ours(0.1), true), Decision::Ignore);
        assert!(!a.kill.stopped());
    }

    #[test]
    fn a_failed_message_loop_stops_instead_of_spinning() {
        assert_eq!(pumped(1), Pumped::Message);
        assert_eq!(pumped(0), Pumped::Quit);
        assert_eq!(pumped(-1), Pumped::Failed, "-1 is an error, not a message");
        let mut a = InputArbiter::new();
        let d: Vec<Decision> = hooks_lost(5.0).into_iter().map(|e| a.observe(e, false)).collect();
        assert_eq!(d.last(), Some(&Decision::KillAll), "losing the hooks stops the session");
    }

    #[test]
    fn user_clicks_take_over_and_unknown_messages_are_skipped() {
        let mut a = InputArbiter::new();
        assert_eq!(
            a.observe(mouse(WM_LBUTTONDOWN, 0, 0, 0, 1.0).unwrap(), true),
            Decision::Interrupt
        );
        assert_eq!(
            a.observe(mouse(WM_LBUTTONDOWN, EXTRA_INFO, 0, 0, 1.1).unwrap(), true),
            Decision::Ignore
        );
        assert_eq!(
            keyboard(WM_SYSKEYDOWN, 0x12, 0, 0, &[], 0.0).unwrap().kind,
            UserEventKind::Modifier
        );
        assert_eq!(
            keyboard(WM_SYSKEYDOWN, 0x41, 0, MOD_ALT, &[], 0.0).unwrap().kind,
            UserEventKind::KeyDown { escape: false }
        );
        assert_eq!(mouse(WM_MOUSEHWHEEL, 0, 0, 0, 0.0).unwrap().kind, UserEventKind::Scroll);
        assert!(mouse(0x0999, 0, 0, 0, 0.0).is_none());
        assert!(keyboard(0x0999, VK_ESCAPE, 0, 0, &[], 0.0).is_none());
    }

    #[test]
    fn flicks_own_windows_are_not_taking_over_and_esc_stays_esc() {
        let mut a = InputArbiter::new();
        for e in [
            keyboard(WM_KEYDOWN, 0x41, 0, 0, &[], 1.0),
            mouse(WM_LBUTTONDOWN, 0, 0, 0, 1.0),
            mouse(WM_MOUSEWHEEL, 0, 0, 0, 1.0),
        ] {
            assert_eq!(a.observe(in_own_window(e.unwrap()), true), Decision::Ignore);
            assert_eq!(a.observe(e.unwrap(), true), Decision::Interrupt, "in another app");
        }
        let esc = |t| in_own_window(keyboard(WM_KEYDOWN, VK_ESCAPE, 0, 0, &[], t).unwrap());
        assert_eq!(a.observe(esc(2.0), false), Decision::Ignore);
        assert_eq!(a.observe(esc(2.3), false), Decision::KillAll);
    }

    #[test]
    fn only_the_users_presses_and_scrolls_stop_a_typed_line() {
        let user = |e: Option<UserEvent>| counts_as_user_input(&e.unwrap());
        assert!(user(keyboard(WM_KEYDOWN, VK_ESCAPE, 0, 0, &[], 0.0)));
        assert!(user(keyboard(WM_SYSKEYDOWN, 0x41, 0, MOD_ALT, &[], 0.0)));
        assert!(user(mouse(WM_RBUTTONDOWN, 0, 0, 0, 0.0)));
        assert!(user(mouse(WM_MOUSEWHEEL, 0, 0, 0, 0.0)));
        // The agent's own typing is tagged and never stops itself.
        assert!(!user(keyboard(WM_KEYDOWN, 0x41, EXTRA_INFO, 0, &[], 0.0)));
        assert!(!user(mouse(WM_LBUTTONDOWN, EXTRA_INFO, 0, 0, 0.0)));
        // Releases and a bumped mouse do not count.
        assert!(!user(keyboard(WM_KEYUP, 0x10, 0, 0, &[], 0.0)));
        assert!(!user(mouse(WM_LBUTTONUP, 0, 0, 0, 0.0)));
        assert!(!user(mouse(WM_MOUSEMOVE, 0, 0, 0, 0.0)));
        // Nor do the modifiers alone or Flick's own talk key.
        let talk = [Shortcut {
            modifiers: MOD_CONTROL | MOD_ALT,
            vk: 0x20,
        }];
        assert!(!user(keyboard(WM_KEYDOWN, 0x11, 0, 0, &talk, 0.0)));
        assert!(!user(keyboard(WM_KEYDOWN, 0x20, 0, MOD_CONTROL | MOD_ALT, &talk, 0.0)));
    }

    #[test]
    fn remapped_keys_and_repeats_do_not_interrupt() {
        let own = [
            Shortcut {
                modifiers: 12,
                vk: 0x37,
            },
            Shortcut { modifiers: 0, vk: 0x77 },
        ];
        let mut a = InputArbiter::new();
        for (vk, mods) in [(0x37, 12), (0x77, 0)] {
            for t in [0.1, 0.6] {
                let event = keyboard(WM_KEYDOWN, vk, 0, mods, &own, t).unwrap();
                assert_eq!(event.kind, UserEventKind::OwnShortcut);
                assert!(!counts_as_user_input(&event));
                assert_eq!(a.observe(event, true), Decision::Ignore);
            }
        }
        assert_eq!(
            a.observe(keyboard(WM_KEYDOWN, 0x37, 0, 4, &own, 1.).unwrap(), true),
            Decision::Interrupt
        );
    }

    #[test]
    fn holding_and_letting_go_of_the_talk_key_never_takes_over() {
        // Ctrl+Alt+Space held while a command runs, Space auto-repeating,
        // then let go in any order: the "open Safari" said twice (Mac).
        let talk = [Shortcut {
            modifiers: MOD_CONTROL | MOD_ALT,
            vk: 0x20,
        }];
        let both = MOD_CONTROL | MOD_ALT;
        let seq = [
            keyboard(WM_KEYDOWN, 0xA2, 0, 0, &talk, 0.0),
            keyboard(WM_SYSKEYDOWN, 0xA4, 0, MOD_CONTROL, &talk, 0.05),
            keyboard(WM_SYSKEYDOWN, 0x20, 0, both, &talk, 0.1),
            keyboard(WM_SYSKEYDOWN, 0x20, 0, both, &talk, 0.6),
            keyboard(WM_SYSKEYDOWN, 0x20, 0, both, &talk, 0.65),
            keyboard(WM_KEYUP, 0xA2, 0, both, &talk, 1.0),
            keyboard(WM_SYSKEYUP, 0x20, 0, MOD_ALT, &talk, 1.02),
            keyboard(WM_KEYUP, 0xA4, 0, MOD_ALT, &talk, 1.04),
        ];
        let mut a = InputArbiter::new();
        for e in seq {
            assert_eq!(a.observe(e.unwrap(), true), Decision::Ignore);
        }
        // Space without the talk modifiers is typing: it takes over.
        assert_eq!(
            a.observe(keyboard(WM_KEYDOWN, 0x20, 0, 0, &talk, 2.0).unwrap(), true),
            Decision::Interrupt
        );
    }
}
