//! Direct2D, DirectWrite and the Composition graphics device. Every pixel the
//! app draws goes through `Canvas`; sizes, colours and fonts come from
//! `style.rs`, so a restyle does not touch this file.

use super::style::{self, Face, Font, Rgba, Shadow};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
};
use windows::{
    Foundation::Size,
    Graphics::DirectX::{DirectXAlphaMode, DirectXPixelFormat},
    UI::Composition::{
        CompositionDrawingSurface, CompositionGraphicsDevice, CompositionStretch, CompositionSurfaceBrush, Compositor,
    },
    Win32::{
        Foundation::{HMODULE, POINT, SIZE},
        Graphics::{
            Direct2D::{Common::*, *},
            Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP},
            Direct3D11::{D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device},
            DirectWrite::*,
            Dxgi::IDXGIDevice,
        },
        System::WinRT::Composition::{ICompositionDrawingSurfaceInterop, ICompositorInterop},
    },
    core::{BOOL, HSTRING, Interface, Result, w},
};
use windows_numerics::{Matrix3x2, Vector2};

/// The Flick mark, a 100-unit view box (assets/flick-mark.svg).
const MARK: [(f32, f32); 13] = [
    (24., 14.),
    (50., 26.),
    (70., 40.),
    (82., 56.),
    (70., 56.),
    (62., 58.),
    (56., 62.),
    (52., 70.),
    (48., 78.),
    (44., 88.),
    (36., 64.),
    (30., 40.),
    (24., 14.),
];
/// Stroke width of the mark in its view box (round joins).
pub const MARK_STROKE: f32 = 6.;
/// The tip, where the cursor points, in the view box.
pub const MARK_TIP: (f32, f32) = (24., 14.);
/// The painted mark's bounds in the view box, stroke included.
pub const MARK_BOUNDS: [f32; 4] = [21., 11., 85., 91.];

pub fn color(c: Rgba) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: c.r, g: c.g, b: c.b, a: c.a }
}

pub fn ui_color(c: Rgba) -> windows::UI::Color {
    let byte = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
    windows::UI::Color { A: byte(c.a), R: byte(c.r), G: byte(c.g), B: byte(c.b) }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn inset(&self, dx: f32, dy: f32) -> Self {
        Self::new(self.x + dx, self.y + dy, (self.w - 2. * dx).max(0.), (self.h - 2. * dy).max(0.))
    }
    fn d2d(&self) -> D2D_RECT_F {
        D2D_RECT_F { left: self.x, top: self.y, right: self.x + self.w, bottom: self.y + self.h }
    }
}

/// A measured line or paragraph of text.
pub struct Text {
    layout: IDWriteTextLayout,
    pub w: f32,
    pub h: f32,
}

impl Text {
    /// x offset of the caret before UTF-16 position `pos`.
    pub fn caret_x(&self, pos: usize) -> f32 {
        let (mut x, mut y) = (0., 0.);
        let mut m = DWRITE_HIT_TEST_METRICS::default();
        // SAFETY: valid out pointers for the duration of the call.
        unsafe {
            let _ = self.layout.HitTestTextPosition(pos as u32, false, &mut x, &mut y, &mut m);
        }
        x
    }
    /// UTF-16 position nearest to `x`.
    pub fn hit(&self, x: f32) -> usize {
        let (mut trailing, mut inside) = (BOOL(0), BOOL(0));
        let mut m = DWRITE_HIT_TEST_METRICS::default();
        // SAFETY: valid out pointers for the duration of the call.
        unsafe {
            let _ = self.layout.HitTestPoint(x, 1., &mut trailing, &mut inside, &mut m);
        }
        m.textPosition as usize + trailing.as_bool() as usize * m.length as usize
    }
}

pub struct Gfx {
    d2d: ID2D1Factory1,
    device: ID2D1Device,
    pub dw: IDWriteFactory,
    pub comp: Compositor,
    pub graphics: CompositionGraphicsDevice,
    mark: ID2D1PathGeometry,
    round: ID2D1StrokeStyle,
    families: HashMap<Face, HSTRING>,
    formats: RefCell<HashMap<(Face, u32, u16), IDWriteTextFormat>>,
}

fn d3d_device() -> Result<ID3D11Device> {
    let mut last = None;
    for driver in [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] {
        let mut device = None;
        // SAFETY: out pointer valid for the call.
        let made = unsafe {
            D3D11CreateDevice(
                None,
                driver,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )
        };
        match made {
            Ok(()) => {
                if let Some(d) = device {
                    return Ok(d);
                }
            }
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or_else(windows::core::Error::empty))
}

impl Gfx {
    /// Call on the UI thread after its DispatcherQueue exists.
    pub fn new() -> Result<Self> {
        // SAFETY: plain factory and device creation; every out value is checked.
        unsafe {
            let d2d: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let dxgi: IDXGIDevice = d3d_device()?.cast()?;
            let device = d2d.CreateDevice(&dxgi)?;
            let comp = Compositor::new()?;
            let graphics = comp.cast::<ICompositorInterop>()?.CreateGraphicsDevice(&device)?;
            let device: ID2D1Device = device.cast()?;

            let mark = d2d.CreatePathGeometry()?;
            let sink = mark.Open()?;
            let p = |i: usize| Vector2 { X: MARK[i].0, Y: MARK[i].1 };
            sink.BeginFigure(p(0), D2D1_FIGURE_BEGIN_FILLED);
            for i in (1..MARK.len()).step_by(3) {
                sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: p(i), point2: p(i + 1), point3: p(i + 2) });
            }
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            sink.Close()?;
            let round = d2d.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES1 {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    dashCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    miterLimit: 10.,
                    dashStyle: D2D1_DASH_STYLE_SOLID,
                    dashOffset: 0.,
                    transformType: D2D1_STROKE_TRANSFORM_TYPE_NORMAL,
                },
                None,
            )?;

            let mut fonts = None;
            dw.GetSystemFontCollection(&mut fonts, false)?;
            let fonts = fonts.ok_or_else(windows::core::Error::empty)?;
            let has = |name: &HSTRING| {
                let (mut index, mut exists) = (0, BOOL(0));
                fonts.FindFamilyName(name, &mut index, &mut exists).is_ok() && exists.as_bool()
            };
            let mut families = HashMap::new();
            for face in Face::ALL {
                let name = face
                    .families()
                    .iter()
                    .map(|f| HSTRING::from(*f))
                    .find(has)
                    .unwrap_or_else(|| HSTRING::from("Segoe UI"));
                families.insert(face, name);
            }
            Ok(Self {
                d2d,
                device,
                dw,
                comp,
                graphics,
                mark: mark.into(),
                round: round.into(),
                families,
                formats: RefCell::default(),
            })
        }
    }

    fn format(&self, font: Font) -> Result<IDWriteTextFormat> {
        let key = (font.face, (font.size * 100.) as u32, font.weight);
        if let Some(f) = self.formats.borrow().get(&key) {
            return Ok(f.clone());
        }
        // SAFETY: the family name outlives the call.
        let format = unsafe {
            let f = self.dw.CreateTextFormat(
                &self.families[&font.face],
                None,
                DWRITE_FONT_WEIGHT(font.weight as i32),
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                font.size,
                w!("en-us"),
            )?;
            f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            f
        };
        self.formats.borrow_mut().insert(key, format.clone());
        Ok(format)
    }

    /// Lay out `s`. With `wrap` set, it wraps at `max_w`; otherwise it is one
    /// line, cut with an ellipsis at `max_w`.
    pub fn text(&self, s: &str, font: Font, max_w: f32, wrap: bool) -> Result<Text> {
        let utf16: Vec<u16> = s.encode_utf16().collect();
        // SAFETY: COM calls on owned objects.
        unsafe {
            let layout = self.dw.CreateTextLayout(&utf16, &self.format(font)?, max_w.max(1.), 10_000.)?;
            if wrap {
                layout.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
            } else {
                let sign = self.dw.CreateEllipsisTrimmingSign(&layout)?;
                let trim = DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    delimiter: 0,
                    delimiterCount: 0,
                };
                layout.SetTrimming(&trim, &sign)?;
            }
            if font.line_height > 0. {
                layout.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, font.line_height, font.line_height * 0.8)?;
            }
            let mut m = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut m)?;
            Ok(Text { layout, w: m.widthIncludingTrailingWhitespace.min(max_w), h: m.height })
        }
    }

    /// A composition surface `w` x `h` pixels, premultiplied BGRA.
    pub fn drawing(&self, w: i32, h: i32) -> Result<Drawing> {
        let size = Size { Width: w.max(1) as f32, Height: h.max(1) as f32 };
        let surface = self.graphics.CreateDrawingSurface(
            size,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            DirectXAlphaMode::Premultiplied,
        )?;
        let brush = self.comp.CreateSurfaceBrushWithSurface(&surface)?;
        brush.SetStretch(CompositionStretch::None)?;
        brush.SetHorizontalAlignmentRatio(0.)?;
        brush.SetVerticalAlignmentRatio(0.)?;
        Ok(Drawing { surface, brush, w: w.max(1), h: h.max(1) })
    }
}

impl Gfx {
    /// Draw offscreen into a `w` x `h` pixel bitmap (no window, nothing on
    /// screen) and return its pixels, premultiplied BGRA, top row first.
    pub fn render(&self, w: i32, h: i32, scale: f32, f: impl FnOnce(&Canvas) -> Result<()>) -> Result<Vec<u8>> {
        let (w, h) = (w.max(1) as u32, h.max(1) as u32);
        let size = D2D_SIZE_U { width: w, height: h };
        let format = D2D1_PIXEL_FORMAT {
            format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        };
        let props = |options| D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: format,
            dpiX: 96. * scale,
            dpiY: 96. * scale,
            bitmapOptions: options,
            ..Default::default()
        };
        // SAFETY: COM calls on objects owned here; the mapped bits are read
        // within the map's pitch and height and unmapped before return.
        unsafe {
            let dc = self.device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            let target = dc.CreateBitmap(size, None, 0, &props(D2D1_BITMAP_OPTIONS_TARGET))?;
            dc.SetTarget(&target);
            dc.SetDpi(96. * scale, 96. * scale);
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            dc.BeginDraw();
            dc.Clear(Some(&D2D1_COLOR_F::default()));
            let drawn = dc
                .CreateSolidColorBrush(&D2D1_COLOR_F::default(), None)
                .and_then(|brush| f(&Canvas { dc: &dc, g: self, brush, base: Cell::new((0., 0.)), alpha: Cell::new(1.), mute: Cell::new(false) }));
            let ended = dc.EndDraw(None, None);
            drawn.and(ended)?;
            let read = dc.CreateBitmap(
                size,
                None,
                0,
                &props(D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW),
            )?;
            read.CopyFromBitmap(None, &target, None)?;
            let map = read.Map(D2D1_MAP_OPTIONS_READ)?;
            let mut out = Vec::with_capacity((w * h * 4) as usize);
            for row in 0..h as usize {
                let line = std::slice::from_raw_parts(map.bits.add(row * map.pitch as usize), w as usize * 4);
                out.extend_from_slice(line);
            }
            read.Unmap()?;
            Ok(out)
        }
    }
}

/// Write premultiplied BGRA pixels as a PNG (stored deflate: no compressor
/// needed, and these files are only stills for review).
pub fn write_png(path: &std::path::Path, w: u32, h: u32, bgra: &[u8]) -> std::io::Result<()> {
    fn crc(data: &[&[u8]]) -> u32 {
        let mut c = 0xFFFF_FFFFu32;
        for d in data {
            for &b in *d {
                c ^= b as u32;
                for _ in 0..8 {
                    c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
                }
            }
        }
        !c
    }
    let mut raw = Vec::with_capacity((w * h * 4 + h) as usize);
    for row in bgra.chunks_exact(w as usize * 4) {
        raw.push(0);
        for p in row.chunks_exact(4) {
            let a = p[3];
            let un = |c: u8| if a == 0 { 0 } else { ((c as u32 * 255 + a as u32 / 2) / a as u32).min(255) as u8 };
            raw.extend_from_slice(&[un(p[2]), un(p[1]), un(p[0]), a]);
        }
    }
    let mut z = vec![0x78, 0x01];
    let chunks: Vec<&[u8]> = raw.chunks(65_535).collect();
    for (i, c) in chunks.iter().enumerate() {
        z.push((i + 1 == chunks.len()) as u8);
        let n = c.len() as u16;
        z.extend_from_slice(&n.to_le_bytes());
        z.extend_from_slice(&(!n).to_le_bytes());
        z.extend_from_slice(c);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &x in &raw {
        a = (a + x as u32) % 65_521;
        b = (b + a) % 65_521;
    }
    z.extend_from_slice(&((b << 16) | a).to_be_bytes());
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8], data: &[u8]| {
        png.extend_from_slice(&(data.len() as u32).to_be_bytes());
        png.extend_from_slice(kind);
        png.extend_from_slice(data);
        png.extend_from_slice(&crc(&[kind, data]).to_be_bytes());
    };
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(b"IHDR", &ihdr);
    chunk(b"IDAT", &z);
    chunk(b"IEND", &[]);
    std::fs::write(path, png)
}

/// A composition surface Direct2D draws into.
pub struct Drawing {
    surface: CompositionDrawingSurface,
    pub brush: CompositionSurfaceBrush,
    pub w: i32,
    pub h: i32,
}

impl Drawing {
    pub fn resize(&mut self, w: i32, h: i32) -> Result<()> {
        let (w, h) = (w.max(1), h.max(1));
        if (w, h) != (self.w, self.h) {
            // SAFETY: COM call on an owned surface.
            unsafe { self.surface.cast::<ICompositionDrawingSurfaceInterop>()?.Resize(SIZE { cx: w, cy: h })? };
            self.w = w;
            self.h = h;
        }
        Ok(())
    }

    /// Clear and redraw the whole surface. `scale` is pixels per DIP; the
    /// closure draws in DIPs.
    pub fn draw(&self, g: &Gfx, scale: f32, f: impl FnOnce(&Canvas) -> Result<()>) -> Result<()> {
        let interop: ICompositionDrawingSurfaceInterop = self.surface.cast()?;
        let mut offset = POINT::default();
        // SAFETY: BeginDraw hands out a device context valid until EndDraw,
        // which runs on every path below.
        unsafe {
            let dc: ID2D1DeviceContext = interop.BeginDraw(None, &mut offset)?;
            dc.SetDpi(96. * scale, 96. * scale);
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            dc.SetTransform(&Matrix3x2::identity());
            let (ox, oy) = (offset.x as f32 / scale, offset.y as f32 / scale);
            let area = D2D_RECT_F { left: ox, top: oy, right: ox + self.w as f32 / scale, bottom: oy + self.h as f32 / scale };
            dc.PushAxisAlignedClip(&area, D2D1_ANTIALIAS_MODE_ALIASED);
            dc.Clear(Some(&D2D1_COLOR_F::default()));
            let drawn = dc
                .CreateSolidColorBrush(&D2D1_COLOR_F::default(), None)
                .and_then(|brush| f(&Canvas { dc: &dc, g, brush, base: Cell::new((ox, oy)), alpha: Cell::new(1.), mute: Cell::new(false) }));
            dc.PopAxisAlignedClip();
            let ended = interop.EndDraw();
            drawn.and(ended)
        }
    }
}

pub struct Canvas<'a> {
    dc: &'a ID2D1DeviceContext,
    g: &'a Gfx,
    brush: ID2D1SolidColorBrush,
    base: Cell<(f32, f32)>,
    /// Multiplies every colour's alpha (fades a group).
    alpha: Cell<f32>,
    /// Measuring only: nothing is drawn.
    mute: Cell<bool>,
}

impl Canvas<'_> {
    /// Fade everything drawn from now on (1: opaque).
    pub fn set_alpha(&self, a: f32) {
        self.alpha.set(a.clamp(0., 1.));
    }

    /// Measure only (true): draw calls do nothing until set back.
    pub fn set_mute(&self, on: bool) {
        self.mute.set(on);
    }

    /// The current group fade.
    pub fn alpha(&self) -> f32 {
        self.alpha.get()
    }

    /// Move the origin by (`dx`, `dy`) DIPs for everything drawn from now on.
    pub fn translate(&self, dx: f32, dy: f32) {
        let (x, y) = self.base.get();
        self.base.set((x + dx, y + dy));
    }

    fn faded(&self, c: Rgba) -> D2D1_COLOR_F {
        let mut c = color(c);
        c.a *= self.alpha.get();
        c
    }

    fn gradient(&self, from: (f32, f32), to: (f32, f32), stops: &[(f32, Rgba)]) -> Result<ID2D1LinearGradientBrush> {
        let stops: Vec<D2D1_GRADIENT_STOP> =
            stops.iter().map(|(p, c)| D2D1_GRADIENT_STOP { position: *p, color: self.faded(*c) }).collect();
        // SAFETY: COM calls on the live context.
        unsafe {
            let target: &ID2D1RenderTarget = self.dc;
            let collection = target.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
            self.dc.CreateLinearGradientBrush(
                &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                    startPoint: Vector2 { X: from.0, Y: from.1 },
                    endPoint: Vector2 { X: to.0, Y: to.1 },
                },
                None,
                &collection,
            )
        }
    }

    /// A rounded rectangle filled top to bottom from `top` to `bottom`.
    pub fn fill_round_gradient(&self, r: Rect, radius: f32, top: Rgba, bottom: Rgba) {
        if self.mute.get() {
            return;
        }
        self.at(0., 0., 1.);
        let rr = D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius };
        if let Ok(b) = self.gradient((r.x, r.y), (r.x, r.bottom()), &[(0., top), (1., bottom)]) {
            // SAFETY: COM call on the live context.
            unsafe { self.dc.FillRoundedRectangle(&rr, &b) };
        }
    }

    fn paint(&self, c: Rgba) -> &ID2D1SolidColorBrush {
        let mut c = color(c);
        c.a *= self.alpha.get();
        // SAFETY: COM call on an owned brush.
        unsafe { self.brush.SetColor(&c) };
        &self.brush
    }

    fn at(&self, x: f32, y: f32, s: f32) {
        let (bx, by) = self.base.get();
        let m = Matrix3x2 { M11: s, M12: 0., M21: 0., M22: s, M31: bx + x, M32: by + y };
        // SAFETY: COM call on the live context.
        unsafe { self.dc.SetTransform(&m) };
    }

    pub fn fill_round(&self, r: Rect, radius: f32, c: Rgba) {
        if self.mute.get() {
            return;
        }
        self.at(0., 0., 1.);
        let rr = D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius };
        // SAFETY: COM call on the live context.
        unsafe { self.dc.FillRoundedRectangle(&rr, self.paint(c)) };
    }

    pub fn stroke_round(&self, r: Rect, radius: f32, c: Rgba, width: f32) {
        if self.mute.get() {
            return;
        }
        self.at(0., 0., 1.);
        let rr = D2D1_ROUNDED_RECT { rect: r.inset(width / 2., width / 2.).d2d(), radiusX: radius, radiusY: radius };
        // SAFETY: COM call on the live context.
        unsafe { self.dc.DrawRoundedRectangle(&rr, self.paint(c), width, None) };
    }

    pub fn fill_circle(&self, x: f32, y: f32, r: f32, c: Rgba) {
        if self.mute.get() {
            return;
        }
        self.at(0., 0., 1.);
        let e = D2D1_ELLIPSE { point: Vector2 { X: x, Y: y }, radiusX: r, radiusY: r };
        // SAFETY: COM call on the live context.
        unsafe { self.dc.FillEllipse(&e, self.paint(c)) };
    }

    pub fn stroke_circle(&self, x: f32, y: f32, r: f32, c: Rgba, width: f32) {
        if self.mute.get() {
            return;
        }
        self.at(0., 0., 1.);
        let e = D2D1_ELLIPSE { point: Vector2 { X: x, Y: y }, radiusX: r, radiusY: r };
        // SAFETY: COM call on the live context.
        unsafe { self.dc.DrawEllipse(&e, self.paint(c), width, None) };
    }

    pub fn line(&self, a: (f32, f32), b: (f32, f32), c: Rgba, width: f32) {
        if self.mute.get() {
            return;
        }
        self.at(0., 0., 1.);
        // SAFETY: COM call on the live context.
        unsafe {
            self.dc.DrawLine(
                Vector2 { X: a.0, Y: a.1 },
                Vector2 { X: b.0, Y: b.1 },
                self.paint(c),
                width,
                &self.g.round,
            )
        };
    }

    pub fn text(&self, t: &Text, x: f32, y: f32, c: Rgba) {
        if self.mute.get() {
            return;
        }
        self.at(0., 0., 1.);
        // SAFETY: COM call on the live context.
        unsafe {
            self.dc.DrawTextLayout(
                Vector2 { X: x, Y: y },
                &t.layout,
                self.paint(c),
                D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
            )
        };
    }

    /// Fade the glyphs themselves so the glass behind them stays continuous.
    pub fn answer_text(&self, t: &Text, area: Rect, offset: f32, color: Rgba) {
        let y = area.y + (area.h - t.h).max(0.) / 2. - offset;
        let above = offset > 0.;
        let below = t.h - offset > area.h + 0.5;
        self.clip(area, || {
            if above || below {
                let fade = (24. / area.h).min(0.45);
                let stops = [
                    (0., if above { color.alpha(0.) } else { color }),
                    (fade, color),
                    (1. - fade, color),
                    (1., if below { color.alpha(0.) } else { color }),
                ];
                if let Ok(brush) = self.gradient((area.x, area.y), (area.x, area.bottom()), &stops) {
                    // SAFETY: the layout and brush outlive this draw call.
                    unsafe {
                        self.dc.DrawTextLayout(Vector2 { X: area.x, Y: y }, &t.layout, &brush,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);
                    }
                    return;
                }
            }
            self.text(t, area.x, y, color);
        });
    }

    pub fn clip(&self, r: Rect, f: impl FnOnce()) {
        self.at(0., 0., 1.);
        // SAFETY: push and pop are paired.
        unsafe { self.dc.PushAxisAlignedClip(&r.d2d(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) };
        f();
        self.at(0., 0., 1.);
        unsafe { self.dc.PopAxisAlignedClip() };
    }

    /// The mark with its tip at (`x`, `y`), `height` DIPs tall (painted bounds).
    /// `outline` draws a halo of that colour and width (DIPs) around it;
    /// `shadow` a soft drop shadow under it.
    pub fn mark_at_tip(&self, x: f32, y: f32, height: f32, fill: Rgba, outline: Option<(Rgba, f32)>, shadow: Option<Rgba>) {
        if self.mute.get() {
            return;
        }
        let s = height / (MARK_BOUNDS[3] - MARK_BOUNDS[1]);
        let (ox, oy) = (x - MARK_TIP.0 * s, y - MARK_TIP.1 * s);
        // SAFETY: COM calls on the live context and owned geometry.
        unsafe {
            if let Some(sh) = shadow {
                // Stacked widening strokes, faint to stronger: a soft blur
                // without an effect graph.
                self.at(ox, oy + 2.2, s);
                for (k, a) in [(10., 0.18), (7., 0.28), (4., 0.4)] {
                    let w = MARK_STROKE + k * 2. / s.max(0.01) * 0.6;
                    self.dc.DrawGeometry(&self.g.mark, self.paint(Rgba { a: sh.a * a, ..sh }), w, &self.g.round);
                }
            }
            self.at(ox, oy, s);
            if let Some((c, width)) = outline {
                self.dc.DrawGeometry(&self.g.mark, self.paint(c), MARK_STROKE + 2. * width / s, &self.g.round);
            }
            self.dc.FillGeometry(&self.g.mark, self.paint(fill), None);
            self.dc.DrawGeometry(&self.g.mark, self.paint(fill), MARK_STROKE, &self.g.round);
        }
    }

    /// A soft shadow of whatever `record` draws (in local DIPs), blurred with
    /// Direct2D's shadow effect (blur radius as in CSS: twice the standard
    /// deviation) and dropped `y` DIPs. With `outside`, only the part outside
    /// that shape shows (an even-odd mask), so translucent glass stays clean.
    fn drop_shadow(&self, sh: Shadow, outside: Option<&ID2D1Geometry>, record: impl FnOnce(&ID2D1DeviceContext)) {
        if self.mute.get() || sh.color.a <= 0. {
            return;
        }
        // SAFETY: COM calls on the live context; the target is restored and
        // the layer popped on every path.
        unsafe {
            let Ok(list) = self.dc.CreateCommandList() else { return };
            let Ok(old) = self.dc.GetTarget() else { return };
            self.dc.SetTarget(&list);
            // Recorded in local DIPs; the origin is applied when it is drawn.
            self.dc.SetTransform(&Matrix3x2::identity());
            record(self.dc);
            self.dc.SetTarget(&old);
            if list.Close().is_err() {
                return;
            }
            let Ok(effect) = self.dc.CreateEffect(&CLSID_D2D1Shadow) else { return };
            effect.SetInput(0, &list, true);
            let sigma = (sh.blur / 2.).max(0.01);
            let _ = effect.SetValue(
                D2D1_SHADOW_PROP_BLUR_STANDARD_DEVIATION.0 as u32,
                D2D1_PROPERTY_TYPE_FLOAT,
                &sigma.to_le_bytes(),
            );
            let c = self.faded(sh.color);
            let mut rgba = Vec::with_capacity(16);
            for v in [c.r, c.g, c.b, c.a] {
                rgba.extend_from_slice(&v.to_le_bytes());
            }
            let _ = effect.SetValue(D2D1_SHADOW_PROP_COLOR.0 as u32, D2D1_PROPERTY_TYPE_VECTOR4, &rgba);
            let Ok(out) = effect.GetOutput() else { return };
            self.at(0., 0., 1.);
            let mut pushed = false;
            if let Some(shape) = outside {
                let big = self.g.d2d.CreateRectangleGeometry(&D2D_RECT_F {
                    left: -10_000.,
                    top: -10_000.,
                    right: 10_000.,
                    bottom: 10_000.,
                });
                if let Ok(big) = big {
                    let parts: [Option<ID2D1Geometry>; 2] = [Some(big.into()), Some(shape.clone())];
                    if let Ok(group) = self.g.d2d.CreateGeometryGroup(D2D1_FILL_MODE_ALTERNATE, &parts) {
                        let params = D2D1_LAYER_PARAMETERS1 {
                            contentBounds: D2D_RECT_F {
                                left: f32::NEG_INFINITY,
                                top: f32::NEG_INFINITY,
                                right: f32::INFINITY,
                                bottom: f32::INFINITY,
                            },
                            geometricMask: std::mem::ManuallyDrop::new(Some(group.into())),
                            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                            maskTransform: Matrix3x2::identity(),
                            opacity: 1.,
                            opacityBrush: std::mem::ManuallyDrop::new(None),
                            layerOptions: D2D1_LAYER_OPTIONS1_NONE,
                        };
                        self.dc.PushLayer(&params, None);
                        let _ = std::mem::ManuallyDrop::into_inner(params.geometricMask);
                        pushed = true;
                    }
                }
            }
            self.dc.DrawImage(
                &out,
                Some(&Vector2 { X: 0., Y: sh.y }),
                None,
                D2D1_INTERPOLATION_MODE_LINEAR,
                D2D1_COMPOSITE_MODE_SOURCE_OVER,
            );
            if pushed {
                self.dc.PopLayer();
            }
        }
    }

    fn round_geometry(&self, r: Rect, radius: f32) -> Option<ID2D1Geometry> {
        let rr = D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius };
        // SAFETY: plain factory call.
        unsafe { self.g.d2d.CreateRoundedRectangleGeometry(&rr).ok().map(Into::into) }
    }

    /// Shadows under a rounded rectangle, outside it only.
    pub fn shadows(&self, r: Rect, radius: f32, list: &[Shadow]) {
        let shape = self.round_geometry(r, radius);
        for sh in list {
            let paint = self.paint(style::BLACK);
            let rr = D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius };
            // SAFETY: COM call while recording.
            self.drop_shadow(*sh, shape.as_ref(), |dc| unsafe { dc.FillRoundedRectangle(&rr, paint) });
        }
    }

    /// Smoked glass (docs/design.md), back to front: shadows outside the
    /// shape, the acrylic veil (stills; on screen the compositor's blur sits
    /// under it), the grey-to-ink tint at `tint`, a 1 DIP white@8% rim, and a
    /// 1 DIP white@14% top highlight fading to clear at `reach` of the height.
    pub fn smoked(&self, r: Rect, radius: f32, tint: f32, reach: f32, shadow: Shadow) {
        if self.mute.get() {
            return;
        }
        self.shadows(r, radius, &[shadow, style::SHADOW_CONTACT]);
        self.fill_round(r, radius, style::MATERIAL);
        self.fill_round_gradient(r, radius, style::TINT_TOP.alpha(tint), style::TINT_BOTTOM.alpha(tint));
        self.rim(r, radius, style::RIM, style::HIGHLIGHT, reach);
    }

    /// A 1 DIP inside border, and a 1 DIP top highlight fading out at `reach`
    /// (a share of the height).
    pub fn rim(&self, r: Rect, radius: f32, rim: Rgba, highlight: Rgba, reach: f32) {
        if self.mute.get() {
            return;
        }
        self.stroke_round(r, radius, rim, 1.);
        if highlight.a <= 0. {
            return;
        }
        self.at(0., 0., 1.);
        let rr = D2D1_ROUNDED_RECT { rect: r.inset(0.5, 0.5).d2d(), radiusX: (radius - 0.5).max(0.), radiusY: (radius - 0.5).max(0.) };
        let fade = Rgba { a: 0., ..highlight };
        if let Ok(b) = self.gradient((r.x, r.y), (r.x, r.y + r.h * reach), &[(0., highlight), (1., fade)]) {
            // SAFETY: COM call on the live context.
            unsafe { self.dc.DrawRoundedRectangle(&rr, &b, 1., None) };
        }
    }

    /// A ring of `size` DIPs around (`cx`, `cy`): the track, then an arc of
    /// `progress` (0..1) clockwise from 12 o'clock.
    pub fn ring(&self, cx: f32, cy: f32, size: f32, width: f32, progress: f32, track: Rgba, arc: Rgba) {
        if self.mute.get() {
            return;
        }
        let r = (size - width) / 2.;
        self.stroke_circle(cx, cy, r, track, width);
        let p = progress.clamp(0., 1.);
        if p <= 0. {
            return;
        }
        if p >= 0.999 {
            self.stroke_circle(cx, cy, r, arc, width);
            return;
        }
        // SAFETY: COM calls on owned geometry and the live context.
        unsafe {
            let Ok(path) = self.g.d2d.CreatePathGeometry() else { return };
            let Ok(sink) = path.Open() else { return };
            let a = -std::f32::consts::FRAC_PI_2;
            let b = a + p * std::f32::consts::TAU;
            sink.BeginFigure(Vector2 { X: cx + r * a.cos(), Y: cy + r * a.sin() }, D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: Vector2 { X: cx + r * b.cos(), Y: cy + r * b.sin() },
                size: D2D_SIZE_F { width: r, height: r },
                rotationAngle: 0.,
                sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                arcSize: if p > 0.5 { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL },
            });
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            if sink.Close().is_err() {
                return;
            }
            self.at(0., 0., 1.);
            self.dc.DrawGeometry(&path, self.paint(arc), width, &self.g.round);
        }
    }

    /// A polyline with round caps and joins (check marks, chevrons).
    pub fn polyline(&self, pts: &[(f32, f32)], c: Rgba, width: f32) {
        if self.mute.get() || pts.len() < 2 {
            return;
        }
        // SAFETY: COM calls on owned geometry and the live context.
        unsafe {
            let Ok(path) = self.g.d2d.CreatePathGeometry() else { return };
            let Ok(sink) = path.Open() else { return };
            sink.BeginFigure(Vector2 { X: pts[0].0, Y: pts[0].1 }, D2D1_FIGURE_BEGIN_HOLLOW);
            for p in &pts[1..] {
                sink.AddLine(Vector2 { X: p.0, Y: p.1 });
            }
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            if sink.Close().is_err() {
                return;
            }
            self.at(0., 0., 1.);
            self.dc.DrawGeometry(&path, self.paint(c), width, &self.g.round);
        }
    }

    /// Flick's cursor (docs/design.md): the mark's 100-unit box drawn `size`
    /// DIPs wide with its tip at (`x`, `y`): two soft shadows, a white
    /// keyline (12% of the size) under the ink fill and a 6% ink stroke.
    pub fn cursor(&self, x: f32, y: f32, size: f32) {
        if self.mute.get() {
            return;
        }
        let s = size / 100.;
        let (ox, oy) = (x - MARK_TIP.0 * s, y - MARK_TIP.1 * s);
        let keyline = style::CURSOR_KEYLINE * 100.;
        let ink = style::CURSOR_INK_STROKE * 100.;
        for sh in style::CURSOR_SHADOWS {
            let paint = self.paint(style::BLACK);
            let (mark, round) = (&self.g.mark, &self.g.round);
            let m = Matrix3x2 { M11: s, M12: 0., M21: 0., M22: s, M31: ox, M32: oy };
            // SAFETY: COM calls while recording.
            self.drop_shadow(sh, None, |dc| unsafe {
                dc.SetTransform(&m);
                dc.DrawGeometry(mark, paint, keyline, round);
                dc.FillGeometry(mark, paint, None);
            });
        }
        // SAFETY: COM calls on the live context and owned geometry.
        unsafe {
            self.at(ox, oy, s);
            self.dc.DrawGeometry(&self.g.mark, self.paint(style::WHITE), keyline, &self.g.round);
            self.dc.FillGeometry(&self.g.mark, self.paint(style::INK), None);
            self.dc.DrawGeometry(&self.g.mark, self.paint(style::INK), ink, &self.g.round);
        }
    }

    /// One glyph of the system icon font, centred in `r`.
    pub fn glyph(&self, g: &Gfx, code: char, r: Rect, size: f32, c: Rgba) {
        if let Ok(t) = g.text(&code.to_string(), style::icon(size), r.w.max(size * 2.), false) {
            self.text(&t, r.x + (r.w - t.w) / 2., r.y + (r.h - t.h) / 2., c);
        }
    }

    /// The mark centred in a `size` DIP square.
    pub fn mark_in(&self, r: Rect, fill: Rgba) {
        let h = r.h.min(r.w * 80. / 64.);
        let s = h / (MARK_BOUNDS[3] - MARK_BOUNDS[1]);
        let cx = r.x + r.w / 2. - ((MARK_BOUNDS[0] + MARK_BOUNDS[2]) / 2. - MARK_TIP.0) * s;
        let cy = r.y + r.h / 2. - ((MARK_BOUNDS[1] + MARK_BOUNDS[3]) / 2. - MARK_TIP.1) * s;
        self.mark_at_tip(cx, cy, h, fill, None, None);
    }
}
