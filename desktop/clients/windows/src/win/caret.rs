//! The caret of the bound target's focused text field, for typed lines that
//! must arrive whole (`crate::typing`): where the caret is (characters from
//! the start of the field) and the few characters just before it. Only the
//! bound target's own focused element; never a password field, and nothing
//! that `uia::reads_back` does not allow. Nothing read here leaves the
//! machine: it is compared with what Flick just typed.

use flick_client_core::privacy::TargetBinding;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationTextPattern, IUIAutomationTextRange,
    IUIAutomationValuePattern, TextPatternRangeEndpoint_End, TextPatternRangeEndpoint_Start, TextUnit_Character,
    UIA_TextPatternId, UIA_ValuePatternId,
};
use windows::Win32::UI::WindowsAndMessaging::{SMTO_ABORTIFHUNG, SendMessageTimeoutW};

use super::probe;
use crate::typing::Caret;
use crate::uia;

/// The Edit control message for the selection (winuser.h).
const EM_GETSEL: u32 = 0x00B0;
/// Far enough back to reach the start of any field.
const TO_START: i32 = -(1 << 30);

pub struct CaretReader {
    uia: IUIAutomation,
    target: TargetBinding,
}

impl CaretReader {
    /// None: UI Automation is not available (typing then goes unchecked).
    pub fn new(target: TargetBinding) -> Option<CaretReader> {
        // SAFETY: COM is initialized (MTA) by win::init on this thread.
        let uia = unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }.ok()?;
        Some(CaretReader { uia, target })
    }

    /// The caret with up to `n` characters before it. None: the focused
    /// element is not the target's, not a plain text field, or has no caret.
    pub fn read(&self, n: usize) -> Option<Caret> {
        let t = self.target;
        if probe::start_time(t.pid) != Some(t.start_time) {
            return None;
        }
        // SAFETY: plain UIA reads; the element is checked to be the bound
        // target's, and a password field (or an unknown one) is never read.
        unsafe {
            let e = self.uia.GetFocusedElement().ok()?;
            if e.CurrentProcessId().ok()? as u32 != t.pid {
                return None;
            }
            let is_password = e.CurrentIsPassword().map(|b| b.as_bool()).unwrap_or(true);
            if !uia::reads_back(e.CurrentControlType().ok()?.0, is_password) {
                return None;
            }
            let Ok(p) = e.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) else {
                return classic_edit(&e, n);
            };
            let sel = p.GetSelection().ok()?;
            if sel.Length().ok()? < 1 {
                return None;
            }
            let caret: IUIAutomationTextRange = sel.GetElement(0).ok()?;
            // The start of the selection: an inline suggestion lies after it.
            caret
                .MoveEndpointByRange(TextPatternRangeEndpoint_End, &caret, TextPatternRangeEndpoint_Start)
                .ok()?;
            let from_start = caret.Clone().ok()?;
            let at = from_start
                .MoveEndpointByUnit(TextPatternRangeEndpoint_Start, TextUnit_Character, TO_START)
                .ok()?
                .unsigned_abs() as usize;
            let before = caret.Clone().ok()?;
            before
                .MoveEndpointByUnit(TextPatternRangeEndpoint_Start, TextUnit_Character, -(n as i32))
                .ok()?;
            Some(Caret {
                at,
                before: before.GetText(-1).ok()?.to_string(),
            })
        }
    }
}

/// A classic Win32 Edit control (no text pattern through UI Automation's
/// proxy): its value, and the caret from EM_GETSEL. Only an "Edit" window
/// of the element itself. The two are read apart while keys may still be
/// arriving, so the caret is read before and after the value and must not
/// have moved.
///
/// # Safety
/// `e` is a live element of the bound target, checked by the caller.
unsafe fn classic_edit(e: &IUIAutomationElement, n: usize) -> Option<Caret> {
    // SAFETY: plain reads of the element and a selection query to its own
    // window; SMTO_ABORTIFHUNG keeps a hung app from stalling the session.
    unsafe {
        if e.CurrentClassName().ok()? != "Edit" {
            return None;
        }
        let h = HWND(e.CurrentNativeWindowHandle().ok()?.0);
        let value = e
            .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
            .ok()?;
        let selection = || {
            let mut sel = 0usize;
            let ok = SendMessageTimeoutW(
                h,
                EM_GETSEL,
                WPARAM(0),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                100,
                Some(&mut sel),
            )
            .0;
            (ok != 0).then_some(sel & 0xFFFF) // the selection's start, in UTF-16 units
        };
        for _ in 0..5 {
            let before = selection()?;
            let units: Vec<u16> = value.CurrentValue().ok()?.to_string().encode_utf16().collect();
            if selection()? != before || before > units.len() {
                std::thread::sleep(std::time::Duration::from_millis(5));
                continue;
            }
            if units.len() > 0xFFFF {
                return None; // past what EM_GETSEL's result can say
            }
            let head = String::from_utf16_lossy(&units[..before]);
            let at = head.chars().count();
            return Some(Caret {
                at,
                before: head.chars().skip(at.saturating_sub(n)).collect(),
            });
        }
        None
    }
}
