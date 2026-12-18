//! The question at the cursor (docs/design.md): before a risky step in
//! Auto mode, the cursor holds on the target and a smoked-glass capsule opens
//! beside it: the countdown ring, the question, Cancel (the default) and
//! Do it. Both take a click only; Do it is refused for the first 0.5 s. Running
//! out of time means no. Not a dialog: it never takes the keyboard, and only its
//! own shape takes clicks.

use super::{
    comp::{Host, Panel, PanelLook, allow_backdrop},
    gfx::{Canvas, Gfx, Rect},
    island::countdown,
    style,
    widgets::{self, ON_GLASS},
    wnd,
};
use std::time::Instant;
use windows::{
    Win32::{
        Foundation::{HWND, RECT},
        UI::WindowsAndMessaging::{MSG, WM_LBUTTONDOWN},
    },
    core::w,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Cancel,
    DoIt,
}

const H: f32 = style::CAPSULE_H;
const MAX_TEXT: f32 = 320.;
/// Do it is refused this long after the capsule opens.
const ARM: f32 = 0.5;

pub struct Capsule {
    pub hwnd: HWND,
    _host: Host,
    panel: Panel,
    hits: Vec<(Rect, Answer)>,
    scale: f32,
    shown: Option<String>,
    since: Instant,
    seconds: f32,
    at: (i32, i32),
}

fn look() -> PanelLook {
    PanelLook::glass(style::TINT_CAPSULE, style::HIGHLIGHT_SMALL, style::SHADOW_SMALL)
}

/// The capsule's top-left for a cursor tip at `at`, kept inside `work` (all
/// in pixels): at tip + (32, 8), flipped to tip - (width + 10) near the right
/// edge, and above the tip near the bottom.
pub fn place(at: (i32, i32), size: (i32, i32), work: RECT, scale: f32) -> (i32, i32) {
    let (dx, dy) = ((style::CAPSULE_OFFSET.0 * scale) as i32, (style::CAPSULE_OFFSET.1 * scale) as i32);
    let mut x = at.0 + dx;
    let mut y = at.1 + dy;
    if x + size.0 > work.right {
        x = at.0 - size.0 - (style::CAPSULE_FLIP_GAP * scale) as i32;
    }
    if y + size.1 > work.bottom {
        y = at.1 - dy - size.1;
    }
    (x.clamp(work.left, (work.right - size.0).max(work.left)), y.clamp(work.top, (work.bottom - size.1).max(work.top)))
}

/// The capsule's width for `question`, in DIPs.
fn width(g: &Gfx, question: &str) -> windows::core::Result<f32> {
    let text = g.text(question, style::LINE, MAX_TEXT, false)?;
    let pad = style::CAPSULE_PAD;
    Ok(pad + style::RING_SIZE + 10. + text.w + 14. + widgets::pill_w(g, "Cancel", style::PILL) + 6.
        + widgets::pill_w(g, "Do it", style::PILL)
        + style::CAPSULE_GAP)
}

/// The ring, the question and its two pills, from (0, 0). Returns Cancel
/// and Do it.
fn paint(cv: &Canvas, g: &Gfx, question: &str, left: f32, total: f32) -> windows::core::Result<(Rect, Rect)> {
    let p = &ON_GLASS;
    let w = width(g, question)?;
    let cy = H / 2.;
    let pad = style::CAPSULE_PAD;
    countdown(cv, g, pad + style::RING_SIZE / 2., cy, style::RING_SIZE, left, total)?;
    let text = g.text(question, style::LINE, MAX_TEXT, false)?;
    let no_w = widgets::pill_w(g, "Cancel", style::PILL);
    let yes_w = widgets::pill_w(g, "Do it", style::PILL);
    let pill_h = style::PILL_H;
    let yes = Rect::new(w - style::CAPSULE_GAP - yes_w, (H - pill_h) / 2., yes_w, pill_h);
    let no = Rect::new(yes.x - 6. - no_w, yes.y, no_w, pill_h);
    cv.text(&text, pad + style::RING_SIZE + 10., cy - text.h / 2., p.text);
    widgets::pill(cv, g, no, "Cancel", style::PILL, true, p)?;
    widgets::pill(cv, g, yes, "Do it", style::PILL, false, p)?;
    Ok((no, yes))
}

/// The capsule for a cursor tip at (`x`, `y`) DIPs on `cv` (stills), in a
/// `screen_w` DIP wide screen.
pub fn still(cv: &Canvas, g: &Gfx, question: &str, x: f32, y: f32, screen_w: f32, left: f32, total: f32) -> windows::core::Result<()> {
    let w = width(g, question)?;
    let work = RECT { left: 0, top: 0, right: screen_w as i32, bottom: 100_000 };
    let (cx, cy) = place((x as i32, y as i32), (w.ceil() as i32, H as i32), work, 1.);
    let (cx, cy) = (cx as f32, cy as f32);
    cv.translate(cx, cy);
    cv.smoked(Rect::new(0., 0., w, H), H / 2., style::TINT_CAPSULE, style::HIGHLIGHT_SMALL, style::SHADOW_SMALL);
    let drawn = paint(cv, g, question, left, total).map(|_| ());
    cv.translate(-cx, -cy);
    drawn
}

impl Capsule {
    pub fn new(g: &Gfx, capturable: bool) -> Result<Self, String> {
        let e = |e: windows::core::Error| e.to_string();
        let hwnd = wnd::overlay(w!("Flick question"), false)?;
        wnd::exclude_from_capture(hwnd, capturable);
        allow_backdrop(hwnd);
        let host = Host::new(g, hwnd).map_err(e)?;
        let panel = Panel::new(g, &look()).map_err(e)?;
        host.add(&panel.root).map_err(e)?;
        Ok(Self {
            hwnd,
            _host: host,
            panel,
            hits: Vec::new(),
            scale: 1.,
            shown: None,
            since: Instant::now(),
            seconds: 0.,
            at: (0, 0),
        })
    }

    /// Show `question` next to the cursor at `at` (screen pixels), with
    /// `seconds` to answer.
    pub fn show(&mut self, g: &Gfx, question: &str, at: (i32, i32), seconds: f32) {
        self.since = Instant::now();
        self.seconds = seconds;
        self.at = at;
        self.draw(g, question);
    }

    /// Count down: redraw the ring while it is shown.
    pub fn frame(&mut self, g: &Gfx) -> bool {
        let Some(q) = self.shown.clone() else { return false };
        self.draw(g, &q);
        true
    }

    fn draw(&mut self, g: &Gfx, question: &str) {
        let at = self.at;
        let left = (self.seconds - self.since.elapsed().as_secs_f32()).max(0.);
        let total = self.seconds;
        let m = wnd::monitor_at(at.0, at.1);
        let s = m.scale;
        self.scale = s;
        let Ok(w) = width(g, question) else { return };
        let (pw, ph) = ((w * s).ceil() as i32, (H * s).ceil() as i32);
        // The window has room for the shadow around the shape.
        let margin = (24. * s) as i32;
        let (x, y) = place(at, (pw, ph), m.work, s);
        let r = RECT { left: x - margin, top: y - margin, right: x + pw + margin, bottom: y + ph + margin };
        let _ = self.panel.drawing.resize(pw, ph);
        let _ = self.panel.place(g, margin as f32, margin as f32, pw as f32, ph as f32, ph as f32 / 2., s);
        let mut buttons = (Rect::default(), Rect::default());
        let _ = self.panel.drawing.draw(g, s, |cv| {
            buttons = paint(cv, g, question, left, total)?;
            Ok(())
        });
        let (no, yes) = buttons;
        let off = margin as f32 / s;
        self.hits = vec![
            (Rect::new(no.x + off, no.y + off, no.w, no.h), Answer::Cancel),
            (Rect::new(yes.x + off, yes.y + off, yes.w, yes.h), Answer::DoIt),
        ];
        wnd::place(self.hwnd, r, true);
        self.shown = Some(question.to_string());
    }

    pub fn hide(&mut self) {
        if self.shown.take().is_some() {
            wnd::hide(self.hwnd);
        }
    }

    pub fn hit(&self, msg: &MSG) -> Option<Answer> {
        if msg.hwnd != self.hwnd || msg.message != WM_LBUTTONDOWN || self.shown.is_none() {
            return None;
        }
        let (x, y) = wnd::mouse_xy(msg.lParam);
        let (x, y) = (x as f32 / self.scale, y as f32 / self.scale);
        let armed = self.since.elapsed().as_secs_f32() >= ARM;
        self.hits.iter().find(|(r, _)| r.contains(x, y)).map(|(_, a)| *a).filter(|a| *a == Answer::Cancel || armed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_capsule_sits_by_the_cursor_and_stays_on_screen() {
        let work = RECT { left: 0, top: 0, right: 1920, bottom: 1040 };
        assert_eq!(place((500, 400), (300, 40), work, 1.), (532, 408));
        // Near the right and bottom edges it flips to the other side.
        let (x, y) = place((1900, 1030), (300, 40), work, 1.);
        assert!(x + 300 <= 1920 && x < 1900);
        assert!(y + 40 <= 1040 && y < 1030);
        // Scaled offsets.
        assert_eq!(place((500, 400), (300, 40), work, 2.), (564, 416));
        // Flipped to the tip's left: tip - (width + 10).
        assert_eq!(place((1800, 400), (300, 40), work, 1.).0, 1800 - 310);
    }
}
