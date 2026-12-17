//! Small drawn controls shared by the island, Settings and first-run setup:
//! a one-line field, pills, buttons, a switch, a segmented control and
//! keycaps. Colours come in as a `Palette`, so the black glass and the white
//! setup cards draw the same controls (brand/DESIGN.md).

use super::{
    field::Field,
    gfx::{Canvas, Gfx, Rect},
    style::{self, Font, Rgba},
};
use windows::core::Result;

#[derive(Clone, Copy)]
pub struct Palette {
    pub text: Rgba,
    pub dim: Rgba,
    pub faint: Rgba,
    /// Secondary button: fill and border.
    pub control: Rgba,
    pub control_border: Rgba,
    /// A text field's fill and border.
    pub field: Rgba,
    pub field_border: Rgba,
    /// The default (primary) control: fill and text.
    pub primary: Rgba,
    pub on_primary: Rgba,
    /// A raised block (tiles, keycaps).
    pub raised: Rgba,
    pub line: Rgba,
    pub focus: Rgba,
}

/// On smoked glass and on the ink Settings window.
pub const ON_GLASS: Palette = Palette {
    text: style::TEXT_1,
    dim: style::TEXT_2,
    faint: style::TEXT_3,
    control: style::BUTTON_FILL,
    control_border: style::BUTTON_BORDER,
    field: style::FIELD_FILL,
    field_border: style::RIM,
    primary: style::PRIMARY,
    on_primary: style::ON_PRIMARY,
    raised: style::RAISED,
    line: style::ROW_DIVIDER,
    focus: style::BLUE,
};

pub const ON_INK: Palette = ON_GLASS;

/// First-run setup: white cards over the dot waves. Primary: an ink pill.
pub const ON_PAPER: Palette = Palette {
    text: style::ON_PAPER,
    dim: style::ON_PAPER_2,
    faint: style::ON_PAPER_4,
    control: style::PAPER_RAISED,
    control_border: style::PAPER_LINE,
    field: style::PAPER,
    field_border: style::PAPER_LINE,
    primary: style::INK,
    on_primary: style::PAPER,
    raised: style::PAPER_RAISED,
    line: style::GREY_2,
    focus: style::BLUE_PAPER,
};

pub const ON_WHITE: Palette = ON_PAPER;

/// A one-line capsule field: text (scrolled to keep the caret in view),
/// selection, caret, and a 1.5 DIP blue ring when focused. `right` keeps
/// room at the end for a keycap.
#[allow(clippy::too_many_arguments)]
pub fn field(
    cv: &Canvas,
    g: &Gfx,
    r: Rect,
    f: &Field,
    placeholder: &str,
    focused: bool,
    blink: bool,
    p: &Palette,
    font: Font,
    radius: f32,
    right: f32,
) -> Result<()> {
    cv.fill_round(r, radius, p.field);
    if focused {
        cv.stroke_round(r, radius, p.focus, style::FOCUS_RING);
    } else if p.field_border.a > 0. {
        cv.stroke_round(r, radius, p.field_border, 1.);
    }
    let pad = (r.h / 2.).min(12.);
    let inner = Rect::new(r.x + pad, r.y, (r.w - 2. * pad - right).max(4.), r.h);
    let shown = f.display();
    let text = g.text(&shown, font, 10_000., false)?;
    let caret = text.caret_x(f.caret());
    let shift = (caret - (inner.w - 2.)).max(0.);
    let y = r.y + (r.h - text.h) / 2.;
    cv.clip(inner.inset(0., 1.), || {
        if shown.is_empty() {
            if let Ok(ph) = g.text(placeholder, font, inner.w, false) {
                cv.text(&ph, inner.x, y, p.faint);
            }
        } else {
            let (a, b) = f.selection();
            if a != b && focused {
                let (xa, xb) = (text.caret_x(a), text.caret_x(b));
                cv.fill_round(Rect::new(inner.x + xa - shift, y, xb - xa, text.h), 2., p.focus.alpha(0.35));
            }
            cv.text(&text, inner.x - shift, y, p.text);
        }
        if focused && !blink {
            let x = inner.x + caret - shift;
            cv.line((x, r.y + r.h * 0.25), (x, r.bottom() - r.h * 0.25), p.text, 1.2);
        }
    });
    Ok(())
}

/// The UTF-16 caret position for a click at `x` inside a field drawn at `r`.
pub fn field_hit(g: &Gfx, r: Rect, f: &Field, x: f32, font: Font) -> usize {
    let pad = (r.h / 2.).min(12.);
    let inner_w = r.w - 2. * pad;
    match g.text(&f.display(), font, 10_000., false) {
        Ok(text) => {
            let shift = (text.caret_x(f.caret()) - (inner_w - 2.)).max(0.);
            text.hit(x - r.x - pad + shift)
        }
        Err(_) => 0,
    }
}

/// Width of a capsule holding `label` with `pad` on each side.
pub fn pill_w_pad(g: &Gfx, label: &str, font: Font, pad: f32) -> f32 {
    g.text(label, font, 600., false).map_or(60., |t| t.w + 2. * pad)
}

/// Width of a pill (26 high, 13 padding).
pub fn pill_w(g: &Gfx, label: &str, font: Font) -> f32 {
    pill_w_pad(g, label, font, style::PILL_PAD)
}

/// A capsule button with a centred label. `primary`: the default colours
/// (on glass a #F5F5F7 pill with ink text and a small shadow).
pub fn pill(cv: &Canvas, g: &Gfx, r: Rect, label: &str, font: Font, primary: bool, p: &Palette) -> Result<()> {
    button(cv, g, r, label, font, primary, p, r.h / 2.)
}

/// A button with corner `radius`.
#[allow(clippy::too_many_arguments)]
pub fn button(cv: &Canvas, g: &Gfx, r: Rect, label: &str, font: Font, primary: bool, p: &Palette, radius: f32) -> Result<()> {
    if primary {
        cv.shadows(r, radius, &[style::Shadow { color: style::PRIMARY_SHADOW, blur: 4., y: 2. }]);
        cv.fill_round(r, radius, p.primary);
    } else {
        cv.fill_round(r, radius, p.control);
        if p.control_border.a > 0. {
            cv.stroke_round(r, radius, p.control_border, 0.75_f32.max(1.));
        }
    }
    let t = g.text(label, font, r.w, false)?;
    cv.text(&t, r.x + (r.w - t.w) / 2., r.y + (r.h - t.h) / 2., if primary { p.on_primary } else { p.text });
    Ok(())
}

/// An on/off switch: on, a white track with an ink knob (ink with a white
/// knob on paper); off, a dim track with a light knob.
pub fn switch(cv: &Canvas, r: Rect, on: bool, p: &Palette) {
    let (track, knob) = if on { (p.primary, p.on_primary) } else { (p.control, p.text) };
    cv.fill_round(r, r.h / 2., track);
    if !on && p.control_border.a > 0. {
        cv.stroke_round(r, r.h / 2., p.control_border, 1.);
    }
    let d = r.h - 4.;
    let x = if on { r.right() - 2. - d / 2. } else { r.x + 2. + d / 2. };
    cv.fill_circle(x, r.y + r.h / 2., d / 2., knob);
}

/// Width of a segmented control for `labels`.
pub fn segments_w(g: &Gfx, labels: &[&str], font: Font, min: f32) -> f32 {
    labels.iter().map(|l| pill_w_pad(g, l, font, 14.).max(min)).sum::<f32>() + 4.
}

/// A segmented control: a dim track, the selected segment a white pill with
/// ink text. Returns each segment's rectangle.
pub fn segments(
    cv: &Canvas,
    g: &Gfx,
    r: Rect,
    labels: &[&str],
    selected: Option<usize>,
    font: Font,
    p: &Palette,
) -> Result<Vec<Rect>> {
    let radius = r.h / 2.;
    cv.fill_round(r, radius, p.control);
    if p.control_border.a > 0. {
        cv.stroke_round(r, radius, p.control_border, 1.);
    }
    let widths: Vec<f32> = labels.iter().map(|l| pill_w_pad(g, l, font, 14.)).collect();
    let total: f32 = widths.iter().sum();
    let extra = ((r.w - 4. - total) / labels.len().max(1) as f32).max(0.);
    let mut x = r.x + 2.;
    let mut out = Vec::new();
    for (i, l) in labels.iter().enumerate() {
        let w = widths[i] + extra;
        let seg = Rect::new(x, r.y + 2., w, r.h - 4.);
        let on = selected == Some(i);
        if on {
            cv.fill_round(seg, seg.h / 2., p.primary);
        }
        let t = g.text(l, font, w, false)?;
        cv.text(&t, seg.x + (seg.w - t.w) / 2., seg.y + (seg.h - t.h) / 2., if on { p.on_primary } else { p.text });
        out.push(seg);
        x += w;
    }
    Ok(out)
}

/// A keycap: mono text in a small rounded box. Returns its width.
pub fn keycap(cv: &Canvas, g: &Gfx, x: f32, cy: f32, label: &str, p: &Palette, h: f32) -> Result<f32> {
    let t = g.text(label, style::KEYCAP, 300., false)?;
    let w = (t.w + 12.).max(h);
    let r = Rect::new(x, cy - h / 2., w, h);
    cv.fill_round(r, style::KEYCAP_RADIUS, p.raised);
    cv.stroke_round(r, style::KEYCAP_RADIUS, p.control_border, 1.);
    cv.text(&t, r.x + (w - t.w) / 2., r.y + (h - t.h) / 2., p.dim);
    Ok(w)
}

pub fn keycap_w(g: &Gfx, label: &str, h: f32) -> f32 {
    g.text(label, style::KEYCAP, 300., false).map_or(h, |t| (t.w + 12.).max(h))
}

/// A check mark of `size` DIPs centred at (`cx`, `cy`).
pub fn check(cv: &Canvas, cx: f32, cy: f32, size: f32, c: Rgba, width: f32) {
    let s = size / 2.;
    cv.polyline(&[(cx - s * 0.8, cy + s * 0.02), (cx - s * 0.22, cy + s * 0.6), (cx + s * 0.85, cy - s * 0.62)], c, width);
}
