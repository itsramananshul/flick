//! First-run setup (docs/design.md): a paper-white window with black
//! halftone dot waves rolling across it, and one white card (720 x 700,
//! radius 20) for the steps: welcome, permissions, the agent (the CLI scan)
//! and its model, what Flick sends, the mode, done. The card has the mark and
//! Flick on top, "Step n of 4" with four bars, a 28 bold title, and a footer with Back,
//! Skip and the ink primary button. After this the app is black glass.
//!
//! The waves redraw at most `HALFTONE_FPS` times a second, stop while the
//! window is minimised or hidden, and hold still when Windows animations are
//! off.

use super::{
    comp::{Host, Panel},
    detect,
    gfx::{Canvas, Gfx, Rect},
    halftone::{self, Noise},
    prefs::{Outcome, centred_window, flat},
    settings::{Provider, Settings},
    setup::{self, Draft, Hit, Hits, Scan},
    speech,
    style::{self, Rgba},
    widgets::{self, ON_WHITE},
    wnd::{self, Edit},
};
use std::time::Instant;
use windows::{
    Win32::{
        Foundation::{HWND, RECT},
        Graphics::Dwm::{DWMWINDOWATTRIBUTE, DwmSetWindowAttribute},
        System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW},
        UI::{Shell::ShellExecuteW, WindowsAndMessaging::*},
    },
    core::{HSTRING, w},
};

pub const STEPS: usize = 6;
/// What Flick sends: its own window too (`Steps::share`).
const SHARE: usize = 3;
/// The steps that count in "Step n of 4", by step.
const NAMED: [Option<&str>; STEPS] =
    [None, Some("Permissions"), Some("Agent"), Some("What Flick sends"), Some("Mode"), None];
/// How many of them.
const COUNTED: usize = 4;
/// Content inset on the card.
const PAD: f32 = 40.;
/// The header (mark, Flick, the step) and the footer heights on the card.
const HEADER_H: f32 = 60.;
const FOOTER_H: f32 = 67.;
const BUTTON_H: f32 = 37.;
const BUTTON: style::Font = style::font(style::Face::Text, 14., 600);
const QUIET: style::Font = style::font(style::Face::Text, 14., 400);
const BAND_H: f32 = 132.;
const BAND_TOP: Rgba = style::hex(0xEDEDEE, 1.);

/// Whether Windows lets desktop apps use the microphone (the user's own
/// privacy switches, read, never changed). None: not set or unreadable.
pub fn mic_allowed() -> Option<bool> {
    let read = |key: &str| -> Option<String> {
        let mut buf = [0u16; 32];
        let mut size = (buf.len() * 2) as u32;
        // SAFETY: a fixed buffer of `size` bytes for a REG_SZ value.
        let ok = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                &HSTRING::from(key),
                w!("Value"),
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr().cast()),
                Some(&mut size),
            )
        };
        ok.is_ok().then(|| String::from_utf16_lossy(&buf[..(size as usize / 2).saturating_sub(1)]))
    };
    let base = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone";
    let all = read(base);
    let desktop = read(&format!(r"{base}\NonPackaged"));
    match (all.as_deref(), desktop.as_deref()) {
        (Some("Deny"), _) | (_, Some("Deny")) => Some(false),
        (Some("Allow"), Some("Allow")) | (None, Some("Allow")) | (Some("Allow"), None) => Some(true),
        _ => None,
    }
}

/// What setup shows, without a window: the window draws it, and so do the
/// stills (`--render`).
pub struct Steps {
    pub step: usize,
    /// Only the step on what Flick sends, for someone who finished setup
    /// before the whole screen was shared.
    pub share_only: bool,
    pub d: Draft,
    pub scan: Scan,
    noise: Noise,
    born: Instant,
    pub mic: Option<bool>,
    /// The speech model is on this PC: what the text says about the voice.
    pub local_speech: bool,
    /// "Configure manually" is open on the agent step.
    pub manual: bool,
    scroll: f32,
    content_h: f32,
    view_h: f32,
    hits: Hits,
    rects: [Rect; 5],
    caret_since: Instant,
    /// Animations off in Windows: the waves hold still.
    still: bool,
}

impl Steps {
    pub fn new(settings: &Settings) -> Self {
        let mut on = windows::core::BOOL(1);
        // SAFETY: a BOOL out value for this query.
        let _ = unsafe {
            SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some((&mut on as *mut windows::core::BOOL).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0))
        };
        Self {
            step: 0,
            share_only: false,
            d: Draft::new(settings),
            scan: Scan::start(),
            noise: Noise::new(style::HALFTONE_SEED),
            born: Instant::now(),
            mic: mic_allowed(),
            local_speech: speech::installed(),
            manual: settings.provider == Provider::Compatible,
            scroll: 0.,
            content_h: 0.,
            view_h: 0.,
            hits: Vec::new(),
            rects: [Rect::default(); 5],
            caret_since: Instant::now(),
            still: !on.as_bool(),
        }
    }

    /// Just what Flick sends, to accept.
    pub fn share(settings: &Settings) -> Self {
        Self { step: SHARE, share_only: true, ..Self::new(settings) }
    }

    /// Seconds into the waves; the still frame when animations are off.
    pub fn time(&self) -> f32 {
        if self.still { style::HALFTONE_STILL_T } else { style::HALFTONE_STILL_T + self.born.elapsed().as_secs_f32() }
    }

    pub fn scroll_by(&mut self, dy: f32) {
        self.scroll = (self.scroll + dy).clamp(0., (self.content_h - self.view_h).max(0.));
    }

    /// Go to a step (stills).
    pub fn go(&mut self, step: usize) {
        self.step = step;
        self.scroll = 0.;
    }

    /// Draw everything `w` x `h` DIPs at `time` seconds of the waves.
    pub fn draw(&mut self, cv: &Canvas, g: &Gfx, w: f32, h: f32, time: f32) -> windows::core::Result<()> {
        let mut hits = Vec::new();
        let mut rects = [Rect::default(); 5];
        let blink = self.d.focus.is_some() && (self.caret_since.elapsed().as_millis() / 530) % 2 == 1;
        cv.fill_round(Rect::new(0., 0., w, h), 0., style::ONBOARD_BG);
        halftone::paint(cv, &self.noise, w, h, time);
        let (cw, ch) = (style::ONBOARD_CARD_W.min(w - 40.), style::ONBOARD_CARD_H.min(h - 2. * style::ONBOARD_CARD_TOP));
        let card = Rect::new(((w - cw) / 2.).round(), ((h - ch) / 2.).max(style::ONBOARD_CARD_TOP).round(), cw, ch);
        cv.shadows(card, style::ONBOARD_RADIUS, &style::ONBOARD_SHADOWS);
        cv.fill_round(card, style::ONBOARD_RADIUS, style::PAPER);
        cv.stroke_round(card, style::ONBOARD_RADIUS, style::ONBOARD_CARD_BORDER, 1.);
        self.header(cv, g, card)?;
        // The step, scrolled when it is taller than the space it has.
        let view = Rect::new(card.x, card.y + HEADER_H, card.w, card.h - HEADER_H - FOOTER_H);
        let mut need = Ok(0.);
        cv.clip(view, || need = self.paint(cv, g, card, view.y - self.scroll, blink, &mut hits, &mut rects));
        let need = need?;
        self.content_h = need;
        self.view_h = view.h;
        self.footer(cv, g, card, &mut hits)?;
        self.hits = hits;
        self.rects = rects;
        Ok(())
    }

    fn header(&self, cv: &Canvas, g: &Gfx, card: Rect) -> windows::core::Result<()> {
        let cy = card.y + 35.;
        cv.mark_in(Rect::new(card.x + 30., cy - 11., 20., 22.), style::INK);
        let t = g.text("Flick", style::SETUP_BRAND, 120., false)?;
        cv.text(&t, card.x + 57., cy - t.h / 2., style::ON_PAPER);
        let Some(name) = NAMED[self.step].filter(|_| !self.share_only) else { return Ok(()) };
        let n = NAMED[..=self.step].iter().filter(|s| s.is_some()).count();
        let label = g.text(&format!("Step {n} of {COUNTED} \u{00B7} {name}"), style::STEP_LABEL, 300., false)?;
        let right = card.right() - 28.;
        cv.text(&label, right - label.w, card.y + 30. - label.h / 2., style::ON_PAPER_3);
        let (bw, bh) = style::STEP_BAR;
        for i in 0..COUNTED {
            let x = right - (COUNTED - i) as f32 * bw - (COUNTED - 1 - i) as f32 * 4.;
            let c = if i < n { style::INK } else { style::PAPER_LINE };
            cv.fill_round(Rect::new(x, card.y + 44., bw, bh), bh / 2., c);
        }
        Ok(())
    }

    fn footer(&self, cv: &Canvas, g: &Gfx, card: Rect, hits: &mut Hits) -> windows::core::Result<()> {
        let p = &ON_WHITE;
        let top = card.bottom() - FOOTER_H;
        cv.line((card.x, top), (card.right(), top), style::GREY_2, 1.);
        let cy = top + FOOTER_H / 2.;
        let next = match self.step {
            0 => "Get started",
            SHARE => "I understand",
            s if s + 1 == STEPS => "Start Flick",
            _ => "Continue",
        };
        let nw = widgets::pill_w_pad(g, next, BUTTON, 20.).max(98.);
        let nr = Rect::new(card.right() - PAD - nw, cy - BUTTON_H / 2., nw, BUTTON_H);
        widgets::button(cv, g, nr, next, BUTTON, true, p, 10.)?;
        hits.push((nr, Hit::Next));
        let mut left_end = card.x + PAD;
        if self.step > 0 && !self.share_only {
            let t = g.text("Back", QUIET, 100., false)?;
            let x = card.x + PAD - 2.;
            cv.polyline(&[(x + 6., cy - 6.), (x, cy), (x + 6., cy + 6.)], style::ON_PAPER_3, 1.6);
            cv.text(&t, x + 20., cy - t.h / 2., style::ON_PAPER_3);
            hits.push((Rect::new(x - 8., cy - 16., t.w + 36., 32.), Hit::Back));
            left_end = x + 28. + t.w + 16.;
        }
        let mut status_right = nr.x - 30.;
        if self.step == 2 {
            let t = g.text("Skip", QUIET, 100., false)?;
            let x = nr.x - 38. - t.w;
            cv.text(&t, x, cy - t.h / 2., style::ON_PAPER_3);
            hits.push((Rect::new(x - 10., cy - 16., t.w + 20., 32.), Hit::Skip));
            status_right = x - 30.;
        }
        if self.step == 1 {
            let n = 2 + (self.mic != Some(false)) as usize;
            let t = g.text(&format!("{n} of 3 allowed"), QUIET, 200., false)?;
            cv.text(&t, status_right - t.w, cy - t.h / 2., style::ON_PAPER_3);
            status_right -= t.w + 20.;
        }
        if let Some(m) = &self.d.message {
            let mt = g.text(m, style::NOTE, (status_right - left_end).max(60.), true)?;
            cv.text(&mt, left_end, cy - mt.h / 2., style::ON_PAPER_2);
        }
        Ok(())
    }

    /// The title (28 bold) and subtitle (15). Returns the new y.
    #[allow(clippy::too_many_arguments)]
    fn title(&self, cv: &Canvas, g: &Gfx, x: f32, y: f32, w: f32, title: &str, sub: &str) -> windows::core::Result<f32> {
        let t = g.text(title, style::HERO, w, true)?;
        cv.text(&t, x, y, style::ON_PAPER);
        let mut y = y + t.h + 4.;
        if !sub.is_empty() {
            y += setup::para(cv, g, sub, style::SUBTITLE, x, y, w, style::ON_PAPER_2)?;
        }
        Ok(y + 22.)
    }

    /// The light grey band behind the pictures on welcome and permissions.
    fn band(cv: &Canvas, card: Rect, y: f32) -> Rect {
        let r = Rect::new(card.x, y, card.w, BAND_H);
        cv.fill_round_gradient(r, 0., BAND_TOP, style::PAPER);
        r
    }

    /// One step's content from `y`. Returns the height it needs.
    #[allow(clippy::too_many_arguments)]
    fn paint(&self, cv: &Canvas, g: &Gfx, card: Rect, y: f32, blink: bool, hits: &mut Hits, rects: &mut [Rect; 5]) -> windows::core::Result<f32> {
        let p = &ON_WHITE;
        let d = &self.d;
        let (x, w) = (card.x + PAD, card.w - 2. * PAD);
        let mut cy = y + 17.;
        match self.step {
            0 => {
                // The island and Flick's cursor, as they look on screen.
                let band = Self::band(cv, card, y);
                cv.clip(band, || {
                    let word = g.text("Ready", style::STATE, 200., false).ok();
                    let ww = word.as_ref().map_or(40., |t| t.w);
                    let iw = 26. + 15. + 10. + ww + 26.;
                    let ir = Rect::new(card.x + (card.w - iw) / 2., band.y - 12., iw, 34. + 12.);
                    cv.shadows(ir, 12., &[style::SHADOW_SMALL]);
                    cv.fill_round(ir, 12., style::BLACK);
                    let icy = band.y + 17.;
                    cv.mark_in(Rect::new(ir.x + 26., icy - 7.5, 15., 15.), style::TEXT_1);
                    if let Some(t) = &word {
                        cv.text(t, ir.x + 26. + 15. + 10., icy - t.h / 2., style::TEXT_2);
                    }
                    let (tx, ty) = (card.x + card.w / 2. + 96., band.y + 84.);
                    cv.stroke_circle(tx, ty, 13., style::BLUE.alpha(0.55), 1.2);
                    cv.cursor(tx, ty, style::CURSOR_BOX);
                });
                cy = band.bottom() + 14.;
                cy = self.title(cv, g, x, cy, w, "Meet Flick", "Ask out loud and Flick does it on your screen, with its own cursor.")?;
                let key = d.s.hotkey.label();
                let rows: [(&str, Vec<&str>); 3] = [
                    ("Microphone on or off. Turn it off to talk to others.", vec![&key]),
                    ("Your pointer stays yours. Move it and Flick pauses.", vec![]),
                    ("Stop everything, any time.", vec!["Esc", "Esc"]),
                ];
                for (words, keys) in rows {
                    let r = Rect::new(x, cy, w, 46.);
                    cv.fill_round(r, 12., style::PAPER_RAISED);
                    cv.stroke_round(r, 12., style::GREY_2, 1.);
                    let t = g.text(words, style::BODY_STRONG, w - 200., false)?;
                    cv.text(&t, r.x + 16., r.y + (r.h - t.h) / 2., style::ON_PAPER);
                    let mut kx = r.right() - 14.;
                    for k in keys.iter().rev() {
                        kx -= widgets::keycap_w(g, k, 24.);
                        widgets::keycap(cv, g, kx, r.y + r.h / 2., k, p, 24.)?;
                        kx -= 6.;
                    }
                    cy += r.h + 10.;
                }
            }
            1 => {
                let band = Self::band(cv, card, y);
                let mic = self.mic != Some(false);
                let tiles = [("Act", true), ("See", true), ("Hear", mic)];
                for (k, (label, ok)) in tiles.iter().enumerate() {
                    let cx = card.x + card.w / 2. + (k as f32 - 1.) * 104.;
                    let tile = Rect::new(cx - 38.5, band.y + 12., 77., 77.);
                    cv.shadows(tile, 18., &[style::Shadow { color: style::hex(0, 0.10), blur: 12., y: 4. }]);
                    cv.fill_round(tile, 18., style::PAPER);
                    perm_glyph(cv, g, k, tile, 1., style::ON_PAPER);
                    if *ok {
                        let (bx, by) = (tile.right() - 9., tile.y + 9.);
                        cv.fill_circle(bx, by, 12., style::PAPER);
                        cv.fill_circle(bx, by, 10.5, style::INK);
                        widgets::check(cv, bx, by, 9., style::PAPER, 1.8);
                    }
                    let lt = g.text(label, style::BODY_STRONG, 100., false)?;
                    let lr = Rect::new(cx - lt.w / 2. - 12., band.y + 97., lt.w + 24., 24.);
                    cv.fill_round(lr, 12., style::PAPER);
                    cv.text(&lt, lr.x + 12., lr.y + (lr.h - lt.h) / 2., style::ON_PAPER);
                }
                cy = band.bottom() + 14.;
                let (title, sub) = if mic {
                    ("All allowed", "Flick can see, hear and act. Nothing more to do here.")
                } else {
                    ("One more", "Turn on the microphone for desktop apps to talk to Flick. You can also type.")
                };
                cy = self.title(cv, g, x, cy, w, title, sub)?;
                for (k, name, ok) in [(0, "UI Automation", true), (1, "Screen capture", true), (2, "Microphone", mic)] {
                    let r = Rect::new(x, cy, w, 42.);
                    cv.fill_round(r, 12., style::PAPER_RAISED);
                    cv.stroke_round(r, 12., if ok { style::INK } else { style::PAPER_LINE }, if ok { 1.5 } else { 1. });
                    perm_glyph(cv, g, k, Rect::new(r.x + 18., r.y + 11., 20., 20.), 0.3, style::ON_PAPER_3);
                    let t = g.text(name, style::BODY_STRONG, 300., false)?;
                    cv.text(&t, r.x + 54., r.y + (r.h - t.h) / 2., style::ON_PAPER);
                    if ok {
                        let at = g.text("Allowed", style::BODY_STRONG, 100., false)?;
                        let aw = 16. + 16. + 6. + at.w + 14.;
                        let ar = Rect::new(r.right() - 7. - aw, r.y + 7., aw, 28.);
                        cv.fill_round(ar, 14., style::PAPER);
                        cv.stroke_round(ar, 14., style::INK, 1.2);
                        cv.fill_circle(ar.x + 24., ar.y + 14., 8., style::INK);
                        widgets::check(cv, ar.x + 24., ar.y + 14., 7., style::PAPER, 1.5);
                        cv.text(&at, ar.x + 38., ar.y + (ar.h - at.h) / 2., style::ON_PAPER);
                    } else {
                        let bw = widgets::pill_w_pad(g, "Open settings", style::BODY_STRONG, 14.);
                        let br = Rect::new(r.right() - 7. - bw, r.y + 7., bw, 28.);
                        widgets::button(cv, g, br, "Open settings", style::BODY_STRONG, true, p, 14.)?;
                        hits.push((br, Hit::MicSettings));
                    }
                    cy += r.h + 10.;
                }
                let note = "Windows asks nothing for Flick to see the screen and act with UI Automation. While a task runs, Flick sees your whole screen. The step called What Flick sends says what leaves this PC.";
                cy += 4. + setup::para(cv, g, note, style::NOTE, x, cy + 4., w, style::ON_PAPER_3)?;
            }
            2 => {
                cy = self.title(cv, g, x, cy, w, "Pick your agent", "It plans every step. Use an account already on this PC, or set one up.")?;
                cy -= 6.;
                cy += setup::plan_cards(cv, g, p, true, x, cy, w, &self.scan, d, hits)? + 24.;
                cy += setup::agent_rows(cv, g, p, true, x, cy, w, &self.scan, d, hits)? + 18.;
                if d.s.provider != Provider::Compatible {
                    let t = g.text("Model", style::ROW_STRONG, w, false)?;
                    cv.text(&t, x, cy, style::ON_PAPER);
                    cy += t.h + 10.;
                    cy += setup::model_picker(cv, g, p, x, cy, w, d, blink, hits, rects)? + 18.;
                }
                // Configure manually: an OpenAI-compatible endpoint.
                let t = g.text("Configure manually", QUIET, 300., false)?;
                let ty = cy;
                let (ax, ay) = (x + 6., ty + t.h / 2.);
                if self.manual {
                    cv.polyline(&[(ax - 5., ay - 3.), (ax, ay + 3.), (ax + 5., ay - 3.)], style::ON_PAPER_2, 1.6);
                } else {
                    cv.polyline(&[(ax - 3., ay - 5.), (ax + 3., ay), (ax - 3., ay + 5.)], style::ON_PAPER_2, 1.6);
                }
                cv.text(&t, x + 22., ty, style::ON_PAPER_2);
                hits.push((Rect::new(x - 6., ty - 6., t.w + 40., t.h + 12.), Hit::Manual));
                cy += t.h + 14.;
                if self.manual {
                    let on = d.s.provider == Provider::Compatible;
                    for (i, label, ph) in [
                        (setup::URL, "Base URL", "https://example.com/v1"),
                        (setup::MODEL, "Model", "model-id"),
                        (setup::KEY, "API key", if d.s.encrypted_key.is_empty() { "API key" } else { "Saved; type to replace" }),
                    ] {
                        cy += setup::field_row(cv, g, p, d, i, label, ph, x + 22., cy, w - 22., blink, hits, rects)? + 8.;
                    }
                    let label = if on { "In use" } else { "Use this endpoint" };
                    let bw = widgets::pill_w_pad(g, label, style::BODY_STRONG, 16.);
                    let br = Rect::new(x + 22. + 84., cy + 2., bw, 32.);
                    widgets::button(cv, g, br, label, style::BODY_STRONG, false, p, 10.)?;
                    hits.push((br, Hit::SaveEndpoint));
                    cy += 34. + 4.;
                    cy += setup::para(
                        cv,
                        g,
                        "Any OpenAI-style API. The key stays on this PC, encrypted with Windows.",
                        style::NOTE,
                        x + 22. + 84.,
                        cy + 4.,
                        w - 106.,
                        style::ON_PAPER_3,
                    )? + 4.;
                }
            }
            SHARE => {
                cy = self.title(cv, g, x, cy, w, "What Flick sends", "Flick has to see your screen to work on it. Read this before it starts.")?;
                let who = format!("{}, together with what you asked. Nothing of the screen is sent while no task runs.", d.s.recipient());
                let voice = speech::words(self.local_speech);
                for (head, words) in [
                    ("Your whole screen", setup::SHARED_WORDS),
                    ("Who gets it", who.as_str()),
                    ("Your voice", voice.as_str()),
                    ("Passwords", setup::PASSWORD_WORDS),
                ] {
                    let t = g.text(head, style::ROW_STRONG, w, false)?;
                    cv.text(&t, x, cy, style::ON_PAPER);
                    cy += t.h + 3.;
                    cy += setup::para(cv, g, words, style::NOTE, x, cy, w, style::ON_PAPER_2)? + 12.;
                }
                cy += 2.;
                let cards = [
                    Choice { on: !d.s.private_app, title: "Whole screen", words: setup::SCREEN_WORDS, glyph: '\u{E7F4}', hit: Hit::Private(false) },
                    Choice { on: d.s.private_app, title: "Private: one app", words: setup::PRIVATE_WORDS, glyph: '\u{E72E}', hit: Hit::Private(true) },
                ];
                cy += choices(cv, g, x, cy, w, 150., &cards, hits)? + 14.;
                cy += setup::para(cv, g, "Change it any time in Settings > Privacy.", style::NOTE, x, cy, w, style::ON_PAPER_3)?;
            }
            4 => {
                cy = self.title(cv, g, x, cy, w, "How much should Flick ask?", "Change it any time in Settings > Safety, or with the chip in the island.")?;
                let rest = |words: &'static str| words.split_once(": ").map_or(words, |(_, rest)| rest);
                let cards = [
                    Choice { on: !d.s.full_access, title: "Auto", words: rest(setup::AUTO_WORDS), glyph: '\u{EA18}', hit: Hit::Access(false) },
                    Choice { on: d.s.full_access, title: "Full access", words: rest(setup::FULL_WORDS), glyph: '\u{E785}', hit: Hit::Access(true) },
                ];
                cy += choices(cv, g, x, cy, w, 200., &cards, hits)? + 16.;
                cy += setup::para(cv, g, "Either way, Esc twice stops Flick at once.", style::NOTE, x, cy, w, style::ON_PAPER_3)?;
            }
            _ => {
                let key = d.s.hotkey.label();
                let hint = if d.s.hotkey == super::bindings::OFF {
                    "Use the tray menu to talk. Turn the microphone off before talking to others.".to_owned()
                } else {
                    format!("Press {key} to talk. Flick treats everything it hears as a request. Press {key} again before talking to others.")
                };
                cy = self.title(cv, g, x, cy, w, "You're set", &hint)?;
                let agent = detect::CLIS.iter().find(|c| c.drives == Some(d.s.provider)).map_or("Your own endpoint", |c| c.name);
                let model = if d.s.provider == Provider::Compatible {
                    d.fields[setup::MODEL].text().to_string()
                } else if d.custom {
                    d.fields[setup::CUSTOM].text().to_string()
                } else {
                    let m = d.s.plan_model.trim();
                    d.list.loaded().and_then(|l| l.iter().find(|o| o.id == m)).map_or_else(
                        || if m.is_empty() || m == "default" { String::new() } else { m.to_string() },
                        |o| o.name.clone(),
                    )
                };
                let rows = [
                    ("Agent", agent.to_string()),
                    ("Model", if model.is_empty() { "Default".into() } else { model }),
                    ("Shares", if d.s.private_app { "One app (Private)".into() } else { "The whole screen".into() }),
                    ("Mode", if d.s.full_access { "Full access".into() } else { "Auto".into() }),
                    ("Open Flick", key.to_string()),
                ];
                let rh = 44.;
                let card_r = Rect::new(x, cy, w, rh * rows.len() as f32);
                cv.fill_round(card_r, 12., style::PAPER);
                cv.stroke_round(card_r, 12., style::GREY_2, 1.);
                for (i, (k, v)) in rows.iter().enumerate() {
                    let ry = cy + i as f32 * rh;
                    let kt = g.text(k, style::BODY, 200., false)?;
                    cv.text(&kt, x + 16., ry + (rh - kt.h) / 2., style::ON_PAPER_2);
                    if *k == "Open Flick" {
                        let kw = widgets::keycap_w(g, v, 24.);
                        widgets::keycap(cv, g, x + w - 16. - kw, ry + rh / 2., v, p, 24.)?;
                    } else {
                        let vt = g.text(v, style::BODY_STRONG, w - 200., false)?;
                        cv.text(&vt, x + w - 16. - vt.w, ry + (rh - vt.h) / 2., style::ON_PAPER);
                    }
                    if i + 1 < rows.len() {
                        cv.line((x + 16., ry + rh), (x + w - 16., ry + rh), style::GREY_2, 1.);
                    }
                }
                cy += card_r.h + 16.;
                cy += setup::para(
                    cv,
                    g,
                    "Settings, the agent and the mode are in the tray menu and behind the gear in the island.",
                    style::NOTE,
                    x,
                    cy,
                    w,
                    style::ON_PAPER_3,
                )?;
            }
        }
        Ok(cy - y + 24.)
    }

    /// Continue: check this step, then go on. At the end, the settings.
    fn next(&mut self) -> Option<Settings> {
        self.d.message = None;
        self.d.focus = None;
        match self.step {
            2 => {
                if let Some(i) = detect::CLIS.iter().position(|c| c.drives == Some(self.d.s.provider))
                    && !self.scan.busy()
                    && self.scan.get(i).is_some_and(|f| !f.status.found())
                {
                    self.d.message =
                        Some(format!("{} is not on this PC. Pick another, or install it and Scan again.", detect::CLIS[i].name));
                    return None;
                }
                if let Err(e) = self.d.finish() {
                    self.d.message = Some(e);
                    return None;
                }
            }
            SHARE if self.share_only => {
                return Some(self.d.s.clone().accept_sharing(self.local_speech));
            }
            s if s + 1 >= STEPS => {
                let mut done = match self.d.finish() {
                    Ok(s) => s,
                    Err(e) => {
                        self.d.message = Some(e);
                        return None;
                    }
                };
                done.onboarded = true;
                done = done.accept_sharing(self.local_speech);
                if let Err(e) = done.save() {
                    self.d.message = Some(e.into());
                    return None;
                }
                return Some(done);
            }
            _ => {}
        }
        self.go(self.step + 1);
        None
    }

    pub fn click(&mut self, g: &Gfx, x: f32, y: f32) -> Outcome {
        self.d.focus = None;
        let Some(hit) = self.hits.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, h)| *h) else {
            return Outcome::Nothing;
        };
        match hit {
            Hit::Manual => {
                self.manual = !self.manual;
                return Outcome::Nothing;
            }
            Hit::SaveEndpoint => {
                self.d.s.provider = Provider::Compatible;
                self.d.message = None;
                return Outcome::Nothing;
            }
            Hit::Skip => {
                self.d.message = None;
                self.go(self.step + 1);
                return Outcome::Nothing;
            }
            _ => {}
        }
        if self.d.click(hit, &self.scan) {
            if hit == Hit::CustomModel {
                self.caret_since = Instant::now();
            }
            return Outcome::Nothing;
        }
        match hit {
            Hit::Rescan if !self.scan.busy() => self.scan = Scan::start(),
            Hit::MicSettings => {
                // SAFETY: opens the Settings app's microphone page, on the user's click.
                unsafe {
                    ShellExecuteW(None, w!("open"), w!("ms-settings:privacy-microphone"), None, None, SW_SHOWNORMAL);
                }
            }
            Hit::Field(i) => {
                self.d.focus = Some(i);
                let pos = widgets::field_hit(g, self.rects[i], &self.d.fields[i], x, setup::field_font(i));
                self.d.fields[i].place(pos, false);
                self.caret_since = Instant::now();
            }
            Hit::Back => {
                self.d.message = None;
                self.go(self.step.saturating_sub(1));
            }
            Hit::Next => {
                if let Some(s) = self.next() {
                    return Outcome::Saved(s);
                }
            }
            _ => {}
        }
        Outcome::Nothing
    }

    pub fn key(&mut self, msg: &MSG) -> Outcome {
        let Some(i) = self.d.focus else {
            if msg.message == WM_KEYDOWN && msg.wParam.0 == 0x0D {
                if let Some(s) = self.next() {
                    return Outcome::Saved(s);
                }
            }
            return Outcome::Nothing;
        };
        self.caret_since = Instant::now();
        match wnd::edit(&mut self.d.fields[i], msg) {
            Edit::Submit if i == setup::SEARCH => {}
            Edit::Submit => {
                if let Some(s) = self.next() {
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

/// One of two cards to choose from.
struct Choice {
    on: bool,
    title: &'static str,
    words: &'static str,
    glyph: char,
    hit: Hit,
}

/// The two cards side by side, at least `min_h` high. Returns their height.
#[allow(clippy::too_many_arguments)]
fn choices(cv: &Canvas, g: &Gfx, x: f32, y: f32, w: f32, min_h: f32, cards: &[Choice; 2], hits: &mut Hits) -> windows::core::Result<f32> {
    let gap = 14.;
    let cw = (w - gap) / 2.;
    let pad = style::PLAN_PAD;
    let mut texts = Vec::new();
    let mut tallest = min_h;
    for c in cards {
        let words = g.text(c.words, style::NOTE, cw - 2. * pad, true)?;
        let title = g.text(c.title, style::PLAN_TITLE, cw - 2. * pad, false)?;
        tallest = tallest.max(pad + style::PLAN_TILE + 14. + title.h + 6. + words.h + pad);
        texts.push((title, words));
    }
    for (k, (c, (title, words))) in cards.iter().zip(&texts).enumerate() {
        let r = Rect::new(x + k as f32 * (cw + gap), y, cw, tallest);
        cv.shadows(r, style::PLAN_RADIUS, &[style::Shadow { color: style::hex(0, 0.05), blur: 8., y: 2. }]);
        cv.fill_round(r, style::PLAN_RADIUS, style::PAPER);
        cv.stroke_round(r, style::PLAN_RADIUS, if c.on { style::INK } else { style::PAPER_LINE }, if c.on { 1.5 } else { 1. });
        let tile = Rect::new(r.x + pad, r.y + pad, style::PLAN_TILE, style::PLAN_TILE);
        cv.fill_round(tile, style::PLAN_TILE_RADIUS, if c.on { style::INK } else { style::PAPER_RAISED });
        if !c.on {
            cv.stroke_round(tile, style::PLAN_TILE_RADIUS, style::GREY_2, 1.);
        }
        cv.glyph(g, c.glyph, tile, 15., if c.on { style::PAPER } else { style::INK });
        if c.on {
            let t = g.text("In use", style::ROW_STRONG, 100., false)?;
            let tx = r.right() - pad - t.w;
            cv.text(&t, tx, tile.y + 2., style::INK);
            widgets::check(cv, tx - 13., tile.y + 2. + t.h / 2., 11., style::INK, 1.6);
        }
        let ty = tile.bottom() + 14.;
        cv.text(title, r.x + pad, ty, style::ON_PAPER);
        cv.text(words, r.x + pad, ty + title.h + 6., style::ON_PAPER_2);
        hits.push((r, c.hit));
    }
    Ok(tallest)
}

/// The permission pictures: 0 a pointing hand (act), 1 a dashed screen with
/// a record dot (see), 2 a microphone (hear). `k` below 1 draws them small.
fn perm_glyph(cv: &Canvas, g: &Gfx, which: usize, r: Rect, k: f32, c: Rgba) {
    let (cx, cy) = (r.x + r.w / 2., r.y + r.h / 2.);
    let small = k < 1.;
    match which {
        0 => cv.glyph(g, '\u{E7C9}', r, if small { 15. } else { 36. }, c),
        1 => {
            let s = if small { 0.42 } else { 1. };
            let (w, h) = (36. * s, 26. * s);
            let (x0, y0) = (cx - w / 2. - 2. * s, cy - h / 2. - 2. * s);
            let width = if small { 1.4 } else { 3.2 };
            let dash = 5. * s;
            // Dashes along the edges.
            let mut x = x0;
            while x < x0 + w {
                let e = (x + dash).min(x0 + w);
                cv.line((x, y0), (e, y0), c, width);
                cv.line((x, y0 + h), (e, y0 + h), c, width);
                x += dash * 1.8;
            }
            let mut y = y0;
            while y < y0 + h {
                let e = (y + dash).min(y0 + h);
                cv.line((x0, y), (x0, e), c, width);
                cv.line((x0 + w, y), (x0 + w, e), c, width);
                y += dash * 1.8;
            }
            let (dx, dy) = (x0 + w, y0 + h);
            cv.fill_circle(dx, dy, 8. * s, style::PAPER);
            cv.stroke_circle(dx, dy, 6. * s, c, if small { 1. } else { 2. });
            cv.fill_circle(dx, dy, 3.6 * s, c);
        }
        _ => cv.glyph(g, '\u{E720}', r, if small { 15. } else { 36. }, c),
    }
}

/// The window's frame in white with ink text.
fn white_frame(hwnd: HWND) {
    const CAPTION: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(35);
    const TEXT: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(36);
    let white: u32 = 0x00FF_FFFF;
    let ink: u32 = 0x000C_0B0B;
    // SAFETY: 4-byte values for a live window; older Windows ignores them.
    unsafe {
        let _ = DwmSetWindowAttribute(hwnd, CAPTION, (&white as *const u32).cast(), 4);
        let _ = DwmSetWindowAttribute(hwnd, TEXT, (&ink as *const u32).cast(), 4);
    }
}

pub struct Onboard {
    pub hwnd: HWND,
    _host: Host,
    panel: Panel,
    scale: f32,
    pub steps: Steps,
    drawn_at: Option<Instant>,
    dirty: bool,
}

impl Onboard {
    pub fn open(g: &Gfx, settings: &Settings, capturable: bool) -> Result<Self, String> {
        Self::window(g, w!("Set up Flick"), Steps::new(settings), capturable)
    }

    /// What Flick sends, to accept once (`Steps::share`).
    pub fn open_share(g: &Gfx, settings: &Settings, capturable: bool) -> Result<Self, String> {
        Self::window(g, w!("What Flick sends"), Steps::share(settings), capturable)
    }

    fn window(g: &Gfx, title: windows::core::PCWSTR, steps: Steps, capturable: bool) -> Result<Self, String> {
        let e = |e: windows::core::Error| e.to_string();
        let hwnd = centred_window(title, style::ONBOARD_W, style::ONBOARD_H)?;
        wnd::exclude_from_capture(hwnd, capturable);
        white_frame(hwnd);
        let host = Host::new(g, hwnd).map_err(e)?;
        let panel = Panel::new(g, &flat(style::ONBOARD_BG)).map_err(e)?;
        host.add(&panel.root).map_err(e)?;
        // SAFETY: a live window of this thread.
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        }
        wnd::activate(hwnd);
        Ok(Self {
            hwnd,
            _host: host,
            panel,
            scale: wnd::scale_of(hwnd),
            steps,
            drawn_at: None,
            dirty: true,
        })
    }

    pub fn layout(&mut self) {
        self.scale = wnd::scale_of(self.hwnd);
        self.dirty = true;
    }

    /// Redraw the waves (at most `HALFTONE_FPS` a second) and anything that
    /// changed. Nothing while minimised or hidden.
    pub fn frame(&mut self, g: &Gfx) {
        // SAFETY: plain queries on our own window.
        let hidden = unsafe { IsIconic(self.hwnd).as_bool() || !IsWindowVisible(self.hwnd).as_bool() };
        if self.steps.scan.poll() {
            self.dirty = true;
        }
        if self.steps.d.list_tick() {
            self.dirty = true;
        }
        if hidden {
            return;
        }
        let due = self.drawn_at.is_none_or(|t| t.elapsed().as_secs_f32() >= 1. / style::HALFTONE_FPS);
        if !(self.dirty || (due && !self.steps.still) || self.steps.d.focus.is_some() && due) {
            return;
        }
        let s = self.scale;
        let mut client = RECT::default();
        // SAFETY: a live window, valid out pointer.
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut client);
        }
        let (pw, ph) = (client.right.max(1), client.bottom.max(1));
        let _ = self.panel.drawing.resize(pw, ph);
        let _ = self.panel.place(g, 0., 0., pw as f32, ph as f32, 0., s);
        let (w, h) = (pw as f32 / s, ph as f32 / s);
        let time = self.steps.time();
        let steps = &mut self.steps;
        let _ = self.panel.drawing.draw(g, s, |cv| steps.draw(cv, g, w, h, time));
        self.drawn_at = Some(Instant::now());
        self.dirty = false;
    }

    pub fn handle(&mut self, g: &Gfx, msg: &MSG) -> Outcome {
        if msg.hwnd != self.hwnd {
            return Outcome::Nothing;
        }
        self.dirty = true;
        match msg.message {
            super::wnd::WM_APP_CLOSE => Outcome::Closed,
            super::wnd::WM_APP_LAYOUT => {
                self.layout();
                Outcome::Nothing
            }
            WM_LBUTTONDOWN => {
                let (mx, my) = wnd::mouse_xy(msg.lParam);
                self.steps.click(g, mx as f32 / self.scale, my as f32 / self.scale)
            }
            WM_KEYDOWN | WM_CHAR => self.steps.key(msg),
            WM_MOUSEWHEEL => {
                let delta = ((msg.wParam.0 >> 16) & 0xFFFF) as u16 as i16 as f32 / 120.;
                self.steps.scroll_by(-delta * 48.);
                Outcome::Nothing
            }
            _ => {
                self.dirty = false;
                Outcome::Nothing
            }
        }
    }
}

impl Drop for Onboard {
    fn drop(&mut self) {
        // SAFETY: our own window.
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}
