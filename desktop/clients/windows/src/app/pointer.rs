//! Flick's own cursor (brand/DESIGN.md): the logo mark, ink with a white
//! keyline. It leaves the island's mark, flies on a gentle curve to what
//! Flick acts on (swelling a little mid-flight), shows the blue click ring
//! where it lands, a small glass tag beside the tip (typing text out letter
//! by letter), and rests on its last target until the task ends: then it
//! flies home to the island, once. Between steps it stays where it is, however
//! long the next one takes to plan.
//! It never follows the user's pointer and never takes a click: the overlay
//! window lets everything through.

use super::{
    comp::{Host, v2, v3},
    gfx::{Canvas, Drawing, Gfx, Rect, Text},
    motion::{arc, ease_in_out, ease_out, flight_scale, flight_time},
    style,
    wnd,
};
use std::time::Instant;
use windows::{
    Win32::{
        Foundation::{HWND, RECT},
        UI::WindowsAndMessaging::{
            GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
        },
    },
    UI::Composition::SpriteVisual,
    core::w,
};

/// Seconds per letter when a tag types text out.
const TYPE_STEP: f32 = 0.035;
/// The click cue: one ring that grows and fades where the cursor lands.
const RING_GROW: f32 = style::CLICK_RING_TIME;
/// Room around the tip in the cursor's drawing (shadows, the swell).
const PAD: f32 = 14.;
/// Short text next to the work is cut to this many characters.
const NOTE_MAX: usize = 60;

#[derive(Clone, Debug, PartialEq)]
enum Leg {
    Hidden,
    Out { from: (f32, f32), to: (f32, f32), start: Instant, secs: f32 },
    Rest { since: Instant },
    Back { from: (f32, f32), to: (f32, f32), start: Instant, secs: f32 },
}

pub struct Pointer {
    pub hwnd: HWND,
    _host: Host,
    cursor: SpriteVisual,
    cursor_draw: Drawing,
    ring: SpriteVisual,
    ring_draw: Drawing,
    origin: (i32, i32),
    scale: f32,
    leg: Leg,
    pos: (f32, f32),
    tag: String,
    /// Text the tag types out, and when it started.
    typing: Option<Instant>,
    drawn_tag: Option<(String, f32)>,
    home: (f32, f32),
    going_home: bool,
    /// Slow 0.65, Normal 1, Fast 1.6.
    pub speed: f32,
}

/// The cursor with its tip at (`x`, `y`), `k` times its size (the swell
/// mid-flight), and its tag when there is one.
pub fn paint_cursor(cv: &Canvas, x: f32, y: f32, k: f32, tag: Option<&Text>) {
    if let Some(t) = tag {
        let r = tag_rect(x, y, t);
        cv.smoked(r, r.h / 2., style::TINT_TAG, style::HIGHLIGHT_SMALL, style::SHADOW_TAG);
        cv.text(t, r.x + style::TAG_PAD, r.y + (r.h - t.h) / 2., style::TEXT_1);
    }
    cv.cursor(x, y, style::CURSOR_BOX * k);
}

/// The tag's capsule beside a tip at (`x`, `y`).
pub fn tag_rect(x: f32, y: f32, t: &Text) -> Rect {
    let (dx, dy) = style::CAPSULE_OFFSET;
    Rect::new(x + dx, y + dy, t.w + 2. * style::TAG_PAD, style::TAG_H)
}

/// The click ring around (`x`, `y`) at `k` (0..1) of its 0.6 s: 34 DIPs,
/// stroke 2 to 0.8, scale 0.35 to 1.25 (ease-out), opacity 0.9 to 0.
pub fn paint_ring(cv: &Canvas, x: f32, y: f32, k: f32) {
    let k = k.clamp(0., 1.);
    let e = ease_out(k);
    let scale = 0.35 + 0.9 * e;
    let stroke = 2. - 1.2 * e;
    let alpha = 0.9 * (1. - k);
    if alpha > 0. {
        cv.stroke_circle(x, y, style::CLICK_RING / 2. * scale, style::BLUE.alpha(alpha), stroke);
    }
}

/// Where the cursor is `t` (0 to 1, eased here) of the way from `from` to
/// `to`, with the bow `max_bow` in the same unit.
pub fn along(from: (f32, f32), to: (f32, f32), max_bow: f32, t: f32) -> (f32, f32) {
    arc(from, to, max_bow, ease_in_out(t.clamp(0., 1.)))
}

/// Whether the cursor leaves its last target: only once the task is over
/// (`going_home`), after a moment's rest. Never on a timer alone.
fn leaves(going_home: bool, rested: f32) -> bool {
    going_home && rested >= style::REST
}

impl Pointer {
    pub fn new(g: &Gfx, capturable: bool) -> Result<Self, String> {
        let e = |e: windows::core::Error| e.to_string();
        let hwnd = wnd::overlay(w!("Flick cursor"), true)?;
        wnd::exclude_from_capture(hwnd, capturable);
        let host = Host::new(g, hwnd).map_err(e)?;
        let cursor_draw = g.drawing(1, 1).map_err(e)?;
        let cursor = g.comp.CreateSpriteVisual().map_err(e)?;
        cursor.SetBrush(&cursor_draw.brush).map_err(e)?;
        let ring_draw = g.drawing(1, 1).map_err(e)?;
        let ring = g.comp.CreateSpriteVisual().map_err(e)?;
        ring.SetBrush(&ring_draw.brush).map_err(e)?;
        ring.SetOpacity(0.).map_err(e)?;
        host.add(&ring).map_err(e)?;
        host.add(&cursor).map_err(e)?;
        let mut p = Self {
            hwnd,
            _host: host,
            cursor,
            cursor_draw,
            ring,
            ring_draw,
            origin: (0, 0),
            scale: 0.,
            leg: Leg::Hidden,
            pos: (0., 0.),
            tag: String::new(),
            typing: None,
            drawn_tag: None,
            home: (0., 0.),
            going_home: false,
            speed: 1.,
        };
        p.layout();
        Ok(p)
    }

    /// Cover the whole desktop (every monitor), one pixel short of full
    /// height so Windows never takes it for a full-screen app.
    pub fn layout(&mut self) {
        // SAFETY: plain queries.
        let (x, y, w, h) = unsafe {
            (
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_YVIRTUALSCREEN),
                GetSystemMetrics(SM_CXVIRTUALSCREEN),
                GetSystemMetrics(SM_CYVIRTUALSCREEN),
            )
        };
        self.origin = (x, y);
        let r = RECT { left: x, top: y, right: x + w, bottom: y + h - 1 };
        wnd::place(self.hwnd, r, self.leg != Leg::Hidden);
        self.drawn_tag = None;
    }

    pub fn busy(&self) -> bool {
        self.leg != Leg::Hidden
    }

    /// Where the cursor is now (screen pixels), while it is out.
    pub fn at(&self) -> Option<(i32, i32)> {
        (self.leg != Leg::Hidden).then(|| (self.pos.0.round() as i32, self.pos.1.round() as i32))
    }

    /// No tag: the question capsule takes its place next to the cursor.
    pub fn clear_tag(&mut self) {
        self.tag.clear();
        self.typing = None;
    }

    /// Short text next to the work (what Flick says while the cursor is out).
    pub fn note(&mut self, text: &str) {
        if matches!(self.leg, Leg::Hidden | Leg::Back { .. }) {
            return;
        }
        let text = text.trim();
        self.tag = if text.chars().count() > NOTE_MAX {
            format!("{}\u{2026}", text.chars().take(NOTE_MAX - 1).collect::<String>().trim_end())
        } else {
            text.to_string()
        };
        self.typing = None;
        // Rest again, so it stays a moment before going home.
        if let Leg::Rest { .. } = self.leg {
            self.leg = Leg::Rest { since: Instant::now() - std::time::Duration::from_secs_f32(RING_GROW) };
        }
    }

    /// A new tag for the target it is on or flying to: the brain names the
    /// step ("Typing “…”") just after the point it goes with.
    pub fn retag(&mut self, tag: &str, typing: bool) {
        if matches!(self.leg, Leg::Hidden | Leg::Back { .. }) {
            return;
        }
        self.tag = tag.to_string();
        self.typing = typing.then(Instant::now);
    }

    /// Fly to (`x`, `y`) in screen pixels. `typing` shows the tag's text
    /// being typed out.
    pub fn go(&mut self, g: &Gfx, home: (i32, i32), x: i32, y: i32, tag: &str, typing: bool) {
        self.home = (home.0 as f32, home.1 as f32);
        let from = match self.leg {
            Leg::Hidden => self.home,
            _ => self.pos,
        };
        if self.leg == Leg::Hidden {
            wnd::place(self.hwnd, self.window_rect(), true);
        }
        self.scale = wnd::monitor_at(x, y).scale;
        self.tag = tag.to_string();
        self.typing = typing.then(Instant::now);
        self.going_home = false;
        self.pos = from;
        let to = (x as f32, y as f32);
        let secs = self.flight_secs(from, to);
        self.leg = Leg::Out { from, to, start: Instant::now(), secs };
        let _ = self.ring.SetOpacity(0.);
        let _ = g;
    }

    fn flight_secs(&self, from: (f32, f32), to: (f32, f32)) -> f32 {
        let s = self.scale.max(1.);
        let d = ((to.0 - from.0).powi(2) + (to.1 - from.1).powi(2)).sqrt() / s;
        flight_time(d, self.speed)
    }

    fn back(&self, now: Instant) -> Leg {
        Leg::Back { from: self.pos, to: self.home, start: now, secs: self.flight_secs(self.pos, self.home) }
    }

    /// Fly back to the island and hide (the task is done).
    pub fn go_home(&mut self, home: (i32, i32)) {
        if matches!(self.leg, Leg::Hidden | Leg::Back { .. }) {
            return;
        }
        self.home = (home.0 as f32, home.1 as f32);
        self.going_home = true;
    }

    fn window_rect(&self) -> RECT {
        wnd::window_rect(self.hwnd)
    }

    /// Advance the flight; returns whether anything is still moving.
    pub fn frame(&mut self, g: &Gfx) -> bool {
        let now = Instant::now();
        let bow = 70. * self.scale.max(1.);
        let mut k = 1.;
        match self.leg.clone() {
            Leg::Hidden => return false,
            Leg::Out { from, to, start, secs } => {
                let u = now.duration_since(start).as_secs_f32() / secs;
                self.pos = along(from, to, bow, u);
                k = flight_scale(u);
                if u >= 1. {
                    self.pos = to;
                    k = 1.;
                    self.leg = Leg::Rest { since: now };
                }
            }
            Leg::Rest { since } => {
                let rested = now.duration_since(since).as_secs_f32();
                if leaves(self.going_home, rested) {
                    self.leg = self.back(now);
                }
                self.ring_frame(g, rested);
            }
            Leg::Back { from, to, start, secs } => {
                let u = now.duration_since(start).as_secs_f32() / secs;
                self.pos = along(from, to, bow, u);
                k = flight_scale(u);
                let _ = self.ring.SetOpacity(0.);
                if u >= 1. {
                    self.leg = Leg::Hidden;
                    self.tag.clear();
                    wnd::hide(self.hwnd);
                    return false;
                }
            }
        }
        self.place_cursor(g, k);
        true
    }

    fn shown_tag(&self) -> String {
        match (self.typing, matches!(self.leg, Leg::Rest { .. })) {
            (Some(_), false) => String::new(),
            (Some(start), true) => {
                let n = (start.elapsed().as_secs_f32() / TYPE_STEP) as usize;
                self.tag.chars().take(n.max(1)).collect()
            }
            (None, _) => self.tag.clone(),
        }
    }

    fn place_cursor(&mut self, g: &Gfx, k: f32) {
        let s = self.scale.max(1.);
        // Only the mark while it travels home.
        let tag = if matches!(self.leg, Leg::Back { .. }) { String::new() } else { self.shown_tag() };
        if self.drawn_tag.as_ref() != Some(&(tag.clone(), s)) {
            let tag_text = (!tag.is_empty()).then(|| g.text(&tag, style::TAG, 320., false).ok()).flatten();
            let tag_w = tag_text.as_ref().map_or(0., |t| style::CAPSULE_OFFSET.0 + t.w + 2. * style::TAG_PAD);
            let w = PAD * 2. + style::CURSOR_BOX.max(tag_w) + 12.;
            let h = PAD * 2. + style::CURSOR_BOX + style::TAG_H;
            let _ = self.cursor_draw.resize((w * s).ceil() as i32, (h * s).ceil() as i32);
            let _ = self.cursor_draw.draw(g, s, |cv: &Canvas| {
                paint_cursor(cv, PAD, PAD, 1., tag_text.as_ref());
                Ok(())
            });
            let _ = self.cursor.SetSize(v2(self.cursor_draw.w as f32, self.cursor_draw.h as f32));
            let _ = self.cursor.SetCenterPoint(v3(PAD * s, PAD * s));
            self.drawn_tag = Some((tag, s));
        }
        let _ = self.cursor.SetScale(windows_numerics::Vector3 { X: k, Y: k, Z: 1. });
        let pad = PAD * s;
        let _ = self.cursor.SetOffset(v3(
            (self.pos.0 - self.origin.0 as f32 - pad).round(),
            (self.pos.1 - self.origin.1 as f32 - pad).round(),
        ));
    }

    /// The click ring where it landed, redrawn while it grows and fades.
    fn ring_frame(&mut self, g: &Gfx, rested: f32) {
        let k = rested / RING_GROW;
        if k > 1. {
            let _ = self.ring.SetOpacity(0.);
            return;
        }
        let s = self.scale.max(1.);
        let size = style::CLICK_RING * 1.25 + 6.;
        let _ = self.ring_draw.resize((size * s).ceil() as i32, (size * s).ceil() as i32);
        let _ = self.ring_draw.draw(g, s, |cv| {
            paint_ring(cv, size / 2., size / 2., k);
            Ok(())
        });
        let px = self.ring_draw.w as f32;
        let _ = self.ring.SetSize(v2(px, px));
        let _ = self.ring.SetOpacity(1.);
        let _ = self.ring.SetOffset(v3(
            (self.pos.0 - self.origin.0 as f32 - px / 2.).round(),
            (self.pos.1 - self.origin.1 as f32 - px / 2.).round(),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_stays_between_steps_and_goes_home_once() {
        // Three steps, each planned for a long time: it never leaves.
        for planning in [3., 30., 600.] {
            assert!(!leaves(false, planning), "{planning} s between steps");
        }
        // The task is done: a moment on the last target, then home.
        assert!(!leaves(true, 0.5));
        assert!(leaves(true, style::REST));
    }

    /// The real cursor through a task with slow planning between its steps.
    #[test]
    #[ignore = "shows the cursor for a few seconds"]
    fn a_slow_task_sends_it_home_exactly_once() {
        let _queue = super::super::comp::ui_thread().unwrap();
        let g = Gfx::new().unwrap();
        wnd::register().unwrap();
        let mut p = Pointer::new(&g, false).unwrap();
        p.speed = 4.;
        let mut trips = 0;
        let mut run = |p: &mut Pointer, secs: f32| {
            let end = Instant::now() + std::time::Duration::from_secs_f32(secs);
            while Instant::now() < end {
                let was = matches!(p.leg, Leg::Back { .. });
                p.frame(&g);
                trips += (!was && matches!(p.leg, Leg::Back { .. })) as u32;
                std::thread::sleep(std::time::Duration::from_millis(8));
            }
            trips
        };
        for x in [300, 500] {
            p.go(&g, (200, 0), x, 300, "", false);
            assert_eq!(run(&mut p, 8.), 0, "home between steps");
            assert_eq!(p.at(), Some((x, 300)), "still on its last target");
        }
        p.go_home((200, 0)); // the task is done
        assert_eq!(run(&mut p, 5.), 1);
        p.go_home((200, 0)); // the session ends
        assert_eq!(run(&mut p, 3.), 1);
        assert!(!p.busy());
    }

    #[test]
    fn the_flight_starts_and_ends_where_it_should_and_bows() {
        let (a, b) = ((100., 10.), (900., 610.));
        assert_eq!(along(a, b, 70., 0.), a);
        let end = along(a, b, 70., 1.);
        assert!((end.0 - b.0).abs() < 0.01 && (end.1 - b.1).abs() < 0.01);
        // Half way it is off the straight line (a gentle curve).
        let mid = along(a, b, 70., 0.5);
        let straight = ((a.0 + b.0) / 2., (a.1 + b.1) / 2.);
        assert!(((mid.0 - straight.0).powi(2) + (mid.1 - straight.1).powi(2)).sqrt() > 20.);
        assert_eq!(along(a, b, 70., 2.), along(a, b, 70., 1.), "clamped");
    }
}
