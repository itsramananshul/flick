//! Every visual constant of the Windows app: colours, type, sizes, motion.
//!
//! The values are docs/design.md ("Spec (exact values)"), written for the
//! Mac app, which is the master: sizes in pt there are DIPs here. Black,
//! white and grey only; blue only for the cursor's landing ring, focus rings
//! and the countdown ring.

// Some values are kept for completeness of the spec.
#![allow(dead_code)]

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

pub const fn hex(rgb: u32, a: f32) -> Rgba {
    Rgba {
        r: ((rgb >> 16) & 255) as f32 / 255.,
        g: ((rgb >> 8) & 255) as f32 / 255.,
        b: (rgb & 255) as f32 / 255.,
        a,
    }
}

impl Rgba {
    pub const fn alpha(self, a: f32) -> Rgba {
        Rgba { a, ..self }
    }
}

// ---- Colours ---------------------------------------------------------------

pub const INK: Rgba = hex(0x0B0B0C, 1.);
pub const BLACK: Rgba = hex(0x000000, 1.);
pub const PAPER: Rgba = hex(0xFFFFFF, 1.);
pub const WHITE: Rgba = PAPER;
pub const GREY_1: Rgba = hex(0xF2F2F3, 1.);
pub const GREY_2: Rgba = hex(0xE7E7E9, 1.);
pub const GREY_3: Rgba = hex(0x9A9AA0, 1.);
pub const GREY_4: Rgba = hex(0x6E6E73, 1.);
/// The one accent, on glass and on paper.
pub const BLUE: Rgba = hex(0x4C82F7, 1.);
pub const BLUE_PAPER: Rgba = hex(0x2F6FF6, 1.);
pub const ACCENT: Rgba = BLUE;
pub const GREEN: Rgba = hex(0x34C46A, 1.);
pub const RED: Rgba = hex(0xE5484D, 1.);
pub const CLEAR: Rgba = hex(0, 0.);

// Text and fills on glass (and on the ink Settings window).
pub const TEXT_1: Rgba = hex(0xF5F5F7, 1.);
pub const TEXT_2: Rgba = hex(0xA1A1A6, 1.);
pub const TEXT_3: Rgba = hex(0x8A8A90, 1.);
pub const RAISED: Rgba = hex(0xFFFFFF, 0.06);
pub const FIELD_FILL: Rgba = hex(0x000000, 0.28);
pub const BUTTON_FILL: Rgba = hex(0xFFFFFF, 0.09);
pub const BUTTON_BORDER: Rgba = hex(0xFFFFFF, 0.14);
pub const PRIMARY: Rgba = TEXT_1;
pub const ON_PRIMARY: Rgba = INK;
pub const PRIMARY_SHADOW: Rgba = hex(0x000000, 0.30);

// ---- Type ----------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Face {
    Text,
    Display,
    Mono,
    Icons,
}

impl Face {
    pub const ALL: [Face; 4] = [Face::Text, Face::Display, Face::Mono, Face::Icons];
    /// First installed family wins.
    pub fn families(self) -> &'static [&'static str] {
        match self {
            Face::Text => &["Segoe UI Variable Text", "Segoe UI"],
            Face::Display => &["Segoe UI Variable Display", "Segoe UI"],
            Face::Mono => &["Cascadia Mono", "Consolas"],
            Face::Icons => &["Segoe Fluent Icons", "Segoe MDL2 Assets"],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Font {
    pub face: Face,
    pub size: f32,
    pub weight: u16,
    /// 0 keeps the font's own line height.
    pub line_height: f32,
}

pub const fn font(face: Face, size: f32, weight: u16) -> Font {
    Font { face, size, weight, line_height: 0. }
}

pub const fn icon(size: f32) -> Font {
    font(Face::Icons, size, 400)
}

const REGULAR: u16 = 400;
const MEDIUM: u16 = 500;
const SEMIBOLD: u16 = 600;
const BOLD: u16 = 700;

/// The island's state word (13 medium).
pub const STATE: Font = font(Face::Text, 13., MEDIUM);
/// The island's one line (13.5 medium).
pub const LINE: Font = font(Face::Text, 13.5, MEDIUM);
/// The ask field's text (14 regular).
pub const FIELD_TEXT: Font = font(Face::Text, 14., REGULAR);
pub const STOP: Font = font(Face::Text, 12., SEMIBOLD);
pub const CHIP: Font = font(Face::Text, 10.5, SEMIBOLD);
/// "Next: ...", beside the running task, and the most room it takes.
pub const NEXT: Font = font(Face::Text, 11.5, REGULAR);
pub const NEXT_MAX_W: f32 = 170.;
pub const KEYCAP: Font = font(Face::Mono, 11., MEDIUM);
pub const PILL: Font = font(Face::Text, 13., SEMIBOLD);
pub const TAG: Font = font(Face::Text, 12., MEDIUM);
pub const MONO_SMALL: Font = font(Face::Mono, 11.5, MEDIUM);

// Settings.
pub const BRAND: Font = font(Face::Display, 15., SEMIBOLD);
pub const NAV: Font = font(Face::Text, 13., REGULAR);
pub const NAV_ON: Font = font(Face::Text, 13., SEMIBOLD);
pub const PAGE_TITLE: Font = font(Face::Display, 20., SEMIBOLD);
pub const SECTION: Font = font(Face::Text, 11., SEMIBOLD);
pub const ROW: Font = font(Face::Text, 13., REGULAR);
pub const ROW_STRONG: Font = font(Face::Text, 13., SEMIBOLD);
pub const NOTE: Font = font(Face::Text, 12., REGULAR);
pub const NOTE_STRONG: Font = font(Face::Text, 12., MEDIUM);
pub const PLAN_TITLE: Font = font(Face::Display, 15., SEMIBOLD);
pub const BODY: Font = font(Face::Text, 13., REGULAR);
pub const BODY_STRONG: Font = font(Face::Text, 13., SEMIBOLD);
pub const CAPTION: Font = font(Face::Text, 12., REGULAR);
pub const MONO: Font = font(Face::Mono, 12., REGULAR);
/// Settings > Link: the pairing code.
pub const LINK_CODE: Font = font(Face::Mono, 22., SEMIBOLD);

// Setup.
pub const SETUP_BRAND: Font = font(Face::Display, 19., BOLD);
pub const STEP_LABEL: Font = font(Face::Text, 12., MEDIUM);
pub const HERO: Font = font(Face::Display, 28., BOLD);
pub const SUBTITLE: Font = font(Face::Text, 15., REGULAR);

// ---- Smoked glass ----------------------------------------------------------

pub const TINT_TOP: Rgba = hex(0x2A2A2D, 1.);
pub const TINT_BOTTOM: Rgba = hex(0x0B0B0C, 1.);
/// Tint strength: open island and cards, the strip-size capsule, the tag.
pub const TINT_CARD: f32 = 0.68;
pub const TINT_CAPSULE: f32 = 0.62;
pub const TINT_TAG: f32 = 0.74;
/// Windows acrylic, dark, luminosity off: a dark veil over the blurred
/// desktop before the tint (the Mac `.hudWindow` material).
pub const MATERIAL: Rgba = hex(0x141416, 0.45);
pub const RIM: Rgba = hex(0xFFFFFF, 0.08);
pub const HIGHLIGHT: Rgba = hex(0xFFFFFF, 0.14);
/// How far down the top highlight fades out: cards, small surfaces.
pub const HIGHLIGHT_CARD: f32 = 0.12;
pub const HIGHLIGHT_SMALL: f32 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    pub color: Rgba,
    pub blur: f32,
    pub y: f32,
}

pub const SHADOW_CARD: Shadow = Shadow { color: hex(0, 0.32), blur: 28., y: 16. };
pub const SHADOW_SMALL: Shadow = Shadow { color: hex(0, 0.24), blur: 10., y: 4. };
pub const SHADOW_TAG: Shadow = Shadow { color: hex(0, 0.24), blur: 6., y: 3. };
pub const SHADOW_CONTACT: Shadow = Shadow { color: hex(0, 0.18), blur: 1.5, y: 1. };
pub const NO_SHADOW: Shadow = Shadow { color: CLEAR, blur: 0., y: 0. };

// ---- The island ------------------------------------------------------------

pub const ISLAND_IDLE_FILL: Rgba = BLACK;
pub const ISLAND_IDLE_H: f32 = 34.;
pub const ISLAND_IDLE_RADIUS: f32 = 12.;
pub const ISLAND_OPEN_W: f32 = 420.;
pub const ISLAND_OPEN_W_STEPS: f32 = 460.;
/// With a notice, so that its sentence is read whole.
pub const ISLAND_NOTICE_W: f32 = 720.;
pub const ISLAND_OPEN_RADIUS: f32 = 20.;
/// The open row, and the content inside it.
pub const ISLAND_ROW_H: f32 = 44.;
pub const ISLAND_CONTENT_H: f32 = 34.;
/// Side padding with no notch: idle 14, open 10 around the content.
pub const ISLAND_PAD: f32 = 14.;
pub const ISLAND_PAD_OPEN: f32 = 10.;
pub const ISLAND_MARK: f32 = 15.;
/// The mark while Flick's cursor is out.
pub const MARK_OUT: f32 = 0.28;
pub const GAP: f32 = 8.;
pub const ASK_FIELD_H: f32 = 34.;
pub const FOCUS_RING: f32 = 1.5;
pub const MIC: f32 = 26.;
pub const KEYCAP_H: f32 = 20.;
pub const KEYCAP_RADIUS: f32 = 6.;
pub const WAVE_BARS: usize = 14;
pub const WAVE_BAR_W: f32 = 2.;
pub const WAVE_GAP: f32 = 2.;
pub const WAVE_MIN: f32 = 3.;
pub const WAVE_MAX: f32 = 18.;
pub const WORK_DOT: f32 = 6.;
/// Breathing: opacity 0.45 to 1 at this many radians a second.
pub const WORK_DOT_RATE: f32 = 4.;
pub const STOP_H: f32 = 24.;
pub const STOP_PAD: f32 = 10.;
pub const STOP_SQUARE: f32 = 7.;
pub const ICON_BUTTON: f32 = 26.;
pub const ICON_GLYPH: f32 = 12.;
pub const CHIP_H: f32 = 20.;
pub const CHIP_PAD: f32 = 8.;
pub const CHIP_AUTO_FILL: Rgba = hex(0xFFFFFF, 0.07);
pub const TAG_H_FULL: f32 = 18.;
pub const TAG_PAD_FULL: f32 = 7.;
pub const RING_SIZE: f32 = 20.;
pub const RING_TRACK: Rgba = hex(0xFFFFFF, 0.14);
pub const RING_WIDTH: f32 = 2.;
pub const PILL_H: f32 = 26.;
pub const PILL_PAD: f32 = 13.;
/// Done and notices stay this long, then the island closes; an error longer.
pub const LINGER: f32 = 2.5;
pub const LINGER_ERROR: f32 = 5.;
/// Room around the shape for its shadow (sides and below).
pub const SHADOW_MARGIN: f32 = 48.;
/// Open and close: a spring, response 0.34 s, damping 0.86.
pub const MORPH_RESPONSE: f32 = 0.34;
pub const MORPH_DAMPING: f32 = 0.86;
/// The blurred desktop behind the glass (Windows 11; the tint alone elsewhere).
pub const GLASS_BACKDROP: bool = true;
/// Left or right: this far from the screen's side edge.
pub const SIDE_GAP: f32 = 16.;

// ---- The cursor (the mark) -------------------------------------------------

/// The mark's 100-unit box, drawn this many DIPs wide.
pub const CURSOR_BOX: f32 = 26.;
/// White keyline and ink stroke widths, as shares of the box.
pub const CURSOR_KEYLINE: f32 = 0.12;
pub const CURSOR_INK_STROKE: f32 = 0.06;
pub const CURSOR_SHADOWS: [Shadow; 2] =
    [Shadow { color: hex(0, 0.28), blur: 3., y: 2. }, Shadow { color: hex(0, 0.12), blur: 10., y: 6. }];
pub const CLICK_RING: f32 = 34.;
pub const CLICK_RING_TIME: f32 = 0.6;
pub const TAG_H: f32 = 24.;
pub const TAG_PAD: f32 = 10.;
/// Seconds it rests on its last target before flying home.
pub const REST: f32 = 2.2;
/// The confirm capsule: height, padding, offset from the tip.
pub const CAPSULE_H: f32 = 44.;
pub const CAPSULE_PAD: f32 = 10.;
pub const CAPSULE_GAP: f32 = 8.;
pub const CAPSULE_OFFSET: (f32, f32) = (26. + 6., 8.);
pub const CAPSULE_FLIP_GAP: f32 = 10.;

// ---- Settings (always black) ---------------------------------------------

pub const PREFS_W: f32 = 760.;
pub const PREFS_H: f32 = 560.;
pub const PREFS_BG: Rgba = INK;
pub const SIDEBAR_W: f32 = 188.;
pub const SIDEBAR_TOP: Rgba = hex(0x2A2A2D, 0.55);
pub const SIDEBAR_BOTTOM: Rgba = INK;
pub const DIVIDER: Rgba = hex(0xFFFFFF, 0.08);
pub const NAV_H: f32 = 30.;
pub const PAGE_PAD_X: f32 = 28.;
pub const PAGE_PAD_TOP: f32 = 22.;
pub const CARD_FILL: Rgba = hex(0xFFFFFF, 0.04);
pub const CARD_BORDER: Rgba = hex(0xFFFFFF, 0.08);
pub const CARD_RADIUS: f32 = 10.;
pub const ROW_DIVIDER: Rgba = hex(0x2A2A2C, 1.);
pub const PLAN_CARD_H: f32 = 168.;
pub const PLAN_RADIUS: f32 = 16.;
pub const PLAN_PAD: f32 = 16.;
pub const PLAN_TILE: f32 = 32.;
pub const PLAN_TILE_RADIUS: f32 = 9.;
pub const SCROLL_THUMB: Rgba = hex(0xFFFFFF, 0.22);
pub const SCROLL_W: f32 = 4.;

// ---- First-run setup (paper, with dot waves) ---------------------------

pub const ONBOARD_W: f32 = 800.;
pub const ONBOARD_H: f32 = 780.;
pub const ONBOARD_BG: Rgba = PAPER;
pub const ONBOARD_CARD_W: f32 = 720.;
pub const ONBOARD_CARD_H: f32 = 700.;
pub const ONBOARD_CARD_TOP: f32 = 20.;
pub const ONBOARD_RADIUS: f32 = 20.;
pub const ONBOARD_CARD_BORDER: Rgba = GREY_2;
pub const ONBOARD_SHADOWS: [Shadow; 2] =
    [Shadow { color: hex(0, 0.10), blur: 30., y: 14. }, Shadow { color: hex(0, 0.06), blur: 2., y: 1. }];
pub const ON_PAPER: Rgba = INK;
pub const ON_PAPER_2: Rgba = hex(0x525252, 1.);
pub const ON_PAPER_3: Rgba = hex(0x55555A, 1.);
pub const ON_PAPER_4: Rgba = hex(0x8A8A90, 1.);
pub const PAPER_LINE: Rgba = hex(0xD8D8D8, 1.);
pub const PAPER_RAISED: Rgba = hex(0xF4F4F5, 1.);
pub const STEP_BAR: (f32, f32) = (36., 3.);
/// The dot waves (exact): grid cell, frequency, speed, gamma, drift.
pub const HALFTONE_CELL: f32 = 9.;
pub const HALFTONE_FREQ: f32 = 1.8;
pub const HALFTONE_SPEED: f32 = 0.07;
pub const HALFTONE_GAMMA: f32 = 1.7;
pub const HALFTONE_DRIFT: f32 = 0.025;
pub const HALFTONE_MAX: f32 = 0.46;
pub const HALFTONE_MIN_R: f32 = 0.45;
pub const HALFTONE_SEED: u64 = 0x5EED_F11C;
pub const HALFTONE_DOT: Rgba = INK;
pub const HALFTONE_FPS: f32 = 24.;
/// Reduce Motion: the still frame at this time.
pub const HALFTONE_STILL_T: f32 = 12.;
