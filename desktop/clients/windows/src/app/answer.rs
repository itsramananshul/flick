//! A non-activating reading surface anchored below the strip.
use super::{
    comp::{Host, Panel, PanelLook},
    gfx::{Canvas, Gfx, Rect, Text},
    style::{self, hex},
    view::{Phase, View},
    wnd,
};
use windows::{
    Win32::{
        Foundation::{HWND, RECT},
        UI::WindowsAndMessaging::*,
    },
    core::w,
};

const GAP: f32 = 14.;
const R: f32 = 18.;
const PAD: f32 = 22.;
const TOP: f32 = 17.;
const LINE: f32 = 16.5 * 1.52;
const COPY: f32 = 30.;
const FONT: style::Font = style::Font {
    line_height: LINE,
    ..style::font(style::Face::Text, 16.5, 400)
};

fn look() -> PanelLook {
    // A host backdrop brush alone does not guarantee a blurred image.
    // Keep the same readable fallback on screen and in offscreen renders.
    let fill = hex(0x202022, 0.97);
    PanelLook {
        fill,
        fill_bottom: fill,
        border: hex(0xffffff, 0.12),
        ..PanelLook::solid(fill, style::SHADOW_CARD)
    }
}

struct Layout {
    body: Text,
    w: f32,
    h: f32,
    limit: f32,
}
impl Layout {
    fn new(g: &Gfx, text: &str, width: f32, height: f32) -> windows::core::Result<Self> {
        let max = (width - 32.).min(560.).max(100.);
        // Wrap against a constant column even as a partial answer grows.
        let body = g.text(text, FONT, max - 2. * PAD - 2., true)?;
        let w = (body.w.ceil() + 2. * PAD + 2.).clamp(72., max);
        let natural = body.h + 2. * TOP;
        // Whole lines only, so none is cut in half at the edge.
        let lines = ((height * 0.6 - COPY - 2. * TOP) / LINE).floor().max(1.);
        let h = natural.min(lines * LINE + 2. * TOP);
        Ok(Self {
            body,
            w,
            h,
            limit: natural - h,
        })
    }
    fn copy(&self) -> Rect {
        Rect::new(self.w - 70., self.h - 9., 58., COPY)
    }
    fn draw(&self, cv: &Canvas, g: &Gfx, v: &View) -> windows::core::Result<()> {
        let x = if self.body.h < LINE + 1. {
            (self.w - self.body.w) / 2.
        } else {
            PAD
        };
        let area = Rect::new(x, TOP, self.w - x - PAD + 2., self.h - 2. * TOP);
        let scroll = v.answer_scroll.min(self.limit);
        cv.answer_text(&self.body, area, scroll, style::PAPER);
        if v.phase == Phase::Working && !v.heard.as_ref().is_some_and(|h| h.flick) {
            let end = v.reading().unwrap_or_default().encode_utf16().count();
            let cx = x + self.body.caret_x(end) + 1.;
            let y = TOP + self.body.h - scroll - LINE;
            cv.clip(area, || cv.line((cx, y + 3.), (cx, y + LINE - 3.), style::PAPER, 1.));
        }
        if self.limit > 0.5 {
            // Always in sight beside a text that goes on.
            let knob = (area.h * area.h / self.body.h).max(24.);
            let y = TOP + (area.h - knob) * scroll / self.limit;
            let x = self.w - 12.;
            cv.fill_round(Rect::new(x, TOP, 4., area.h), 2., hex(0xffffff, 0.10));
            cv.fill_round(Rect::new(x, y, 4., knob), 2., hex(0xffffff, 0.45));
        }
        if v.answer_hover {
            let b = self.copy();
            let t = g.text("Copy", style::ROW, b.w, false)?;
            cv.text(&t, b.x + (b.w - t.w) / 2., b.y + (b.h - t.h) / 2., style::TEXT_2);
        }
        Ok(())
    }
}

pub fn still(
    cv: &Canvas,
    g: &Gfx,
    v: &View,
    width: f32,
    height: f32,
    strip: f32,
) -> windows::core::Result<()> {
    let Some(text) = v.reading() else { return Ok(()) };
    let layout = Layout::new(g, text, width, height)?;
    let mut state = v.clone();
    state.answer_scroll = (layout.limit / 2. / LINE).round() * LINE;
    let (x, y) = ((width - layout.w) / 2., strip + GAP);
    cv.translate(x, y);
    let shape = Rect::new(0., 0., layout.w, layout.h + if state.answer_hover { COPY } else { 0. });
    cv.shadows(shape, R, &[style::SHADOW_CARD]);
    cv.fill_round(shape, R, look().fill);
    cv.stroke_round(shape, R, look().border, 1.);
    let result = layout.draw(cv, g, &state);
    cv.translate(-x, -y);
    result
}

pub struct Block {
    hwnd: HWND,
    _host: Host,
    panel: Panel,
    rect: RECT,
    scale: f32,
    alpha: f32,
    animate: bool,
    shown: Option<(String, Phase, bool, f32, i32, i32, f32)>,
    copy: Rect,
    limit: f32,
}

fn inside(x: f32, y: f32, w: f32, h: f32) -> bool {
    let dx = (R - x.min(w - x)).max(0.);
    let dy = (R - y.min(h - y)).max(0.);
    dx * dx + dy * dy <= R * R
}
impl Block {
    pub fn new(g: &Gfx, capturable: bool) -> Result<Self, String> {
        let hwnd = wnd::overlay(w!("Flick answer"), true)?;
        wnd::exclude_from_capture(hwnd, capturable);
        let host = Host::new(g, hwnd).map_err(|e| e.to_string())?;
        let panel = Panel::new(g, &look()).map_err(|e| e.to_string())?;
        host.add(&panel.root).map_err(|e| e.to_string())?;
        let mut on = windows::core::BOOL(1);
        // SAFETY: this query writes one BOOL.
        unsafe {
            let _ = SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                Some((&mut on as *mut windows::core::BOOL).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            );
        }
        Ok(Self {
            hwnd,
            _host: host,
            panel,
            rect: RECT::default(),
            scale: 1.,
            alpha: 0.,
            animate: on.as_bool(),
            shown: None,
            copy: Rect::default(),
            limit: 0.,
        })
    }
    pub fn hover(&self) -> bool {
        if self.shown.is_none() {
            return false;
        }
        let (x, y) = wnd::cursor();
        let r = self.rect;
        let s = self.scale;
        inside(
            (x - r.left) as f32 / s,
            (y - r.top) as f32 / s,
            (r.right - r.left) as f32 / s,
            (r.bottom - r.top) as f32 / s,
        )
    }
    pub fn handle(&self, msg: &MSG, v: &mut View) -> bool {
        if msg.hwnd != self.hwnd || !self.hover() {
            return false;
        }
        match msg.message {
            WM_MOUSEWHEEL => {
                let delta = (msg.wParam.0 >> 16) as i16 as f32 / 120.;
                v.answer_scroll = (v.answer_scroll - delta * LINE * 3.).clamp(0., self.limit);
            }
            WM_LBUTTONDOWN => {
                let (x, y) = wnd::cursor();
                if self.copy.contains(
                    (x - self.rect.left) as f32 / self.scale,
                    (y - self.rect.top) as f32 / self.scale,
                ) && let Some(text) = v.reading()
                {
                    wnd::copy(self.hwnd, text);
                }
            }
            _ => return false,
        }
        true
    }
    pub fn frame(&mut self, g: &Gfx, v: &View, bottom: i32, dt: f32) -> bool {
        let text = v.reading();
        if text.is_none() && self.shown.is_none() {
            return false;
        }
        let goal = if text.is_some() { 1f32 } else { 0. };
        let step = if self.animate { dt / 0.14 } else { 1. };
        self.alpha += (goal - self.alpha).clamp(-step, step);
        let _ = self.panel.root.SetOpacity(self.alpha);
        let moving = self.alpha != goal;
        wnd::set_through(self.hwnd, !v.answer_hover || text.is_none());
        let Some(text) = text else {
            if !moving {
                wnd::hide(self.hwnd);
                self.shown = None;
            }
            return moving;
        };
        let monitor = wnd::primary();
        let s = monitor.scale;
        let work = monitor.work;
        let key = (
            text.to_string(),
            v.phase,
            v.answer_hover,
            v.answer_scroll,
            bottom,
            work.right - work.left,
            s,
        );
        if self.shown.as_ref() == Some(&key) {
            return moving;
        }
        let Ok(layout) = Layout::new(
            g,
            text,
            (work.right - work.left) as f32 / s,
            (work.bottom - work.top) as f32 / s,
        ) else {
            return moving;
        };
        self.scale = s;
        self.limit = layout.limit;
        let w = (layout.w * s).ceil() as i32;
        let h = ((layout.h + if v.answer_hover { COPY } else { 0. }) * s).ceil() as i32;
        let x = (work.left + work.right - w) / 2;
        let y = bottom + (GAP * s).round() as i32;
        let margin = (32. * s) as i32;
        self.rect = RECT {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        };
        self.copy = if v.answer_hover { layout.copy() } else { Rect::default() };
        let _ = self.panel.drawing.resize(w, h);
        let _ = self
            .panel
            .place(g, margin as f32, margin as f32, w as f32, h as f32, R * s, s);
        let _ = self.panel.drawing.draw(g, s, |cv| layout.draw(cv, g, v));
        wnd::place(
            self.hwnd,
            RECT {
                left: x - margin,
                top: y - margin,
                right: x + w + margin,
                bottom: y + h + margin,
            },
            true,
        );
        self.shown = Some(key);
        moving
    }
}
#[test]
fn rounded_corners_and_gap_pass_clicks_through() {
    assert!(!inside(1., 1., 200., 70.));
    assert!(!inside(40., -5., 200., 70.));
    assert!(inside(100., 40., 200., 70.));
}
