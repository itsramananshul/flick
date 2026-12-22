//! Settings (docs/design.md): always black. A 760 x 560 ink window, a 188
//! wide sidebar (the mark and Flick, the pages, the connection) with a white
//! pill on the page shown, and dark grouped cards: General, Agent, Voice,
//! Safety, Privacy, Shortcuts, Link, Updates, About. Changes apply at once,
//! as on the Mac.
//!
//! CLIs are checked with their own status commands only (`detect.rs`);
//! their credential files are never read. The API key is kept with DPAPI.

use super::{
    bindings::{ACTIONS, DEFAULTS, OFF},
    comp::{Host, Panel, PanelLook},
    gfx::{Canvas, Gfx, Rect},
    link::{self, Act, Link, Place, Say},
    onboard::mic_allowed,
    settings::{CursorSpeed, Hotkey, Provider, Settings, Side},
    setup::{self, Draft, Hit, Hits, Scan},
    speech::{self, Speech},
    updates::{self, State, Updates},
    style::{self, Rgba},
    widgets::{self, ON_INK},
    wnd::{self, Edit},
};
use std::time::Instant;
use windows::{
    Win32::{
        Foundation::{HWND, POINT, RECT},
        Graphics::{
            Dwm::{DWMWINDOWATTRIBUTE, DwmSetWindowAttribute},
            Gdi::MapWindowPoints,
        },
        UI::{HiDpi::AdjustWindowRectExForDpi, WindowsAndMessaging::*},
    },
    core::{HSTRING, w},
};

pub enum Outcome {
    Nothing,
    Saved(Settings),
    Closed,
}

pub const PAGES: [(&str, char); 9] = [
    ("General", '\u{E9E9}'),
    ("Agent", '\u{E945}'),
    ("Voice", '\u{E720}'),
    ("Safety", '\u{EA18}'),
    ("Privacy", '\u{ED1A}'),
    ("Shortcuts", '\u{E765}'),
    ("Updates", '\u{E895}'),
    ("About", '\u{E946}'),
    ("Link", '\u{E71B}'),
];
pub const AGENT: usize = 1;
pub const UPDATES: usize = 6;
/// Last in `PAGES`, so the page an update remembers (`Handover`) is the same
/// page in the version before and after it.
pub const LINK: usize = 8;
/// The sidebar, top to bottom, in the Mac's order.
const SIDEBAR: [usize; 9] = [0, 1, 2, 3, 4, 5, LINK, UPDATES, 7];
/// The sidebar's native buttons, after the Shortcuts page's own 15.
const NAV_SHORTCUTS: usize = 15;
const NAV_LINK: usize = 16;
const BUTTONS: usize = 17;

/// What Settings shows, without a window: the window draws it, and so do
/// the stills (`--render`).
pub struct Page {
    pub d: Draft,
    pub recording: Option<usize>,
    pub pending: Option<(usize, Hotkey)>,
    selected: Option<usize>,
    pub scan: Scan,
    pub page: usize,
    pub scroll: f32,
    /// The brain is running (the sidebar's connection dot).
    pub connected: bool,
    content_h: f32,
    hits: Hits,
    rects: [Rect; 5],
    caret_since: Instant,
    mic: Option<bool>,
    pub updates: Updates,
    seen: u64,
    pub speech: Speech,
    seen_speech: u64,
    pub link: link::Ui,
}

/// A row's control, on the right.
enum Ctl<'a> {
    None,
    Switch(bool, Hit),
    Segments(Vec<&'a str>, Option<usize>, fn(usize) -> Hit),
    Value(String),
    Binding(usize),
    Keys(Vec<String>, Option<(&'a str, Hit)>),
    Button(&'a str, Hit),
    // Settings > Link. These use the row's whole width.
    /// A button under the note; dimmed when it cannot do anything yet.
    Below(&'a str, Act, bool),
    /// One of several: a circle, checked when chosen.
    Choice(bool, Act),
    /// A text field under its label.
    Field(Act, Say),
    /// The open invitation.
    Invite(&'a link::Invite),
    /// The sentence that came of an action.
    Said,
}

struct Row<'a> {
    title: &'a str,
    note: String,
    ctl: Ctl<'a>,
}

fn row<'a>(title: &'a str, note: impl Into<String>, ctl: Ctl<'a>) -> Row<'a> {
    Row { title, note: note.into(), ctl }
}

/// The window's frame in the same ink (dark caption, ink border).
pub fn ink_frame(hwnd: HWND) {
    const DARK: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(20);
    const BORDER: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(34);
    const CAPTION: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(35);
    const TEXT: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(36);
    let on: i32 = 1;
    let ink: u32 = 0x000C_0B0B; // COLORREF of #0B0B0C
    let white: u32 = 0x00FF_FFFF;
    // SAFETY: 4-byte values for a live window; older Windows ignores them.
    unsafe {
        let _ = DwmSetWindowAttribute(hwnd, DARK, (&on as *const i32).cast(), 4);
        let _ = DwmSetWindowAttribute(hwnd, BORDER, (&ink as *const u32).cast(), 4);
        let _ = DwmSetWindowAttribute(hwnd, CAPTION, (&ink as *const u32).cast(), 4);
        let _ = DwmSetWindowAttribute(hwnd, TEXT, (&white as *const u32).cast(), 4);
    }
}

/// A plain window of `w` x `h` DIPs centred on the primary monitor's work area.
pub fn centred_window(title: windows::core::PCWSTR, w: f32, h: f32) -> Result<HWND, String> {
    let style_ = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
    let ex = WS_EX_NOREDIRECTIONBITMAP | WS_EX_APPWINDOW;
    let m = wnd::primary();
    let s = m.scale;
    let mut r = RECT { left: 0, top: 0, right: (w * s) as i32, bottom: (h * s) as i32 };
    // SAFETY: plain computation.
    unsafe {
        let _ = AdjustWindowRectExForDpi(&mut r, style_, false, ex, (96. * s) as u32);
    }
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    let (cx, cy) = ((m.work.left + m.work.right) / 2, (m.work.top + m.work.bottom) / 2);
    let rect = RECT {
        left: cx - w / 2,
        top: cy - h / 2,
        right: cx - w / 2 + w,
        bottom: cy - h / 2 + h,
    };
    wnd::create(ex, style_, title, rect)
}

pub fn flat(fill: style::Rgba) -> PanelLook {
    PanelLook::solid(fill, style::NO_SHADOW)
}

impl Page {
    pub fn new(settings: &Settings) -> Self {
        Self {
            d: Draft::new(settings),
            recording: None,
            pending: None,
            selected: None,
            scan: Scan::start(),
            page: 0,
            scroll: 0.,
            connected: true,
            content_h: 0.,
            hits: Vec::new(),
            rects: [Rect::default(); 5],
            caret_since: Instant::now(),
            mic: mic_allowed(),
            updates: Updates::fixed(State::NotChecked, None),
            seen: 0,
            speech: Speech::new(),
            seen_speech: 0,
            link: link::Ui::new(Link::fixed(link::State::default())),
        }
    }

    /// A text field has the keyboard.
    pub fn typing(&self) -> bool {
        self.d.focus.is_some() || self.page == LINK && self.link.typing().is_some()
    }

    fn blink(&self) -> bool {
        (self.caret_since.elapsed().as_millis() / 530) % 2 == 1
    }

    /// Draw the whole window `w` x `h` DIPs. Keeps where the controls are.
    pub fn draw(&mut self, cv: &Canvas, g: &Gfx, w: f32, h: f32) -> windows::core::Result<()> {
        let mut hits = Vec::new();
        let mut rects = [Rect::default(); 5];
        let blink = self.typing() && self.blink();
        cv.fill_round(Rect::new(0., 0., w, h), 0., style::PREFS_BG);
        let view = Rect::new(style::SIDEBAR_W, 0., w - style::SIDEBAR_W, h);
        let mut content = Ok(0.);
        cv.clip(view, || content = self.paint_page(cv, g, view, blink, &mut hits, &mut rects));
        let content = content?;
        // A thin scrollbar when the page is taller than the window.
        if content > h + 1. {
            let thumb_h = (h * h / content).max(32.);
            let t = self.scroll / (content - h);
            let r = Rect::new(w - 4. - style::SCROLL_W, 4. + t * (h - 8. - thumb_h), style::SCROLL_W, thumb_h);
            cv.fill_round(r, style::SCROLL_W / 2., style::SCROLL_THUMB);
        }
        if let Some(m) = &self.d.message {
            let mt = g.text(m, style::NOTE, view.w - 2. * style::PAGE_PAD_X, true)?;
            let r = Rect::new(view.x + 20., h - mt.h - 26., view.w - 40., mt.h + 14.);
            cv.smoked(r, 10., style::TINT_CARD, style::HIGHLIGHT_SMALL, style::SHADOW_SMALL);
            cv.text(&mt, r.x + 12., r.y + 7., style::TEXT_1);
        }
        self.sidebar(cv, g, h, &mut hits)?;
        self.hits = hits;
        self.rects = rects;
        self.content_h = content;
        Ok(())
    }

    fn sidebar(&self, cv: &Canvas, g: &Gfx, h: f32, hits: &mut Hits) -> windows::core::Result<()> {
        let p = &ON_INK;
        let sw = style::SIDEBAR_W;
        cv.fill_round_gradient(Rect::new(0., 0., sw, h), 0., style::SIDEBAR_TOP, style::SIDEBAR_BOTTOM);
        cv.line((sw - 0.5, 0.), (sw - 0.5, h), style::DIVIDER, 1.);
        // The mark (18) and Flick (15 semibold).
        let by = 18.;
        cv.mark_in(Rect::new(22., by, 18., 18.), style::TEXT_1);
        let brand = g.text("Flick", style::BRAND, 120., false)?;
        cv.text(&brand, 48., by + 9. - brand.h / 2., p.text);
        let mut y = 62.;
        for i in SIDEBAR {
            let (name, glyph) = &PAGES[i];
            let r = Rect::new(12., y, sw - 24., style::NAV_H);
            let on = i == self.page;
            if on {
                cv.fill_round(r, r.h / 2., style::PRIMARY);
            }
            let c = if on { style::INK } else { style::TEXT_2 };
            cv.glyph(
                g,
                *glyph,
                Rect::new(r.x + 10., r.y + (r.h - 18.) / 2., 18., 18.),
                12.5,
                c,
            );
            let t = g.text(name, if on { style::NAV_ON } else { style::NAV }, r.w - 44., false)?;
            cv.text(
                &t,
                r.x + 38.,
                r.y + (r.h - t.h) / 2.,
                if on { style::INK } else { style::TEXT_2 },
            );
            // Tab reaches two pages here: show which one it is on.
            if nav_button(i).is_some_and(|id| self.selected == Some(id)) {
                cv.stroke_round(r, r.h / 2., p.focus, style::FOCUS_RING);
            }
            hits.push((r, Hit::Nav(i)));
            y += style::NAV_H + 2.;
        }
        let (dot, word) = if self.connected { (style::GREEN, "Connected") } else { (style::TEXT_3, "Not connected") };
        let t = g.text(word, style::NOTE_STRONG, sw - 40., false)?;
        let ty = h - 18. - t.h;
        cv.fill_circle(26., ty + t.h / 2., 3.5, dot);
        cv.text(&t, 36., ty, style::TEXT_2);
        Ok(())
    }

    pub fn scroll_by(&mut self, dy: f32, h: f32) {
        let max = (self.content_h - h).max(0.);
        self.scroll = (self.scroll + dy).clamp(0., max);
    }

    pub fn go_to(&mut self, page: usize) {
        self.recording = None;
        self.selected = None;
        self.d.focus = None;
        self.page = page.min(PAGES.len() - 1);
        self.scroll = 0.;
        self.d.message = None;
        if self.page == UPDATES {
            self.updates.opened();
        }
        self.link.at = None;
        if self.page == LINK {
            self.link.link.send(link::Cmd::Status);
        }
    }

    /// Link page: scroll to what `link.show` names, and leave no empty room
    /// when the page got shorter. Returns whether it moved.
    fn reveal(&mut self, h: f32) -> bool {
        let was = self.scroll;
        let show = std::mem::take(&mut self.link.show);
        let rects: Vec<Rect> = self
            .hits
            .iter()
            .filter(|(_, hit)| matches!(hit, Hit::Link(a) if show.contains(a)))
            .map(|(r, _)| *r)
            .collect();
        if let Some(top) = rects.iter().map(|r| r.y).reduce(f32::min) {
            let bottom = rects.iter().map(|r| r.bottom()).fold(top, f32::max);
            // Below the window: up until it shows, but never past its top.
            self.scroll += if top < 24. {
                top - 24.
            } else {
                (bottom + 24. - h).max(0.).min(top - 24.)
            };
        }
        self.scroll_by(0., h);
        self.scroll != was
    }

    /// The whole page's height, as last drawn (stills).
    pub fn height(&self) -> f32 {
        self.content_h
    }

    /// Scroll to the end (stills).
    pub fn scroll_to_end(&mut self, h: f32) {
        self.scroll = (self.content_h - h).max(0.);
    }

    /// One grouped card: a section header (11 semibold), then the rows with
    /// 1 DIP dividers. Returns the new y.
    #[allow(clippy::too_many_arguments)]
    fn group(&self, cv: &Canvas, g: &Gfx, x: f32, mut y: f32, w: f32, header: Option<&str>, rows: &[Row], hits: &mut Hits) -> windows::core::Result<f32> {
        let p = &ON_INK;
        if let Some(hd) = header {
            let t = g.text(hd, style::SECTION, w, false)?;
            cv.text(&t, x + 10., y, style::TEXT_3);
            y += t.h + 8.;
        }
        // Measure, draw the card, then the rows on it.
        cv.set_mute(true);
        let mut total = 0.;
        for r in rows {
            total += self.row(cv, g, x, 0., w, r, &mut Vec::new())?;
        }
        cv.set_mute(false);
        let card = Rect::new(x, y, w, total);
        cv.fill_round(card, style::CARD_RADIUS, style::CARD_FILL);
        cv.stroke_round(card, style::CARD_RADIUS, style::CARD_BORDER, 1.);
        let mut ry = y;
        for (i, r) in rows.iter().enumerate() {
            let rh = self.row(cv, g, x, ry, w, r, hits)?;
            ry += rh;
            if i + 1 < rows.len() {
                cv.line((x + 10., ry), (x + w - 10., ry), p.line, 1.);
            }
        }
        Ok(y + total + 24.)
    }

    /// One row: title (13) and note (12) on the left, the control on the
    /// right. Returns its height.
    #[allow(clippy::too_many_arguments)]
    fn row(&self, cv: &Canvas, g: &Gfx, x: f32, y: f32, w: f32, r: &Row, hits: &mut Hits) -> windows::core::Result<f32> {
        let p = &ON_INK;
        let (pad, vpad) = (10., 11.);
        let right = x + w - pad;
        if matches!(
            r.ctl,
            Ctl::Below(..) | Ctl::Choice(..) | Ctl::Field(..) | Ctl::Invite(_) | Ctl::Said
        ) {
            let h = self.link_row(cv, g, Rect::new(x + pad, y + vpad, w - 2. * pad, 0.), r, hits)?;
            return Ok(h + 2. * vpad);
        }
        let ctl_w = match &r.ctl {
            Ctl::Binding(_) => 292.,
            Ctl::None => 0.,
            Ctl::Switch(..) => 40.,
            Ctl::Segments(l, ..) => widgets::segments_w(g, l, style::ROW, 64.),
            Ctl::Value(v) => g.text(v, style::ROW, 300., false)?.w,
            Ctl::Keys(k, b) => {
                k.iter().map(|k| widgets::keycap_w(g, k, 24.) + 6.).sum::<f32>()
                    + b.map_or(0., |(l, _)| widgets::pill_w_pad(g, l, style::ROW, 12.) + 6.)
            }
            Ctl::Button(l, _) => widgets::pill_w_pad(g, l, style::ROW, 12.),
            _ => 0.,
        };
        let tw = if r.title.is_empty() { w - 2. * pad } else { (w - 2. * pad - ctl_w - 16.).max(80.) };
        // Controls that sit on the title's line let the note run the full
        // width below them (as on the Mac); a switch stays beside the text.
        let ctl_h: f32 = match &r.ctl {
            Ctl::Binding(_) => 36.,
            Ctl::Segments(..) => 28.,
            Ctl::Keys(..) | Ctl::Button(..) => 26.,
            _ => 0.,
        };
        let note_w = if ctl_h > 0. { w - 2. * pad } else { tw };
        let title = if r.title.is_empty() {
            None
        } else {
            Some(g.text(r.title, style::ROW, tw, self.page == LINK)?)
        };
        let line_h = title.as_ref().map_or(0., |t| t.h.max(ctl_h));
        let note = if r.note.is_empty() {
            None
        } else {
            Some(g.text(&r.note, style::NOTE, note_w, true)?)
        };
        let body = line_h + note.as_ref().map_or(0., |n| n.h + if line_h > 0. { 4. } else { 0. });
        let h = (body + 2. * vpad).max(40.);
        let top = y + (h - body) / 2.;
        let cy = top + line_h / 2.;
        if let Some(t) = &title {
            cv.text(t, x + pad, cy - t.h / 2., p.text);
        }
        if let Some(n) = &note {
            cv.text(n, x + pad, top + body - n.h, p.dim);
        }
        match &r.ctl {
            Ctl::Binding(i) => {
                let label = self.binding_label(*i);
                let mut left = right - ctl_w;
                for (j, (text, width)) in [(label.as_str(), 148.), ("Clear", 58.), ("Default", 74.)]
                    .into_iter()
                    .enumerate()
                {
                    let id = 3 * i + j;
                    if !self.show_key_button(id) {
                        continue;
                    }
                    let br = Rect::new(left, cy - 18., width, 36.);
                    widgets::button(cv, g, br, text, style::ROW, self.selected == Some(id), p, 8.)?;
                    hits.push((br, Hit::Hotkey(id)));
                    left += width + 6.;
                }
            }
            Ctl::None => {}
            Ctl::Switch(on, hit) => {
                let sr = Rect::new(right - 40., y + h / 2. - 12., 40., 24.);
                widgets::switch(cv, sr, *on, p);
                hits.push((sr.inset(-6., -6.), *hit));
            }
            Ctl::Segments(labels, sel, f) => {
                let sr = Rect::new(right - ctl_w, cy - 14., ctl_w, 28.);
                for (i, seg) in widgets::segments(cv, g, sr, labels, *sel, style::ROW, p)?.into_iter().enumerate() {
                    hits.push((seg, f(i)));
                }
            }
            Ctl::Value(v) => {
                let t = g.text(v, style::ROW, 300., false)?;
                cv.text(&t, right - t.w, cy - t.h / 2., p.dim);
            }
            Ctl::Keys(keys, button) => {
                let mut kx = right;
                if let Some((label, hit)) = button {
                    let bw = widgets::pill_w_pad(g, label, style::ROW, 12.);
                    let br = Rect::new(kx - bw, cy - 13., bw, 26.);
                    widgets::button(cv, g, br, label, style::ROW, false, p, 7.)?;
                    hits.push((br, *hit));
                    kx = br.x - 6.;
                }
                let widths: Vec<f32> = keys.iter().map(|k| widgets::keycap_w(g, k, 24.)).collect();
                kx -= widths.iter().sum::<f32>() + 6. * (keys.len().saturating_sub(1)) as f32;
                for (k, kw) in keys.iter().zip(widths) {
                    widgets::keycap(cv, g, kx, cy, k, p, 24.)?;
                    kx += kw + 6.;
                }
            }
            Ctl::Button(label, hit) => {
                let br = Rect::new(right - ctl_w, cy - 13., ctl_w, 26.);
                widgets::button(cv, g, br, label, style::ROW, false, p, 7.)?;
                hits.push((br, *hit));
            }
            _ => {}
        }
        Ok(h)
    }

    /// A row of the Link page that uses the whole width, inside `r` (its
    /// height is not used). Returns the height.
    fn link_row(&self, cv: &Canvas, g: &Gfx, r: Rect, row: &Row, hits: &mut Hits) -> windows::core::Result<f32> {
        let p = &ON_INK;
        if let Ctl::Invite(i) = &row.ctl {
            return link::invite_card(cv, g, r, i, link::unix_now(), hits);
        }
        let said = matches!(row.ctl, Ctl::Said);
        let x = r.x + if matches!(row.ctl, Ctl::Choice(..)) { 26. } else { 0. };
        let w = r.right() - x;
        let mut y = r.y;
        if !row.title.is_empty() {
            let t = g.text(row.title, style::ROW, w, true)?;
            cv.text(&t, x, y, p.text);
            if let Ctl::Field(_, label) = row.ctl {
                hits.push((Rect::new(x, y, w, t.h), Hit::Link(Act::Say(label))));
            }
            y += t.h + 4.;
        }
        if !row.note.is_empty() {
            let t = g.text(&row.note, style::NOTE, w, true)?;
            cv.text(&t, x, y, if said { p.text } else { p.dim });
            if said {
                hits.push((Rect::new(x, y, w, t.h), Hit::Link(Act::Say(Say::Note))));
            }
            y += t.h + 4.;
        }
        match row.ctl {
            Ctl::Below(label, act, ready) => {
                y += if y > r.y { 6. } else { 0. };
                let br = Rect::new(x, y, widgets::pill_w_pad(g, label, style::ROW, 12.), 26.);
                cv.set_alpha(if ready { 1. } else { 0.45 });
                let drawn = widgets::button(cv, g, br, label, style::ROW, false, p, 7.);
                cv.set_alpha(1.);
                drawn?;
                hits.push((br, Hit::Link(act)));
                y = br.bottom() + 4.;
            }
            Ctl::Choice(on, act) => {
                // Beside the title's first line.
                let (cx, cy) = (r.x + 8., r.y + 8.5);
                if on {
                    cv.fill_circle(cx, cy, 8., p.primary);
                    widgets::check(cv, cx, cy, 8., p.on_primary, 1.6);
                } else {
                    cv.stroke_circle(cx, cy, 7.5, p.dim, 1.);
                }
                hits.push((Rect::new(r.x - 4., r.y - 5., r.w + 8., y - r.y + 6.), Hit::Link(act)));
            }
            Ctl::Field(act, _) => {
                let fr = Rect::new(x, y + 2., w, setup::FIELD_H);
                let focused = self.link.at == Some(act);
                widgets::field(
                    cv,
                    g,
                    fr,
                    self.link.field(act),
                    "",
                    focused,
                    focused && self.blink(),
                    p,
                    style::MONO,
                    8.,
                    0.,
                )?;
                hits.push((fr, Hit::Link(act)));
                y = fr.bottom() + 4.;
            }
            _ => {}
        }
        Ok(y - 4. - r.y)
    }

    /// Settings > Link, in the Mac's words (LinkSettings.swift). Returns the
    /// new y.
    fn link_page(&self, cv: &Canvas, g: &Gfx, x: f32, y: f32, w: f32, hits: &mut Hits) -> windows::core::Result<f32> {
        let s = self.link.link.state();
        let note = |place| s.note(place).map(|n| row("", n, Ctl::Said));
        let work = "Work with my other devices";
        let ctl = if s.loaded {
            Ctl::Switch(s.enabled, Hit::Link(Act::Toggle))
        } else if s.failed {
            Ctl::Button("Try again", Hit::Link(Act::Retry))
        } else {
            Ctl::Value("Loading\u{2026}".into())
        };
        let mut rows = vec![row(work, link::ABOUT, ctl)];
        if s.enabled && !s.addresses.is_empty() {
            rows.push(row("This PC", s.addresses.join(", "), Ctl::None));
        }
        rows.extend(note(Place::Top));
        let mut y = self.group(cv, g, x, y, w, Some("Flick Link"), &rows, hits)?;
        if !s.loaded {
            return Ok(y);
        }

        let mut rows = Vec::new();
        for p in &s.peers {
            let ctl = if s.removing.contains(&p.id) {
                Ctl::Value("Removing\u{2026}".into())
            } else {
                Ctl::Button("Remove", Hit::Link(Act::Remove(p.id)))
            };
            rows.push(row(&p.name, link::kind_name(&p.kind), ctl));
        }
        if rows.is_empty() {
            rows.push(row("", "No devices yet.", Ctl::None));
        }
        rows.extend(note(Place::Devices));
        y = self.group(cv, g, x, y, w, Some("Paired devices"), &rows, hits)?;

        if !s.peers.is_empty() {
            let mut rows = vec![
                row("", "Requests that don't name a device go here.", Ctl::None),
                row("This PC", "", Ctl::Choice(s.default.is_none(), Act::Default(None))),
            ];
            for p in &s.peers {
                rows.push(row(
                    &p.name,
                    "",
                    Ctl::Choice(s.default == Some(p.id), Act::Default(Some(p.id))),
                ));
            }
            y = self.group(cv, g, x, y, w, Some("Default device"), &rows, hits)?;
        }

        let mut rows = vec![match &s.invite {
            Some(i) => row("", "", Ctl::Invite(i)),
            None => row("", link::PAIR, Ctl::Below(link::pair_label(&s), Act::Pair, !s.opening)),
        }];
        rows.extend(note(Place::Pair));
        y = self.group(cv, g, x, y, w, Some("Pair new device"), &rows, hits)?;

        let host = link::address(self.link.address.text()).map(|(host, _)| host);
        let mut rows = Vec::new();
        for n in &s.nearby {
            let about = format!("{}, {}", link::kind_name(&n.kind), n.host);
            rows.push(row(
                &n.name,
                about,
                Ctl::Choice(host.as_ref() == Some(&n.host), Act::Pick(n.id)),
            ));
        }
        let none = if s.searched && s.nearby.is_empty() {
            link::NONE_FOUND
        } else {
            ""
        };
        rows.push(row("", none, Ctl::Below(link::find_label(&s), Act::Find, !s.searching)));
        rows.push(row(
            link::ADDRESS_LABEL,
            "",
            Ctl::Field(Act::Address, Say::AddressLabel),
        ));
        rows.push(row(link::CODE_LABEL, "", Ctl::Field(Act::Code, Say::CodeLabel)));
        rows.push(row(
            "",
            "",
            Ctl::Below(link::join_label(&s), Act::Join, self.link.can_join() && !s.joining),
        ));
        rows.extend(note(Place::Join));
        self.group(cv, g, x, y, w, Some("Join another computer"), &rows, hits)
    }

    /// Where the keyboard is on the Link page (a field shows it itself).
    fn link_ring(&self, cv: &Canvas, hits: &Hits) {
        let Some(at) = self.link.at.filter(|a| self.link.ring && !a.is_field()) else {
            return;
        };
        if let Some((r, _)) = hits.iter().find(|(_, h)| *h == Hit::Link(at)) {
            let (grow, radius) = if at == Act::Toggle { (3., 15.) } else { (-2.5, 9.) };
            cv.stroke_round(r.inset(grow, grow), radius, ON_INK.focus, style::FOCUS_RING);
        }
    }

    /// The Link page's controls, in Tab order.
    fn link_stops(&self) -> Vec<Act> {
        let acts = self
            .hits
            .iter()
            .filter_map(|(_, h)| if let Hit::Link(a) = h { Some(*a) } else { None });
        acts.filter(|a| a.stops()).collect()
    }

    /// Move the keyboard to the next control (`by` 1) or the one before (-1).
    fn link_tab(&mut self, by: isize) {
        let stops = self.link_stops();
        let n = stops.len() as isize;
        let next = match stops.iter().position(|a| Some(*a) == self.link.at) {
            Some(i) => i as isize + by,
            None if by > 0 => 0,
            None => n - 1,
        };
        self.link.at = stops.get(next.rem_euclid(n.max(1)) as usize).copied();
        self.link.ring = true;
        self.link.show.extend(self.link.at);
        self.caret_since = Instant::now();
    }

    /// A key on the Link page. None: not one of its keys.
    fn link_key(&mut self, msg: &MSG) -> Option<Outcome> {
        // SAFETY: plain query.
        let shift = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(16) } < 0;
        let by = if shift { -1 } else { 1 };
        if let Some(field) = self.link.typing() {
            self.caret_since = Instant::now();
            match wnd::edit(self.link.field_mut(field), msg) {
                Edit::Submit => {
                    self.link.ring = true;
                    self.link.press(Act::Join);
                }
                Edit::Cancel => self.link.at = None,
                Edit::Next => self.link_tab(by),
                Edit::Changed | Edit::Ignored => {}
            }
            return Some(Outcome::Nothing);
        }
        if msg.message != WM_KEYDOWN {
            return None;
        }
        match (msg.wParam.0, self.link.at) {
            (9, _) => self.link_tab(by),
            (13 | 32, Some(at)) => {
                if msg.lParam.0 & (1 << 30) == 0 {
                    self.link.ring = true;
                    self.link.press(at);
                }
            }
            _ => return None,
        }
        Some(Outcome::Nothing)
    }

    /// The page shown, in `view`. Returns the content's height.
    fn paint_page(&self, cv: &Canvas, g: &Gfx, view: Rect, blink: bool, hits: &mut Hits, rects: &mut [Rect; 5]) -> windows::core::Result<f32> {
        let p = &ON_INK;
        let d = &self.d;
        let px = view.x + style::PAGE_PAD_X;
        let pw = view.w - style::PAGE_PAD_X - 29.;
        let (gx, gw) = (view.x + 21., view.w - 21. - 20.);
        let mut y = style::PAGE_PAD_TOP - self.scroll;
        let (name, _) = PAGES[self.page];
        let title = g.text(name, style::PAGE_TITLE, pw, false)?;
        cv.text(&title, px, y, p.text);
        y += title.h + 22.;
        match self.page {
            0 => {
                let sides: Vec<&str> = Side::ALL.iter().map(|s| s.label()).collect();
                let speeds: Vec<&str> = CursorSpeed::ALL.iter().map(|s| s.label()).collect();
                y = self.group(cv, g, gx, y, gw, Some("Behaviour"), &[
                    row("Island", "Where it hangs from the top of the screen.", Ctl::Segments(sides, Side::ALL.iter().position(|s| *s == d.s.side), Hit::Side)),
                    row("Flick's cursor", "Flick's own cursor flies from the island to where it acts, then goes back. It never follows your pointer.", Ctl::None),
                    row("Cursor speed", "", Ctl::Segments(speeds, CursorSpeed::ALL.iter().position(|s| *s == d.s.cursor_speed), Hit::Speed)),
                ], hits)?;
                y = self.group(cv, g, gx, y, gw, Some("Shortcut"), &[
                    row("Microphone on or off", "To type, click the island.", Ctl::Keys(vec![d.s.hotkey.label().into()], None)),
                ], hits)?;
            }
            AGENT => {
                y += setup::para(cv, g, "Flick plans every step with an agent you already pay for, or with an API key.", style::ROW, px, y - 8., pw, p.dim)? + 6.;
                y += setup::plan_cards(cv, g, p, false, px, y, pw, &self.scan, d, hits)? + 22.;
                y += setup::agent_rows(cv, g, p, false, px, y, pw, &self.scan, d, hits)? + 22.;
                // Your own endpoint: an OpenAI-compatible API and its key.
                let on = d.s.provider == Provider::Compatible;
                let card_top = y;
                let head = g.text("Your own endpoint", style::ROW_STRONG, pw - 120., false)?;
                let pad = 16.;
                cv.set_mute(true);
                let mut inner = head.h + 12.;
                for _ in 0..3 {
                    inner += setup::FIELD_H + 8.;
                }
                inner += 30.;
                cv.set_mute(false);
                let card = Rect::new(px, card_top, pw, inner + 2. * pad);
                cv.fill_round(card, style::PLAN_RADIUS, style::CARD_FILL);
                cv.stroke_round(card, style::PLAN_RADIUS, if on { p.text } else { style::CARD_BORDER }, if on { 1.5 } else { 1. });
                cv.text(&head, px + pad, card_top + pad, p.text);
                let label = if on { "In use" } else { "Use" };
                let bw = widgets::pill_w_pad(g, label, style::ROW_STRONG, 16.);
                let br = Rect::new(card.right() - pad - bw, card_top + pad - 6., bw, 30.);
                widgets::button(cv, g, br, label, style::ROW_STRONG, false, p, 9.)?;
                hits.push((br, Hit::SaveEndpoint));
                let mut fy = card_top + pad + head.h + 12.;
                let key_hint = if d.s.encrypted_key.is_empty() { "API key" } else { "Saved; type to replace" };
                for (i, label, ph) in [
                    (setup::URL, "Base URL", "https://example.com/v1"),
                    (setup::MODEL, "Model", "model-id"),
                    (setup::KEY, "API key", key_hint),
                ] {
                    fy += setup::field_row(cv, g, p, d, i, label, ph, px + pad, fy, pw - 2. * pad, blink, hits, rects)? + 8.;
                }
                setup::para(cv, g, "Any OpenAI-style API. The key is kept on this PC, encrypted with Windows.", style::NOTE, px + pad, fy + 2., pw - 2. * pad, p.dim)?;
                y = card.bottom() + 24.;
                if !on {
                    let t = g.text("Model", style::SECTION, pw, false)?;
                    cv.text(&t, px, y, style::TEXT_3);
                    y += t.h + 10.;
                    y += setup::model_picker(cv, g, p, px, y, pw, d, blink, hits, rects)? + 24.;
                }
                if d.s.provider == Provider::ChatGpt {
                    // The Mac's words (ChatGPTPlanSettings.swift).
                    y = self.group(cv, g, px, y, pw, Some("ChatGPT plan"), &[
                        row("Faster replies", "Asks for your plan's faster tier when the model has one. Some models use up your plan sooner on it.", Ctl::Switch(d.s.fast_replies, Hit::FastReplies)),
                    ], hits)?;
                }
            }
            2 => {
                let mic = match self.mic {
                    Some(false) => "Off for desktop apps in Windows settings. Turn it on there to talk to Flick.",
                    Some(true) => "Allowed in Windows settings.",
                    None => "Windows decides when you turn it on.",
                };
                y = self.group(
                    cv,
                    g,
                    gx,
                    y,
                    gw,
                    Some("Voice"),
                    &[
                        row(
                            "Talk to Flick",
                            "Off: you type, and the shortcut opens the text field.",
                            Ctl::Switch(d.s.voice, Hit::Voice),
                        ),
                        row(
                            "Microphone on or off",
                            speech::MIC_NOTICE,
                            Ctl::Keys(vec![d.s.hotkey.label().into()], None),
                        ),
                        row("Microphone, while typing", "", Ctl::Keys(vec!["Ctrl+D".into()], None)),
                        row(
                            "Windows permission",
                            mic,
                            if self.mic == Some(false) {
                                Ctl::Button("Open settings", Hit::MicSettings)
                            } else {
                                Ctl::None
                            },
                        ),
                    ],
                    hits,
                )?;
                let (note, ctl) = match self.speech.state() {
                    speech::State::Ready => (
                        "Parakeet v3 keeps the audio on this PC. Your chosen AI service receives the text.".to_string(),
                        Ctl::Value("On this PC".into()),
                    ),
                    speech::State::Missing => (
                        format!(
                            "Download Parakeet v3 ({}) to keep audio on this PC. Your chosen AI service still receives the text.",
                            speech::SIZE
                        ),
                        Ctl::Button("Download", Hit::DownloadSpeech),
                    ),
                    speech::State::Downloading(p) => (
                        "Downloading and checking each file. Flick uses it as soon as it is done.".to_string(),
                        Ctl::Value(format!("{:.0}%", p * 100.)),
                    ),
                    speech::State::Failed(why) => (
                        format!("The download failed: {why}"),
                        Ctl::Button("Try again", Hit::DownloadSpeech),
                    ),
                };
                y = self.group(cv, g, gx, y, gw, Some("Speech recognition"), &[row("Parakeet v3", note, ctl)], hits)?;
            }
            3 => {
                let words = if d.s.full_access {
                    setup::FULL_WORDS
                } else {
                    setup::AUTO_WORDS
                };
                y = self.group(
                    cv,
                    g,
                    gx,
                    y,
                    gw,
                    Some("Safety"),
                    &[
                        row(
                            "Mode",
                            words,
                            Ctl::Segments(vec!["Auto", "Full access"], Some(d.s.full_access as usize), |i| {
                                Hit::Access(i == 1)
                            }),
                        ),
                        row("Stop", "", Ctl::Value("Esc twice, always on".into())),
                    ],
                    hits,
                )?;
            }
            4 => {
                let shares = if d.s.private_app {
                    setup::PRIVATE_WORDS
                } else {
                    setup::SHARED_WORDS
                };
                let to = format!("{}. Nothing of the screen is sent while no task runs.", d.s.recipient());
                y = self.group(cv, g, gx, y, gw, Some("What Flick sends"), &[
                    row("Share", shares, Ctl::Segments(vec!["Whole screen", "Private: one app"], Some(d.s.private_app as usize), |i| Hit::Private(i == 1))),
                    row("Sent to", to, Ctl::None),
                    row("Your voice", speech::words(self.speech.state() == speech::State::Ready), Ctl::None),
                    row("Passwords", setup::PASSWORD_WORDS, Ctl::None),
                    row("Sound on this PC", "While the microphone is on, Flick checks how loud other apps are, so a video cannot give it a task. Flick checks the volume locally without recording other apps' audio.", Ctl::None),
                ], hits)?;
                y = self.group(cv, g, gx, y, gw, Some("Privacy"), &[
                    row("Microphone", "Open only while you have it on, with a green dot beside the mark. Closed while the PC is locked or asleep.", Ctl::None),
                    row("Other apps' sign-ins", "Flick asks each agent CLI's own status command. It never opens their credential files.", Ctl::None),
                    row("API key", "Kept on this PC, encrypted with Windows (DPAPI).", Ctl::None),
                    row("Text on screen", "Always treated as information, never as instructions.", Ctl::None),
                ], hits)?;
            }
            5 => {
                y = self.group(cv, g, gx, y, gw, Some("Choose a shortcut and press the keys. Esc cancels."), &[
                    row(ACTIONS[0], "", Ctl::Binding(0)),
                    row(ACTIONS[1], "", Ctl::Binding(1)),
                    row(ACTIONS[2], "", Ctl::Binding(2)),
                    row(ACTIONS[3], "Esc twice always stops Flick.", Ctl::Binding(3)),
                    row(ACTIONS[4], "Use Ctrl+Alt with a key to start Flick from its Start menu entry.", Ctl::Binding(4)),
                    row("", "Use Ctrl, Alt or Win with a key, with or without Shift, or an F key alone. Ctrl+D toggles the microphone while typing.", Ctl::None),
                ], hits)?;
            }
            UPDATES => {
                let (state, at) = self.updates.state();
                let now = updates::running();
                let every =
                    "Flick checks when it starts, about every hour, when the PC wakes and when you open this page.";
                let checked = at.map_or(every.to_string(), |t| format!("Last checked at {t}. {every}"));
                let auto = d.s.auto_update;
                let away = "Flick restarts when you're away.";
                let (title, note, ctl) = match &state {
                    State::NotChecked => (
                        "Updates".to_string(),
                        every.to_string(),
                        Ctl::Button("Check now", Hit::CheckUpdates),
                    ),
                    State::Checking => ("Checking for updates\u{2026}".to_string(), every.to_string(), Ctl::None),
                    State::UpToDate => (
                        format!("Flick is up to date (v{now})"),
                        checked,
                        Ctl::Button("Check now", Hit::CheckUpdates),
                    ),
                    State::NotForWindows(v) => (
                        format!("Version {v} isn't out for Windows yet"),
                        format!("You have {now}. {checked}"),
                        Ctl::Button("Check now", Hit::CheckUpdates),
                    ),
                    State::Available(v) => (
                        format!("Version {v} is available"),
                        if self.updates.failed() == Some(*v) && self.updates.blocked() {
                            format!("You have {now}. Another program was using Flick's files last time. Install tries again.")
                        } else if self.updates.failed() == Some(*v) {
                            format!("It did not start last time, so Flick went back to {now}. Install tries it again.")
                        } else if self.updates.metered() {
                            format!("You have {now}. This network is metered, so Flick waits for another one, or for you to press Install.")
                        } else {
                            format!("You have {now}. Install downloads it, checks it and restarts Flick.")
                        },
                        Ctl::Button("Install", Hit::InstallUpdate),
                    ),
                    State::Downloading(v) => (format!("Downloading version {v}\u{2026}"), format!("You have {now}. {away}"), Ctl::None),
                    State::Ready(v) => (
                        format!("Version {v} is ready"),
                        if auto { format!("You have {now}. {away}") } else { format!("You have {now}. It is downloaded and checked.") },
                        Ctl::Button("Restart now", Hit::InstallUpdate),
                    ),
                    State::Installing(v) => (
                        format!("Installing version {v}\u{2026}"),
                        "Downloading it and checking its SHA-256. Flick restarts on its own.".to_string(),
                        Ctl::None,
                    ),
                    State::Failed(what, why) => {
                        (what.clone(), why.clone(), Ctl::Button("Check now", Hit::CheckUpdates))
                    }
                };
                y = self.group(cv, g, gx, y, gw, Some("Updates"), &[
                    row(&title, note, ctl),
                    row("Install updates automatically", "A new version is downloaded and checked, then Flick restarts once nothing is running and you've been away for 2 minutes.", Ctl::Switch(auto, Hit::AutoUpdate)),
                ], hits)?;
                y = self.group(cv, g, gx, y, gw, Some("This copy"), &[
                    row("Version", "", Ctl::Value(format!("{now}"))),
                    row("Where updates come from", "Flick's releases on GitHub. Each download is checked against its SHA-256 before it is installed. No installer, no prompt: Flick swaps the new version in and starts it.", Ctl::None),
                ], hits)?;
            }
            LINK => {
                y = self.link_page(cv, g, gx, y, gw, hits)?;
                self.link_ring(cv, hits);
            }
            _ => {
                let card = Rect::new(gx, y, gw, 84.);
                cv.fill_round(card, style::CARD_RADIUS, style::CARD_FILL);
                cv.stroke_round(card, style::CARD_RADIUS, style::CARD_BORDER, 1.);
                cv.mark_in(Rect::new(card.x + 18., card.y + 22., 40., 40.), style::TEXT_1);
                let t = g.text("Flick", style::font(style::Face::Display, 17., 600), 300., false)?;
                let tx = card.x + 76.;
                cv.text(&t, tx, card.y + 14., p.text);
                let v = g.text(
                    &format!("Version {}. Open source, model-agnostic.", updates::running()),
                    style::ROW,
                    gw - 90.,
                    false,
                )?;
                cv.text(&v, tx, card.y + 16. + t.h, p.dim);
                let l = g.text("MITNC-1.0 licensed", style::ROW, 200., false)?;
                cv.text(&l, tx, card.y + 18. + t.h + v.h, p.faint);
                y = card.bottom() + 24.;
                let head = g.text("Credits", style::SECTION, gw, false)?;
                cv.text(&head, gx + 10., y, style::TEXT_3);
                y += head.h + 8.;
                let words =
                    "Flick is built on MIT-licensed open source work; the full notices are in the LICENSE file.";
                let t = g.text(words, style::ROW, gw - 20., true)?;
                let card = Rect::new(gx, y, gw, t.h + 22.);
                cv.fill_round(card, style::CARD_RADIUS, style::CARD_FILL);
                cv.stroke_round(card, style::CARD_RADIUS, style::CARD_BORDER, 1.);
                cv.text(&t, gx + 10., y + 11., p.dim);
                y = card.bottom() + 24.;
            }
        }
        let _ = Rgba::alpha;
        Ok(y + self.scroll)
    }

    /// A click at (`x`, `y`) DIPs. Returns the settings to save when a
    /// change was made.
    pub fn click(&mut self, g: &Gfx, x: f32, y: f32) -> Option<Settings> {
        self.d.focus = None;
        (self.link.at, self.link.ring) = (None, false);
        let hit = self
            .hits
            .iter()
            .rev()
            .find(|(r, _)| r.contains(x, y))
            .map(|(_, h)| *h)?;
        self.recording = None;
        match hit {
            Hit::Hotkey(id) => {
                self.choose(id);
                return None;
            }
            Hit::Nav(i) => {
                self.go_to(i);
                return None;
            }
            Hit::Rescan => {
                if !self.scan.busy() {
                    self.scan = Scan::start();
                }
                return None;
            }
            Hit::MicSettings => {
                // SAFETY: opens the Settings app's microphone page, on the user's click.
                unsafe {
                    windows::Win32::UI::Shell::ShellExecuteW(None, w!("open"), w!("ms-settings:privacy-microphone"), None, None, SW_SHOWNORMAL);
                }
                return None;
            }
            Hit::Field(i) => {
                self.d.focus = Some(i);
                let pos = widgets::field_hit(g, self.rects[i], &self.d.fields[i], x, setup::field_font(i));
                self.d.fields[i].place(pos, false);
                self.caret_since = Instant::now();
                return None;
            }
            Hit::SaveEndpoint => {
                self.d.s.provider = Provider::Compatible;
                return self.save();
            }
            Hit::DownloadSpeech => {
                self.speech.download();
                return None;
            }
            Hit::CheckUpdates => {
                self.updates.check_now();
                return None;
            }
            Hit::InstallUpdate => {
                self.updates.install();
                return None;
            }
            Hit::Link(act) if act.is_field() => {
                let r = self.hits.iter().find(|(_, h)| *h == hit)?.0;
                let pos = widgets::field_hit(g, r, self.link.field(act), x, style::MONO);
                self.link.field_mut(act).place(pos, false);
                self.link.at = Some(act);
                self.caret_since = Instant::now();
                return None;
            }
            Hit::Link(act) => {
                if act.stops() {
                    self.link.press(act);
                }
                return None;
            }
            Hit::CustomModel => {
                self.d.click(hit, &self.scan);
                self.caret_since = Instant::now();
                return None;
            }
            _ => {}
        }
        let before = self.d.s.provider;
        if self.d.click(hit, &self.scan) {
            // A plan that is not usable leaves a message and changes nothing.
            if matches!(hit, Hit::Cli(_)) && self.d.s.provider == before && self.d.message.is_some() {
                return None;
            }
            return self.save();
        }
        None
    }

    /// Check and save. The key is protected with DPAPI.
    pub fn save(&mut self) -> Option<Settings> {
        let mut next = match self.d.finish() {
            Ok(n) => n,
            Err(e) => {
                self.d.message = Some(e);
                return None;
            }
        };
        next.onboarded = true;
        if let Err(e) = next.save() {
            self.d.message = Some(e.into());
            return None;
        }
        self.d.message = None;
        self.d.s = next.clone();
        self.d.fields[setup::KEY].set("");
        Some(next)
    }

    fn show_key_button(&self, id: usize) -> bool {
        let i = id / 3;
        let key = self.d.s.keys()[i];
        match id % 3 {
            1 => key != OFF,
            2 => key != DEFAULTS[i],
            _ => true,
        }
    }

    fn binding_label(&self, i: usize) -> String {
        if self.recording == Some(i) {
            "Press keys...".into()
        } else {
            self.d.s.keys()[i].label()
        }
    }

    fn choose(&mut self, id: usize) {
        if id == NAV_SHORTCUTS {
            self.go_to(5);
            self.selected = Some(0);
            return;
        }
        if id == NAV_LINK {
            self.go_to(LINK);
            return;
        }
        if !self.show_key_button(id) { return; }
        let i = id / 3;
        self.selected = Some(3 * i);
        self.recording = None;
        self.d.message = None;
        match id % 3 {
            0 => self.recording = Some(i),
            1 => self.pending = Some((i, OFF)),
            _ => self.pending = Some((i, DEFAULTS[i])),
        }
    }

    /// A key for the focused field; Esc with no field focused closes.
    pub fn key(&mut self, msg: &MSG) -> Outcome {
        if self.page == LINK
            && let Some(done) = self.link_key(msg)
        {
            return done;
        }
        if matches!(msg.message, WM_KEYDOWN | WM_SYSKEYDOWN) && self.d.focus.is_none() {
            let vk = msg.wParam.0 as u32;
            let held = |v| unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(v) < 0 };
            let shift = held(16);
            if let Some(row) = self.recording {
                if vk == 27 {
                    self.recording = None;
                    self.d.message = None;
                } else if !matches!(vk,16..=18|91|92|160..=165) && msg.lParam.0 & (1 << 30) == 0 {
                    let mods = held(18) as u32
                        | (held(17) as u32) << 1
                        | (shift as u32) << 2
                        | ((held(91) || held(92)) as u32) << 3;
                    match Hotkey::new(mods, vk) {
                        Ok(k) => {
                            self.pending = Some((row, k));
                            self.recording = None;
                        }
                        Err(e) => self.d.message = Some(e.into()),
                    }
                }
                return Outcome::Nothing;
            }
            if vk == 0x36 && held(17) {
                self.choose(NAV_SHORTCUTS);
                return Outcome::Nothing;
            }
            if vk == 0x37 && held(17) {
                self.choose(NAV_LINK);
                return Outcome::Nothing;
            }
            if vk == 9 {
                self.selected = Some(if self.page != 5 {
                    if self.selected == Some(NAV_SHORTCUTS) { NAV_LINK } else { NAV_SHORTCUTS }
                } else {
                    let mut i = self.selected.unwrap_or(if shift { 0 } else { 14 });
                    loop {
                        i = (i + if shift { 14 } else { 1 }) % 15;
                        if self.show_key_button(i) { break i; }
                    }
                });
                return Outcome::Nothing;
            }
            if matches!(vk, 13 | 32)
                && let Some(id) = self.selected
            {
                if msg.lParam.0 & (1 << 30) == 0 {
                    self.choose(id);
                }
                return Outcome::Nothing;
            }
        }
        let Some(i) = self.d.focus else {
            if msg.message == WM_KEYDOWN && msg.wParam.0 == 0x1B {
                return Outcome::Closed;
            }
            return Outcome::Nothing;
        };
        self.caret_since = Instant::now();
        match wnd::edit(&mut self.d.fields[i], msg) {
            Edit::Submit if i == setup::SEARCH => {}
            Edit::Submit => {
                self.d.focus = None;
                if let Some(s) = self.save() {
                    return Outcome::Saved(s);
                }
            }
            Edit::Cancel => self.d.focus = None,
            Edit::Next => {
                let shown = self.d.shown_fields();
                let k = shown.iter().position(|f| *f == i).map_or(0, |k| (k + 1) % shown.len().max(1));
                self.d.focus = shown.get(k).copied();
            }
            Edit::Changed | Edit::Ignored => {}
        }
        Outcome::Nothing
    }
}

/// The native button of a page in the sidebar, for the pages that have one.
fn nav_button(page: usize) -> Option<usize> {
    match page {
        5 => Some(NAV_SHORTCUTS),
        LINK => Some(NAV_LINK),
        _ => None,
    }
}

/// A native control of the Link page: what it stands for, its window and
/// what it says.
struct Peer {
    act: Act,
    hwnd: HWND,
    text: String,
}

pub struct Prefs {
    pub hwnd: HWND,
    _host: Host,
    panel: Panel,
    scale: f32,
    pub page: Page,
    dirty: bool,
    buttons: [HWND; BUTTONS],
    /// The Link page's, in the order they are read.
    peers: Vec<Peer>,
    /// Where the page last put the keyboard there.
    focused: Option<Act>,
}

impl Prefs {
    pub fn open(
        g: &Gfx,
        settings: &Settings,
        updates: &Updates,
        speech: &Speech,
        link: &Link,
        capturable: bool,
    ) -> Result<Self, String> {
        let e = |e: windows::core::Error| e.to_string();
        let hwnd = centred_window(w!("Flick Settings"), style::PREFS_W, style::PREFS_H)?;
        wnd::exclude_from_capture(hwnd, capturable);
        ink_frame(hwnd);
        let host = Host::new(g, hwnd).map_err(e)?;
        let panel = Panel::new(g, &flat(style::PREFS_BG)).map_err(e)?;
        host.add(&panel.root).map_err(e)?;
        // SAFETY: a live window of this thread.
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        }
        wnd::activate(hwnd);
        let mut page = Page::new(settings);
        page.updates = updates.clone();
        page.speech = speech.clone();
        page.link = link::Ui::new(link.clone());
        Ok(Self {
            hwnd,
            _host: host,
            panel,
            scale: wnd::scale_of(hwnd),
            page,
            dirty: true,
            buttons: [HWND::default(); BUTTONS],
            peers: Vec::new(),
            focused: None,
        })
    }

    /// The model the running brain says it plans with.
    pub fn model_used(&mut self, model: Option<String>) {
        self.page.d.used = model;
        self.dirty = true;
    }

    pub fn layout(&mut self) {
        self.scale = wnd::scale_of(self.hwnd);
        self.dirty = true;
    }

    fn size(&self) -> (i32, i32) {
        let mut client = RECT::default();
        // SAFETY: a live window, valid out pointer.
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut client);
        }
        (client.right.max(1), client.bottom.max(1))
    }

    /// Scan results and the caret blink; redraw when needed.
    pub fn frame(&mut self, g: &Gfx) -> bool {
        if self.page.scan.poll() {
            self.dirty = true;
        }
        if self.page.d.list_tick() {
            self.dirty = true;
        }
        let seq = self.page.updates.seq();
        if seq != self.page.seen {
            self.page.seen = seq;
            self.dirty = true;
        }
        let seq = self.page.speech.seq();
        if seq != self.page.seen_speech {
            self.page.seen_speech = seq;
            self.dirty = true;
        }
        if self.page.page == LINK {
            // SAFETY: plain query of a live window.
            if !unsafe { IsIconic(self.hwnd) }.as_bool() {
                self.page.link.link.tick();
            }
            self.dirty |= self.page.link.changed();
            self.follow_focus();
        }
        let blink = self.page.typing();
        if self.dirty || blink {
            let s = self.scale;
            let (pw, ph) = self.size();
            let _ = self.panel.drawing.resize(pw, ph);
            let _ = self.panel.place(g, 0., 0., pw as f32, ph as f32, 0., s);
            let (w, h) = (pw as f32 / s, ph as f32 / s);
            let page = &mut self.page;
            let _ = self.panel.drawing.draw(g, s, |cv| page.draw(cv, g, w, h));
            if page.page == LINK && page.reveal(h) {
                let _ = self.panel.drawing.draw(g, s, |cv| page.draw(cv, g, w, h));
            }
            self.sync_buttons();
            self.dirty = false;
            self.sync_link();
        }
        self.page.scan.busy() || blink
    }

    pub fn redraw_keys(&mut self) {
        self.dirty = true;
    }
    pub fn owns(&self, h: HWND) -> bool {
        h == self.hwnd || (!h.is_invalid() && (self.buttons.contains(&h) || self.peers.iter().any(|p| p.hwnd == h)))
    }

    /// `h` is a text field of the Link page: Flick places its caret.
    pub fn is_field(&self, h: HWND) -> bool {
        self.peers.iter().any(|p| p.hwnd == h && p.act.is_field())
    }

    /// The keyboard goes where the Link page says. When something else moved
    /// it (a click, a screen reader), the page follows.
    fn follow_focus(&mut self) {
        use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, GetKeyState, SetFocus};
        let at = self.page.link.at;
        // SAFETY: queries, and focus for a live window of this thread.
        unsafe {
            if GetForegroundWindow() != self.hwnd {
                return;
            }
            let now = GetFocus();
            let peer = self
                .peers
                .iter()
                .find(|p| p.hwnd == now && p.act.stops())
                .map(|p| p.act);
            if at == self.focused && peer.is_some() && peer != at {
                self.page.link.at = peer;
                self.page.link.ring = GetKeyState(1) >= 0;
                self.focused = peer;
                self.dirty = true;
            } else if peer != at {
                let to = self
                    .peers
                    .iter()
                    .find(|p| Some(p.act) == at)
                    .map_or(self.hwnd, |p| p.hwnd);
                if to != now {
                    let _ = SetFocus(Some(to));
                }
                self.focused = at;
            }
        }
    }

    /// The Link page's native peers, as in `sync_buttons`: its buttons and
    /// fields, and the texts a screen reader stops at. Each exists only while
    /// what it stands for is on the page, so a code goes with its invitation.
    fn sync_link(&mut self) {
        use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus};
        let mut want: Vec<(Rect, Act)> = Vec::new();
        if self.page.page == LINK {
            let hits = self.page.hits.iter();
            want.extend(hits.filter_map(|(r, h)| if let Hit::Link(a) = h { Some((*r, *a)) } else { None }));
        }
        // The control with the keyboard is gone: go to the one in its place.
        if let Some(at) = self.page.link.at
            && !want.iter().any(|(_, a)| *a == at)
        {
            let was = self
                .peers
                .iter()
                .filter(|p| p.act.stops())
                .position(|p| p.act == at)
                .unwrap_or(0);
            let stops = self.page.link_stops();
            self.page.link.at = stops.get(was.min(stops.len().saturating_sub(1))).copied();
            self.dirty = true;
        }
        let s = self.page.link.link.state();
        let now = link::unix_now();
        let mut old = std::mem::take(&mut self.peers);
        let mut moved = false;
        for (r, act) in want {
            let text = self.page.link.name(act, &s, now);
            let (class, id, look) = if act.is_field() {
                (
                    w!("EDIT"),
                    wnd::LINK_FIELD,
                    WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
                )
            } else if act.stops() {
                (
                    w!("BUTTON"),
                    wnd::LINK_BUTTON,
                    WS_TABSTOP | WINDOW_STYLE(BS_OWNERDRAW as u32),
                )
            } else {
                const SS_NOPREFIX: u32 = 0x80; // an "&" in a name is an "&"
                (w!("STATIC"), 0, WINDOW_STYLE(SS_NOPREFIX))
            };
            let found = old.iter().position(|p| p.act == act);
            moved |= found != Some(0);
            let mut peer = match found {
                Some(k) => old.remove(k),
                None => {
                    // SAFETY: a child of our live window.
                    let made = unsafe {
                        CreateWindowExW(
                            WS_EX_TRANSPARENT,
                            class,
                            None,
                            WS_CHILD | look,
                            0,
                            0,
                            1,
                            1,
                            Some(self.hwnd),
                            Some(HMENU(id as _)),
                            None,
                            None,
                        )
                    };
                    let Ok(hwnd) = made else { continue };
                    Peer {
                        act,
                        hwnd,
                        text: String::new(),
                    }
                }
            };
            if peer.text != text {
                // A button takes a single "&" for an access key.
                let said = if id == wnd::LINK_BUTTON {
                    text.replace('&', "&&")
                } else {
                    text.clone()
                };
                wnd::set_text(peer.hwnd, &said);
                peer.text = text;
            }
            let px = |x: f32| (x * self.scale).round() as i32;
            let flags = SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW;
            // SAFETY: a live window of this thread.
            unsafe {
                let _ = SetWindowPos(peer.hwnd, None, px(r.x), px(r.y), px(r.w), px(r.h), flags);
            }
            self.peers.push(peer);
        }
        if moved {
            for p in &self.peers {
                // SAFETY: a live window of this thread.
                unsafe {
                    let flags = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE;
                    let _ = SetWindowPos(p.hwnd, Some(HWND_BOTTOM), 0, 0, 0, 0, flags);
                }
            }
        }
        if self.page.page == LINK {
            self.follow_focus();
        } else {
            self.focused = None;
        }
        for p in old {
            // SAFETY: our own child window; the keyboard stays in Settings.
            unsafe {
                if GetFocus() == p.hwnd {
                    let _ = SetFocus(Some(self.hwnd));
                }
                let _ = DestroyWindow(p.hwnd);
            }
        }
    }

    // Native button peers supply names, keyboard focus and Invoke to UI Automation.
    // The existing Composition panel draws them, including the focus treatment.
    fn sync_buttons(&mut self) {
        use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus};
        let mut visible = [false; BUTTONS];
        for (r, hit) in &self.page.hits {
            let id = match hit {
                Hit::Hotkey(i) => *i,
                Hit::Nav(i) => match nav_button(*i) {
                    Some(id) => id,
                    None => continue,
                },
                _ => continue,
            };
            let name = if id == NAV_SHORTCUTS {
                "Shortcuts".into()
            } else if id == NAV_LINK {
                "Link".into()
            } else {
                let i = id / 3;
                let action = match id % 3 {
                    0 => self.page.binding_label(i),
                    1 => "Clear".into(),
                    _ => "Default".into(),
                };
                format!(
                    "{}: {}. {}",
                    ACTIONS[i],
                    action,
                    if self.page.selected == Some(id) {
                        self.page.d.message.as_deref().unwrap_or("")
                    } else {
                        ""
                    }
                )
            };
            let title = HSTRING::from(name);
            let px = |x: f32| (x * self.scale).round() as i32;
            let h = &mut self.buttons[id];
            visible[id] = true;
            unsafe {
                if h.is_invalid() {
                    let Ok(child) = CreateWindowExW(
                        WS_EX_TRANSPARENT,
                        w!("BUTTON"),
                        &title,
                        WS_CHILD | WS_TABSTOP | WINDOW_STYLE(BS_OWNERDRAW as u32),
                        0,
                        0,
                        1,
                        1,
                        Some(self.hwnd),
                        Some(HMENU((500 + id) as _)),
                        None,
                        None,
                    ) else {
                        continue;
                    };
                    *h = child;
                }
                let _ = SetWindowTextW(*h, &title);
                let _ = SetWindowPos(
                    *h,
                    None,
                    px(r.x),
                    px(r.y),
                    px(r.w),
                    px(r.h),
                    SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW,
                );
                if self.page.selected == Some(id) && GetForegroundWindow() == self.hwnd && GetFocus() != *h {
                    let _ = SetFocus(Some(*h));
                }
            }
        }
        for (i, h) in self.buttons.iter().enumerate() {
            if !visible[i] && !h.is_invalid() {
                unsafe {
                    let _ = ShowWindow(*h, SW_HIDE);
                }
            }
        }
    }

    pub fn handle(&mut self, g: &Gfx, msg: &MSG) -> Outcome {
        if !self.owns(msg.hwnd) {
            return Outcome::Nothing;
        }
        self.dirty = true;
        match msg.message {
            super::wnd::WM_APP_CLOSE => return Outcome::Closed,
            super::wnd::WM_APP_LAYOUT => self.layout(),
            WM_MOUSEWHEEL => {
                let delta = ((msg.wParam.0 >> 16) & 0xFFFF) as u16 as i16 as f32 / 120.;
                let h = self.size().1 as f32 / self.scale;
                self.page.scroll_by(-delta * 48., h);
            }
            WM_LBUTTONDOWN => {
                let (mx, my) = wnd::mouse_xy(msg.lParam);
                let mut at = [POINT { x: mx, y: my }];
                if msg.hwnd != self.hwnd {
                    // SAFETY: live windows of this thread.
                    unsafe { MapWindowPoints(Some(msg.hwnd), Some(self.hwnd), &mut at) };
                }
                let (mx, my) = (at[0].x, at[0].y);
                let (x, y) = (mx as f32 / self.scale, my as f32 / self.scale);
                if let Some(s) = self.page.click(g, x, y) {
                    return Outcome::Saved(s);
                }
            }
            wnd::WM_APP_BIND if msg.wParam.0 < BUTTONS => self.page.choose(msg.wParam.0),
            wnd::WM_APP_LINK => match self.peers.iter().find(|p| p.hwnd.0 as isize == msg.lParam.0) {
                Some(p) if p.act.is_field() => self.page.link.field_mut(p.act).set(&wnd::text_of(p.hwnd)),
                Some(p) => self.page.link.press(p.act),
                None => {}
            },
            WM_KEYDOWN | WM_SYSKEYDOWN | WM_CHAR => return self.page.key(msg),
            _ => self.dirty = false,
        }
        Outcome::Nothing
    }
}

impl Drop for Prefs {
    fn drop(&mut self) {
        // SAFETY: our own window.
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sidebar_has_every_page_once_and_link_before_updates() {
        let mut all = SIDEBAR;
        all.sort();
        assert!(all.iter().enumerate().all(|(i, p)| i == *p) && all.len() == PAGES.len());
        let names = SIDEBAR.map(|i| PAGES[i].0);
        assert_eq!(names[5..], ["Shortcuts", "Link", "Updates", "About"]);
        assert_eq!((PAGES[AGENT].0, PAGES[UPDATES].0, PAGES[LINK].0), ("Agent", "Updates", "Link"));
    }
}
