//! The island (docs/design.md): the one thing Flick shows on screen. It
//! hangs from the top centre of the work area: square top corners flush with
//! the edge, rounded bottom corners. At rest it is a pure black shape with
//! the mark and the state word. It opens (grows down and out, into smoked
//! glass) into ONE line: Ask, Listening, Working, Paused, Your turn,
//! Confirm or Done, then closes back. While the microphone is on, a small
//! green dot sits right of the mark in every state, brighter while it hears
//! speech; the words said over a task take the place of its title a moment.
//!
//! The window is topmost, never activated (except to type into the field),
//! has no taskbar button and lets clicks through everywhere outside the
//! shape. Sizes and colours are in `style.rs`.

use super::{
    comp::{Host, Panel, PanelLook, allow_backdrop},
    field::Field,
    gfx::{Canvas, Gfx, Rect},
    motion::Spring,
    settings::Side,
    style::{self, Rgba},
    view::{Mic, Phase, Sheet, View},
    widgets::{self, ON_GLASS},
    wnd,
};
use std::{collections::VecDeque, time::Instant};
use windows::{
    Win32::{
        Foundation::{HWND, RECT},
        UI::WindowsAndMessaging::{MSG, WM_LBUTTONDOWN},
    },
    core::w,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    /// The shape itself, outside any control.
    Island,
    Field,
    /// The Auto / Full access chip.
    Access,
    Stop,
    /// Cancel (the default) / Do it on a question.
    Cancel,
    DoIt,
    /// The mic button: always listening on or off.
    Mic,
    /// Settings.
    Gear,
    CopyAnswer,
    UpdateNow,
    Later,
}

/// Segoe Fluent Icons code points.
const GLYPH_MIC: char = '\u{E720}';
const GLYPH_GEAR: char = '\u{E713}';

/// Idle, no notch: the row's side padding and the gap after the mark.
const IDLE_SIDE: f32 = 26.;
const IDLE_GAP: f32 = 10.;
/// Open: the mark's inset from the left edge, the gap after it, and the
/// padding on the right.
const OPEN_LEFT: f32 = 14.;
const OPEN_GAP: f32 = 12.;
const OPEN_RIGHT: f32 = 10.;
/// The live dot and the gap between the mark and it.
const LIVE_DOT: f32 = 6.;
const LIVE_DOT_GAP: f32 = 7.;
/// Left of "Next: ...".
const NEXT_GAP: f32 = 10.;
/// Bars of the waveform beside the words said over a task.
const SMALL_WAVE: usize = 7;

pub struct Island {
    pub hwnd: HWND,
    _host: Host,
    panel: Panel,
    w: Spring,
    h: Spring,
    monitor: wnd::Monitor,
    /// Where it hangs: left, centre or right of the top edge.
    pub side: Side,
    win: RECT,
    scale: f32,
    /// Controls, in DIPs from the shape's top-left (the screen top).
    hits: Vec<(Rect, Hit)>,
    field_rect: Rect,
    pub field: Field,
    pub focused: bool,
    through: bool,
    pub scroll_limit: f32,
    wave: VecDeque<f32>,
    born: Instant,
    caret_since: Instant,
    topmost_at: Instant,
    /// The question on screen and when it was asked (the countdown).
    asked: Option<(String, Instant)>,
    drawn: Option<(View, String, bool, bool, i32, i32)>,
}

/// The spring for open and close: response 0.34 s, damping 0.86.
pub fn spring(v: f32) -> Spring {
    let k = (std::f32::consts::TAU / style::MORPH_RESPONSE).powi(2);
    Spring::new(v, k, style::MORPH_DAMPING)
}

fn idle_look() -> PanelLook {
    PanelLook::solid(style::ISLAND_IDLE_FILL, style::SHADOW_SMALL)
}

fn open_look() -> PanelLook {
    PanelLook::glass(style::TINT_CARD, style::HIGHLIGHT_CARD, style::SHADOW_CARD)
}

/// Whether it is open (smoked glass, one line) or at rest (black).
pub fn is_open(v: &View) -> bool {
    v.release.as_ref().is_some_and(|r| !r.2) || v.asking || v.sheet.is_some() || v.notice.is_some() || v.phase != Phase::Ready || v.listening()
}

/// The bottom corners for a height between idle and open.
fn radius_at(h: f32) -> f32 {
    let k = ((h - style::ISLAND_IDLE_H) / (style::ISLAND_ROW_H - style::ISLAND_IDLE_H)).clamp(0., 1.);
    style::ISLAND_IDLE_RADIUS + (style::ISLAND_OPEN_RADIUS - style::ISLAND_IDLE_RADIUS) * k
}

impl Island {
    pub fn new(g: &Gfx, capturable: bool) -> Result<Self, String> {
        let e = |e: windows::core::Error| e.to_string();
        let hwnd = wnd::overlay(w!("Flick"), true)?;
        wnd::exclude_from_capture(hwnd, capturable);
        allow_backdrop(hwnd);
        let host = Host::new(g, hwnd).map_err(e)?;
        let panel = Panel::new(g, &idle_look()).map_err(e)?;
        host.add(&panel.root).map_err(e)?;
        let (iw, ih) = idle_size(g, &View::default());
        let mut island = Self {
            hwnd,
            _host: host,
            panel,
            w: spring(iw),
            h: spring(ih),
            monitor: wnd::primary(),
            side: Side::Centre,
            win: RECT::default(),
            scale: 1.,
            hits: Vec::new(),
            field_rect: Rect::default(),
            field: Field::default(),
            focused: false,
            through: true,
            scroll_limit: 0.,
            wave: VecDeque::from(vec![0.; style::WAVE_BARS]),
            born: Instant::now(),
            caret_since: Instant::now(),
            topmost_at: Instant::now(),
            asked: None,
            drawn: None,
        };
        island.layout();
        Ok(island)
    }

    /// Size and place the window at the top of the primary monitor's work
    /// area (after a DPI or display change too).
    pub fn layout(&mut self) {
        self.monitor = wnd::primary();
        self.scale = self.monitor.scale;
        let s = self.scale;
        let m = style::SHADOW_MARGIN;
        let w = ((style::ISLAND_NOTICE_W + 2. * m) * s).ceil() as i32;
        let h = ((self.answer_cap() + m) * s).ceil() as i32;
        let r = self.monitor.work;
        let left = match self.side {
            Side::Left => r.left + (style::SIDE_GAP * s) as i32 - (m * s) as i32,
            Side::Centre => (r.left + r.right) / 2 - w / 2,
            Side::Right => r.right - (style::SIDE_GAP * s) as i32 + (m * s) as i32 - w,
        };
        self.win = RECT { left, top: r.top, right: left + w, bottom: r.top + h };
        wnd::place(self.hwnd, self.win, true);
        self.drawn = None;
    }

    fn answer_cap(&self) -> f32 {
        let r = self.monitor.work;
        ((r.bottom - r.top) as f32 * 0.45 / self.scale).max(style::ISLAND_ROW_H)
    }

    /// Advance the motion and redraw when something changed. Returns whether
    /// it is still moving (the loop keeps ticking).
    pub fn frame(&mut self, g: &Gfx, v: &View, dt: f32, level: Option<f32>) -> bool {
        if let Some(l) = level {
            self.wave.pop_front();
            self.wave.push_back(l.clamp(0., 1.));
        }
        match &v.sheet {
            Some(Sheet::Confirm { summary, .. }) => {
                if self.asked.as_ref().is_none_or(|(q, _)| q != summary) {
                    self.asked = Some((summary.clone(), Instant::now()));
                }
            }
            _ => self.asked = None,
        }
        let r = self.monitor.work;
        let width = (r.right - r.left) as f32 / self.scale - 2. * style::SIDE_GAP;
        let (tw, th, limit) = answer_size(g, v, width, self.answer_cap());
        self.scroll_limit = limit;
        self.w.target = tw;
        self.h.target = th;
        self.w.step(dt);
        self.h.step(dt);
        let moving = !(self.w.settled() && self.h.settled());
        // Keep it above full-screen windows where Windows allows.
        if self.topmost_at.elapsed().as_secs_f32() > 1. {
            self.topmost_at = Instant::now();
            wnd::place(self.hwnd, self.win, true);
        }
        let s = self.scale;
        let (w, h) = (self.w.value, self.h.value);
        let rad = radius_at(h);
        let open = is_open(v) || h > style::ISLAND_IDLE_H + 0.5;
        let _ = self.panel.set_look(&if open { open_look() } else { idle_look() });
        let (pw, ph) = ((w * s).round() as i32, ((h + rad) * s).round() as i32);
        let animated = v.phase == Phase::Working
            || v.hearing
            || (v.asking && self.focused)
            || self.asked.is_some();
        let blink = (self.caret_since.elapsed().as_millis() / 530) % 2 == 1;
        let key = (v.clone(), self.field.display() + &self.field.caret().to_string(), self.focused, blink, pw, ph);
        let same = self.drawn.as_ref().is_some_and(|d| {
            d.0.phase == key.0.phase
                && d.0.answer_hover == key.0.answer_hover
                && d.0.answer_scroll == key.0.answer_scroll
                && d.0.reading() == key.0.reading()
                && d.0.release == key.0.release
                && d.0.line() == key.0.line()
                && d.0.queue == key.0.queue
                && d.0.asking == key.0.asking
                && d.0.sheet == key.0.sheet
                && d.0.full_access == key.0.full_access
                && d.0.cursor_out == key.0.cursor_out
                && (d.0.mic, d.0.hearing, &d.0.heard) == (key.0.mic, key.0.hearing, &key.0.heard)
                && (d.1.as_str(), d.2, d.3, d.4, d.5) == (key.1.as_str(), key.2, key.3, key.4, key.5)
        });
        if same && !animated && !moving {
            return false;
        }
        let x = (self.shape_left(pw) - self.win.left) as f32;
        let _ = self.panel.drawing.resize(pw, ph);
        let _ = self.panel.place(g, x, -(rad * s).round(), pw as f32, ph as f32, rad * s, s);
        let t = self.born.elapsed().as_secs_f32();
        let left = self.asked.as_ref().map(|(_, at)| at.elapsed().as_secs_f32());
        let mut hits = Vec::new();
        let mut field_rect = Rect::default();
        let ctx = Ctx { field: &self.field, focused: self.focused, blink, wave: &self.wave, t, asked_for: left };
        let drawn = self.panel.drawing.draw(g, s, |cv| draw(cv, g, v, &ctx, (w, h), rad, &mut hits, &mut field_rect));
        if let Err(e) = drawn {
            eprintln!("island: {e}");
        }
        self.hits = hits;
        self.field_rect = field_rect;
        self.drawn = Some(key);
        moving || animated
    }

    /// The shape's left edge on screen for a width of `pw` pixels: against
    /// the margin on the left or right, centred otherwise.
    fn shape_left(&self, pw: i32) -> i32 {
        let margin = (style::SHADOW_MARGIN * self.scale) as i32;
        match self.side {
            Side::Left => self.win.left + margin,
            Side::Centre => (self.win.left + self.win.right - pw) / 2,
            Side::Right => self.win.right - margin - pw,
        }
    }

    /// The shape on screen, in pixels.
    fn shape_px(&self) -> RECT {
        let s = self.scale;
        let w = (self.w.value * s).round() as i32;
        let left = self.shape_left(w);
        RECT { left, top: self.win.top, right: left + w, bottom: self.win.top + (self.h.value * s).round() as i32 }
    }

    /// Clicks reach the shape and pass through everywhere else.
    pub fn hovered(&self) -> bool {
        !self.through
    }

    pub fn poll_through(&mut self) {
        let (x, y) = wnd::cursor();
        let r = self.shape_px();
        let radius = radius_at(self.h.value) * self.scale;
        let dx = (radius - (x - r.left).min(r.right - x) as f32).max(0.);
        let dy = (radius - (r.bottom - y) as f32).max(0.);
        let inside = x >= r.left && x < r.right && y >= r.top && y < r.bottom
            && dx * dx + dy * dy <= radius * radius;
        if inside == self.through {
            self.through = !inside;
            wnd::set_through(self.hwnd, self.through);
        }
    }

    /// A click inside the island, in client pixels.
    pub fn hit(&self, msg: &MSG) -> Option<(Hit, f32)> {
        if msg.hwnd != self.hwnd || msg.message != WM_LBUTTONDOWN {
            return None;
        }
        let (mx, my) = wnd::mouse_xy(msg.lParam);
        let shape = self.shape_px();
        let (x, y) = ((mx + self.win.left - shape.left) as f32 / self.scale, my as f32 / self.scale);
        if x < 0. || y < 0. || x > self.w.value || y > self.h.value {
            return None;
        }
        let hit = self.hits.iter().rev().find(|(r, _)| r.contains(x, y)).map_or(Hit::Island, |(_, h)| *h);
        Some((hit, x))
    }

    /// Put the caret where the field was clicked.
    pub fn click_field(&mut self, g: &Gfx, x: f32) {
        let pos = widgets::field_hit(g, self.field_rect, &self.field, x, style::FIELD_TEXT);
        self.field.place(pos, false);
        self.caret_since = Instant::now();
    }

    pub fn typed(&mut self) {
        self.caret_since = Instant::now();
    }

    /// Where Flick's cursor leaves from and comes back to: the mark's tip, in
    /// screen pixels.
    pub fn home(&self) -> (i32, i32) {
        let s = self.scale;
        let r = self.shape_px();
        let h = self.h.value;
        let open = h > style::ISLAND_IDLE_H + 0.5;
        let mx = if open { OPEN_LEFT } else { IDLE_SIDE };
        let (tx, ty) = mark_tip(Rect::new(mx, h / 2. - style::ISLAND_MARK / 2., style::ISLAND_MARK, style::ISLAND_MARK));
        (r.left + (tx * s) as i32, r.top + (ty * s) as i32)
    }

    /// A speaking-shaped waveform for the listening still (`--demo`).
    pub fn demo_wave(&mut self) {
        for (i, a) in self.wave.iter_mut().enumerate() {
            *a = demo_level(i);
        }
        self.drawn = None;
    }
}

/// A speaking-shaped level for bar `i` (stills).
pub fn demo_level(i: usize) -> f32 {
    let x = i as f32 / style::WAVE_BARS as f32;
    (0.2 + 0.75 * (x * 9.).sin().abs() * (x * 3.1 + 0.4).cos().abs()).clamp(0.05, 1.)
}

/// The tip of the mark drawn by `mark_in` in `r`.
fn mark_tip(r: Rect) -> (f32, f32) {
    use super::gfx::{MARK_BOUNDS, MARK_TIP};
    let h = r.h.min(r.w * 80. / 64.);
    let s = h / (MARK_BOUNDS[3] - MARK_BOUNDS[1]);
    let cx = r.x + r.w / 2. - ((MARK_BOUNDS[0] + MARK_BOUNDS[2]) / 2. - MARK_TIP.0) * s;
    let cy = r.y + r.h / 2. - ((MARK_BOUNDS[1] + MARK_BOUNDS[3]) / 2. - MARK_TIP.1) * s;
    (cx, cy)
}

fn idle_size(g: &Gfx, v: &View) -> (f32, f32) {
    let word = g.text(v.word(), style::STATE, 200., false).map_or(40., |t| t.w);
    ((2. * IDLE_SIDE + style::ISLAND_MARK + dot_room(v) + IDLE_GAP + word).round(), style::ISLAND_IDLE_H)
}

/// What the live dot adds right of the mark while the microphone is on.
fn dot_room(v: &View) -> f32 {
    if v.mic == Mic::On { LIVE_DOT_GAP + LIVE_DOT } else { 0. }
}

/// The microphone is on: a steady green dot, brighter and a little larger
/// while it hears speech.
fn live_dot(cv: &Canvas, v: &View, mark_right: f32, cy: f32) {
    if v.mic == Mic::On {
        let (a, k) = if v.hearing { (1., 1.25) } else { (0.75, 1.) };
        cv.fill_circle(mark_right + LIVE_DOT_GAP + LIVE_DOT / 2., cy, LIVE_DOT / 2. * k, style::GREEN.alpha(a));
    }
}

/// The newest `n` bars of the waveform from `x`. Returns where they end.
fn bars(cv: &Canvas, wave: &VecDeque<f32>, n: usize, x: f32, cy: f32) -> f32 {
    let (bw, gap) = (style::WAVE_BAR_W, style::WAVE_GAP);
    for (i, a) in wave.iter().skip(wave.len().saturating_sub(n)).enumerate() {
        let bh = style::WAVE_MIN + (style::WAVE_MAX - style::WAVE_MIN) * a.clamp(0., 1.);
        cv.fill_round(Rect::new(x + i as f32 * (bw + gap), cy - bh / 2., bw, bh), 1., style::TEXT_1);
    }
    x + n as f32 * (bw + gap)
}

/// A task runs, or waits for the user.
fn running(v: &View) -> bool {
    matches!(v.phase, Phase::Working | Phase::Waiting | Phase::Paused)
}

fn answer_room(v: &View) -> f32 {
    116. + dot_room(v) + if v.phase == Phase::Working { 70. } else { 0. }
        + if v.full_access { 88. } else { 0. }
}

fn answer_layout(g: &Gfx, text: &str, width: f32) -> windows::core::Result<super::gfx::Text> {
    let line = g.text(text, style::LINE, width, true)?;
    if line.h <= style::ISLAND_ROW_H - 24. {
        return Ok(line);
    }
    g.text(text, style::font(style::Face::Text, 13.5, 400), width, true)
}

pub fn answer_size(g: &Gfx, v: &View, max_width: f32, cap: f32) -> (f32, f32, f32) {
    let Some(text) = v.reading() else {
        let (w, h) = size_for(g, v);
        return (w, h, 0.);
    };
    let mut w = style::ISLAND_OPEN_W.min(max_width);
    let measure = |w: f32| answer_layout(g, text, w - answer_room(v)).map_or(0., |t| t.h);
    if measure(w) > style::ISLAND_ROW_H - 24. {
        w = 568f32.min(max_width);
    }
    let natural = (measure(w) + 24.).max(style::ISLAND_ROW_H);
    (w, natural.min(cap), (natural - cap).max(0.))
}

/// The shape's size for what it shows, in DIPs.
pub fn size_for(g: &Gfx, v: &View) -> (f32, f32) {
    if let Some((_, _, compact, _)) = &v.release {
        return if *compact {
            let (w,h) = idle_size(g,v);
            (w + 12.,h)
        } else { (620.,style::ISLAND_ROW_H) };
    }
    if !is_open(v) {
        return idle_size(g, v);
    }
    let mut w = style::ISLAND_OPEN_W;
    if let Some(n) = v.notice.as_deref().filter(|_| !v.asking && v.sheet.is_none() && !v.listening()) {
        // The mark, the red ! or the dot, Stop and the Full access tag.
        let around = if v.full_access { 170. } else { 90. } + dot_room(v);
        let text = g.text(n, style::LINE, 10_000., false).map_or(0., |t| t.w);
        w = (text + around).ceil().clamp(w, style::ISLAND_NOTICE_W);
    }
    // What waits brings its own room, so the task's title keeps all of its.
    if let Some(q) = v.queue.as_deref().filter(|_| v.sheet.is_none() && !v.asking && running(v)) {
        let text = g.text(q, style::NEXT, style::NEXT_MAX_W, false).map_or(0., |t| t.w);
        w += (text.min(style::NEXT_MAX_W) + NEXT_GAP).ceil();
    }
    (w, style::ISLAND_ROW_H)
}

/// What the drawing needs besides the view.
pub struct Ctx<'a> {
    pub field: &'a Field,
    pub focused: bool,
    pub blink: bool,
    pub wave: &'a VecDeque<f32>,
    /// Seconds since the island was made (the breathing dot).
    pub t: f32,
    /// Seconds since the question was asked (the countdown).
    pub asked_for: Option<f32>,
}

/// One state of the island drawn on `cv` (stills), hanging from y = 0 with
/// its centre at `cx`: the shape drawn here, then the content.
pub fn still(cv: &Canvas, g: &Gfx, v: &View, ctx: &Ctx, cx: f32) -> windows::core::Result<()> {
    let (w, h, _) = answer_size(g, v, 900., 270.);
    let x = (cx - w / 2.).round();
    let rad = radius_at(h);
    cv.translate(x, -rad);
    let shape = Rect::new(0., 0., w, h + rad);
    if is_open(v) {
        cv.smoked(shape, rad, style::TINT_CARD, style::HIGHLIGHT_CARD, style::SHADOW_CARD);
    } else {
        cv.shadows(shape, rad, &[style::SHADOW_SMALL, style::SHADOW_CONTACT]);
        cv.fill_round(shape, rad, style::ISLAND_IDLE_FILL);
    }
    let drawn = draw(cv, g, v, ctx, (w, h), rad, &mut Vec::new(), &mut Rect::default());
    cv.translate(-x, rad);
    drawn
}

/// Text that keeps its end: cut at the head with an ellipsis to fit `max_w`.
fn tail(g: &Gfx, s: &str, font: style::Font, max_w: f32) -> windows::core::Result<super::gfx::Text> {
    let t = g.text(s, font, 10_000., false)?;
    if t.w <= max_w {
        return Ok(t);
    }
    let chars: Vec<char> = s.chars().collect();
    let (mut lo, mut hi) = (0, chars.len());
    while lo < hi {
        let mid = (lo + hi) / 2;
        let cut: String = std::iter::once('\u{2026}').chain(chars[mid..].iter().copied()).collect();
        if g.text(&cut, font, 10_000., false)?.w <= max_w { hi = mid } else { lo = mid + 1 }
    }
    let cut: String = std::iter::once('\u{2026}').chain(chars[lo.min(chars.len())..].iter().copied()).collect();
    g.text(&cut, font, max_w, false)
}

/// The Stop capsule ending at `right`. Returns its rectangle.
fn stop(cv: &Canvas, g: &Gfx, right: f32, cy: f32) -> windows::core::Result<Rect> {
    let p = &ON_GLASS;
    let t = g.text("Stop", style::STOP, 100., false)?;
    let w = style::STOP_PAD * 2. + style::STOP_SQUARE + 5. + t.w;
    let r = Rect::new(right - w, cy - style::STOP_H / 2., w, style::STOP_H);
    cv.fill_round(r, r.h / 2., style::BUTTON_FILL);
    cv.stroke_round(r, r.h / 2., style::BUTTON_BORDER, 0.75);
    let sq = style::STOP_SQUARE;
    cv.fill_round(Rect::new(r.x + style::STOP_PAD, cy - sq / 2., sq, sq), 1.5, style::RED);
    cv.text(&t, r.x + style::STOP_PAD + sq + 5., cy - t.h / 2., p.text);
    Ok(r)
}

/// The microphone: white while it is on.
fn mic_button(cv: &Canvas, g: &Gfx, r: Rect, on: bool) {
    cv.fill_circle(r.x + r.w / 2., r.y + r.h / 2., r.w / 2., if on { style::PRIMARY } else { style::RIM });
    cv.glyph(g, GLYPH_MIC, r, 11.5, if on { style::INK } else { style::TEXT_1 });
}

/// The Full access tag ending at `right`. Returns its rectangle.
fn full_tag(cv: &Canvas, g: &Gfx, right: f32, cy: f32) -> windows::core::Result<Rect> {
    let t = g.text("Full access", style::CHIP, 200., false)?;
    let w = t.w + 2. * style::TAG_PAD_FULL;
    let r = Rect::new(right - w, cy - style::TAG_H_FULL / 2., w, style::TAG_H_FULL);
    cv.stroke_round(r, r.h / 2., style::BUTTON_BORDER, 1.);
    cv.text(&t, r.x + style::TAG_PAD_FULL, cy - t.h / 2., style::TEXT_1);
    Ok(r)
}

/// The countdown ring centred at (`cx`, `cy`): `left` of `total` seconds.
pub fn countdown(cv: &Canvas, g: &Gfx, cx: f32, cy: f32, size: f32, left: f32, total: f32) -> windows::core::Result<()> {
    let k = if total > 0. { (left / total).clamp(0., 1.) } else { 0. };
    cv.ring(cx, cy, size, style::RING_WIDTH, k, style::RING_TRACK, style::BLUE);
    let n = g.text(&format!("{}", left.ceil().max(0.) as i32), style::font(style::Face::Mono, size * 0.4, 600), size, false)?;
    cv.text(&n, cx - n.w / 2., cy - n.h / 2., style::TEXT_1);
    Ok(())
}

/// Draw one state of the island. Origin: the shape's top-left; content sits
/// `rad` below the drawing's top (the part above the screen edge).
#[allow(clippy::too_many_arguments)]
fn draw(
    cv: &Canvas,
    g: &Gfx,
    v: &View,
    ctx: &Ctx,
    (w, h): (f32, f32),
    rad: f32,
    hits: &mut Vec<(Rect, Hit)>,
    field_rect: &mut Rect,
) -> windows::core::Result<()> {
    let top = rad;
    let cy = top + h / 2.;
    let p = &ON_GLASS;
    let mark_alpha = if v.cursor_out { style::MARK_OUT } else { 1. };
    let m = style::ISLAND_MARK;

    if let Some(text) = v.reading() {
        if w <= answer_room(v) + 12. || h <= 24. { return Ok(()); }
        let row = top + style::ISLAND_ROW_H / 2.;
        cv.mark_in(Rect::new(OPEN_LEFT, row - m / 2., m, m), style::TEXT_1.alpha(mark_alpha));
        live_dot(cv, v, OPEN_LEFT + m, row);
        let mut right = w - OPEN_RIGHT;
        if v.phase == Phase::Working {
            let r = stop(cv, g, right, row)?;
            right = r.x - 6.;
            hits.push((Rect::new(r.x, r.y - top, r.w, r.h), Hit::Stop));
        }
        if v.full_access { right = full_tag(cv, g, right, row)?.x - 6.; }
        if v.answer_hover {
            let copy = Rect::new(right - 52., row - 15., 52., 30.);
            widgets::pill(cv, g, copy, "Copy", style::PILL, false, p)?;
            hits.push((Rect::new(copy.x, copy.y - top, copy.w, copy.h), Hit::CopyAnswer));
        }
        let area = Rect::new(OPEN_LEFT + m + dot_room(v) + OPEN_GAP, top + 12., w - answer_room(v), h - 24.);
        let body = answer_layout(g, text, area.w)?;
        let offset = v.answer_scroll.min((body.h - area.h).max(0.));
        cv.answer_text(&body, area, offset, p.text);
        return Ok(());
    }

    // At rest (and while closing): the mark and the state word in one row.
    let open = is_open(v);
    let room = ((h - style::ISLAND_IDLE_H) / (style::ISLAND_ROW_H - style::ISLAND_IDLE_H)).clamp(0., 1.);
    if !open {
        cv.mark_in(Rect::new(IDLE_SIDE, cy - m / 2., m, m), style::TEXT_1.alpha(mark_alpha));
        live_dot(cv, v, IDLE_SIDE + m, cy);
        if v.release.is_some() {
            let x = w - IDLE_SIDE;
            cv.fill_circle(x, cy, 7., style::TEXT_1);
            cv.line((x, cy + 3.5), (x, cy - 3.5), style::INK, 1.5);
            for side in [-1., 1.] {
                cv.line((x, cy - 3.5), (x + side * 3., cy - 0.5), style::INK, 1.5);
            }
        }
        let word = g.text(v.word(), style::STATE, 200., false)?;
        cv.text(&word, IDLE_SIDE + m + dot_room(v) + IDLE_GAP, cy - word.h / 2., style::TEXT_2);
        return Ok(());
    }
    let mut push = |r: Rect, hit: Hit| hits.push((Rect::new(r.x, r.y - top, r.w, r.h), hit));
    cv.set_alpha(room.max(0.15));
    cv.mark_in(Rect::new(OPEN_LEFT, cy - m / 2., m, m), style::TEXT_1.alpha(mark_alpha));
    live_dot(cv, v, OPEN_LEFT + m, cy);
    let x0 = OPEN_LEFT + m + dot_room(v) + OPEN_GAP;
    let mut right = w - OPEN_RIGHT;
    let line_text = |cv: &Canvas, s: &str, x: f32, right: f32, c: Rgba| -> windows::core::Result<()> {
        let t = g.text(s, style::LINE, (right - x).max(10.), false)?;
        cv.text(&t, x, cy - t.h / 2., c);
        Ok(())
    };

    if let Some((title, notes, false, retry)) = &v.release {
        if w < 390. { return Ok(()); }
        let action = if *retry { "Try again" } else { "Update now" };
        for (label, hit) in [(action, Hit::UpdateNow), ("Later", Hit::Later)] {
            let width = widgets::pill_w(g, label, style::PILL);
            let r = Rect::new(right - width, cy - 15., width, 30.);
            if hit == Hit::UpdateNow {
                widgets::pill(cv, g, r, label, style::PILL, true, p)?;
            } else {
                let text = g.text(label, style::PILL, width, false)?;
                cv.text(&text, r.x + (width - text.w) / 2., cy - text.h / 2., style::TEXT_2);
            }
            push(r, hit);
            right = r.x - 7.;
        }
        let title = g.text(title, style::ROW_STRONG, right - x0, false)?;
        let notes = g.text(notes, style::NOTE, right - x0, false)?;
        cv.text(&title, x0, cy - title.h, p.text);
        cv.text(&notes, x0, cy, style::TEXT_2);
        return Ok(());
    }

    // A question (Auto mode): the countdown ring, the question, Cancel. Do it
    // is in the capsule at the cursor; with no cursor out, both are here.
    if let Some(Sheet::Confirm { summary, seconds }) = &v.sheet {
        let size = style::RING_SIZE;
        let left = (seconds - ctx.asked_for.unwrap_or(0.)).max(0.);
        countdown(cv, g, x0 + size / 2., cy, size, left, *seconds)?;
        let tx = x0 + size + 10.;
        if v.cursor_out {
            let t = g.text("Cancel", style::PILL, 200., false)?;
            let r = Rect::new(right - t.w - 2. * style::PILL_PAD, cy - style::PILL_H / 2., t.w + 2. * style::PILL_PAD, style::PILL_H);
            cv.text(&t, r.x + style::PILL_PAD, cy - t.h / 2., style::TEXT_2);
            push(r, Hit::Cancel);
            right = r.x - 6.;
        } else {
            let ph = style::PILL_H;
            let yes_w = widgets::pill_w(g, "Do it", style::PILL);
            let no_w = widgets::pill_w(g, "Cancel", style::PILL);
            let yes_r = Rect::new(right - yes_w, cy - ph / 2., yes_w, ph);
            let no_r = Rect::new(yes_r.x - 6. - no_w, cy - ph / 2., no_w, ph);
            widgets::pill(cv, g, no_r, "Cancel", style::PILL, true, p)?;
            widgets::pill(cv, g, yes_r, "Do it", style::PILL, false, p)?;
            push(no_r, Hit::Cancel);
            push(yes_r, Hit::DoIt);
            right = no_r.x - 10.;
        }
        line_text(cv, summary, tx, right, p.text)?;
        cv.set_alpha(1.);
        return Ok(());
    }

    // Ask: a one-line field, the mic (white while it is on), the Auto / Full
    // access chip, the gear.
    if v.asking {
        let gear = Rect::new(right - style::ICON_BUTTON, cy - style::ICON_BUTTON / 2., style::ICON_BUTTON, style::ICON_BUTTON);
        cv.glyph(g, GLYPH_GEAR, gear, style::ICON_GLYPH, style::TEXT_2);
        push(gear, Hit::Gear);
        let label = if v.full_access { "Full access" } else { "Auto" };
        let cw = widgets::pill_w_pad(g, label, style::CHIP, style::CHIP_PAD);
        let chip = Rect::new(gear.x - 4. - cw, cy - style::CHIP_H / 2., cw, style::CHIP_H);
        if v.full_access {
            cv.fill_round(chip, chip.h / 2., style::PRIMARY);
        } else {
            cv.fill_round(chip, chip.h / 2., style::CHIP_AUTO_FILL);
            cv.stroke_round(chip, chip.h / 2., style::RIM, 1.);
        }
        let ct = g.text(label, style::CHIP, cw, false)?;
        cv.text(&ct, chip.x + (cw - ct.w) / 2., cy - ct.h / 2., if v.full_access { style::INK } else { style::TEXT_2 });
        push(chip, Hit::Access);
        let mic = Rect::new(chip.x - 8. - style::MIC, cy - style::MIC / 2., style::MIC, style::MIC);
        mic_button(cv, g, mic, v.mic != Mic::Off);
        push(mic, Hit::Mic);
        let fx = OPEN_LEFT + m + dot_room(v) + 8.;
        let fr = Rect::new(fx, cy - style::ASK_FIELD_H / 2., mic.x - 8. - fx, style::ASK_FIELD_H);
        let has_text = !ctx.field.is_empty();
        let cap = if has_text { widgets::keycap_w(g, "\u{21B5}", style::KEYCAP_H) + 6. } else { 0. };
        widgets::field(cv, g, fr, ctx.field, "Ask Flick", ctx.focused, ctx.blink, p, style::FIELD_TEXT, fr.h / 2., cap)?;
        if has_text {
            widgets::keycap(cv, g, fr.right() - 8. - cap + 6., cy, "\u{21B5}", p, style::KEYCAP_H)?;
        }
        *field_rect = Rect::new(fr.x, fr.y - top, fr.w, fr.h);
        push(fr, Hit::Field);
        cv.set_alpha(1.);
        return Ok(());
    }

    // Show the latest words with a caret while they are being said.
    let said = |x: f32, right: f32| -> windows::core::Result<()> {
        let Some(h) = &v.heard else {
            return line_text(cv, "Hearing you", x, right, style::TEXT_2);
        };
        if h.flick {
            return line_text(cv, &h.text, x, right, p.text);
        }
        let mut right = right;
        if let Some(hint) = h.hint {
            let t = g.text(hint, style::LINE, 300., false)?;
            cv.text(&t, right - t.w, cy - t.h / 2., p.text);
            right -= t.w + NEXT_GAP;
        }
        let t = tail(g, &h.text, style::LINE, (right - x - 4.).max(10.))?;
        cv.text(&t, x, cy - t.h / 2., p.text);
        if v.hearing && !ctx.blink {
            let x = x + t.w + 2.;
            cv.line((x, cy - 8.), (x, cy + 8.), style::BLUE, 1.5);
        }
        Ok(())
    };
    let working = running(v);

    // Listening: a live 14-bar waveform, the words as they are heard, the
    // typing switch, and the microphone, white while it is on.
    if v.listening() && !working {
        let mic = Rect::new(right - style::MIC, cy - style::MIC / 2., style::MIC, style::MIC);
        mic_button(cv, g, mic, v.mic != Mic::Off);
        push(mic, Hit::Mic);
        if v.heard.as_ref().is_some_and(|h| h.hint.is_some()) {
            // What to say takes the place of the typing switch.
            let tx = bars(cv, ctx.wave, ctx.wave.len(), x0, cy) + 10.;
            said(tx, mic.x - 12.)?;
            cv.set_alpha(1.);
            return Ok(());
        }
        let hint = g.text("type", style::CHIP, 100., false)?;
        let kw = widgets::keycap_w(g, "Ctrl+D", 18.);
        let hx = mic.x - 10. - hint.w;
        cv.text(&hint, hx, cy - hint.h / 2., style::TEXT_3);
        widgets::keycap(cv, g, hx - 5. - kw, cy, "Ctrl+D", p, 18.)?;
        let tx = bars(cv, ctx.wave, ctx.wave.len(), x0, cy) + 10.;
        said(tx, hx - 5. - kw - 12.)?;
        cv.set_alpha(1.);
        return Ok(());
    }

    match v.phase {
        // Working: a small white breathing dot, the task's title, Stop.
        // Paused and Your turn: their line, Stop. What waits ("Next: ...")
        // is at the right. What the user says over it
        // shows in place of the title, then the title is back.
        Phase::Working | Phase::Waiting | Phase::Paused => {
            let r = stop(cv, g, right, cy)?;
            push(r, Hit::Stop);
            right = r.x - 8.;
            if v.full_access {
                right = full_tag(cv, g, right, cy)?.x - 8.;
            }
            let mut x = x0;
            if v.phase == Phase::Working {
                let a = 0.725 + 0.275 * (ctx.t * style::WORK_DOT_RATE).sin();
                cv.fill_circle(x + style::WORK_DOT / 2., cy, style::WORK_DOT / 2., style::TEXT_1.alpha(a));
                x += style::WORK_DOT + 14.;
            }
            if v.hearing {
                x = bars(cv, ctx.wave, SMALL_WAVE, x, cy) + 10.;
            }
            // What waits, dimmed at the right; words said over the task have
            // the line to themselves.
            if let Some(q) = v.queue.as_deref().filter(|_| v.heard.is_none() && !v.hearing) {
                let t = g.text(q, style::NEXT, style::NEXT_MAX_W, false)?;
                let w = t.w.min(style::NEXT_MAX_W);
                cv.text(&t, right - w, cy - t.h / 2., style::TEXT_3);
                right -= w + NEXT_GAP;
            }
            if v.heard.is_some() { said(x, right)? } else { line_text(cv, &v.line(), x, right, p.text)? }
        }
        // Done: a green check and the one-line result. Stopped or a notice:
        // the reason, with a red ! for an error.
        _ => {
            if v.full_access {
                right = full_tag(cv, g, right, cy)?.x - 8.;
            }
            let failed = v.phase == Phase::Stopped && v.notice.as_deref().is_some_and(|n| n != "Stopped");
            if v.phase == Phase::Done && v.notice.is_none() {
                widgets::check(cv, x0 + 5.5, cy, 11., style::GREEN, 2.);
                line_text(cv, &v.line(), x0 + 11. + 9., right, p.text)?;
            } else if failed {
                let bang = g.text("!", style::font(style::Face::Text, 13., 700), 20., false)?;
                cv.text(&bang, x0 + 2., cy - bang.h / 2., style::RED);
                line_text(cv, &v.line(), x0 + bang.w + 12., right, p.text)?;
            } else {
                line_text(cv, &v.line(), x0, right, style::TEXT_2)?;
            }
        }
    }
    cv.set_alpha(1.);
    Ok(())
}
