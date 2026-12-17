//! Windows.UI.Composition on plain Win32 windows. Each Flick window is a
//! window with no redirection bitmap and a composition tree: the compositor
//! draws it (shadows, rounded clips, an optional blurred backdrop, spring
//! motion set from the UI thread), and DWM blends it with the desktop.

use super::{
    gfx::{Drawing, Gfx, ui_color},
    style::Rgba,
};
use windows::{
    System::DispatcherQueueController,
    UI::Composition::{
        CompositionColorBrush, CompositionColorGradientStop, CompositionRoundedRectangleGeometry, ContainerVisual, Desktop::DesktopWindowTarget,
        DropShadow, ShapeVisual, SpriteVisual, Visual,
    },
    Win32::{
        Foundation::HWND,
        Graphics::Dwm::{DWMWINDOWATTRIBUTE, DwmSetWindowAttribute},
        System::{
            Com::{COINIT_APARTMENTTHREADED, CoInitializeEx},
            WinRT::{
                Composition::ICompositorDesktopInterop, CreateDispatcherQueueController, DQTAT_COM_NONE,
                DQTYPE_THREAD_CURRENT, DispatcherQueueOptions,
            },
        },
    },
    core::{Interface, Result},
};
use windows_numerics::{Vector2, Vector3};

/// COM (single-threaded) and a DispatcherQueue on the UI thread, which the
/// compositor needs. Keep the controller for the life of the app.
pub fn ui_thread() -> Result<DispatcherQueueController> {
    // SAFETY: once, on the UI thread, before any composition object.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        CreateDispatcherQueueController(DispatcherQueueOptions {
            dwSize: size_of::<DispatcherQueueOptions>() as u32,
            threadType: DQTYPE_THREAD_CURRENT,
            apartmentType: DQTAT_COM_NONE,
        })
    }
}

/// A window's composition tree.
pub struct Host {
    _target: DesktopWindowTarget,
    pub root: ContainerVisual,
}

impl Host {
    pub fn new(g: &Gfx, hwnd: HWND) -> Result<Self> {
        // SAFETY: the window outlives the target (both live in the app).
        let target = unsafe { g.comp.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(hwnd, true)? };
        let root = g.comp.CreateContainerVisual()?;
        target.SetRoot(&root)?;
        Ok(Self { _target: target, root })
    }

    pub fn add(&self, v: &impl Interface) -> Result<()> {
        self.root.Children()?.InsertAtTop(&v.cast::<Visual>()?)
    }
}

/// Lets the window's visuals use the blurred desktop behind it
/// (`CreateHostBackdropBrush`). Windows 11.
pub fn allow_backdrop(hwnd: HWND) {
    const DWMWA_USE_HOSTBACKDROPBRUSH: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(17);
    let on: i32 = 1;
    // SAFETY: a 4-byte BOOL for a live window; failure leaves the fallback fill.
    let _ = unsafe { DwmSetWindowAttribute(hwnd, DWMWA_USE_HOSTBACKDROPBRUSH, (&on as *const i32).cast(), 4) };
}

pub fn v2(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}

pub fn v3(x: f32, y: f32) -> Vector3 {
    Vector3 { X: x, Y: y, Z: 0. }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PanelLook {
    /// Fill, top to bottom (a vertical gradient; equal for a flat fill).
    pub fill: Rgba,
    pub fill_bottom: Rgba,
    pub border: Rgba,
    /// A 1px inner line along the top edge, fading out downwards.
    pub highlight: Rgba,
    /// Where the highlight has faded out, as a share of the height.
    pub highlight_reach: f32,
    pub shadow: Rgba,
    /// Shadow blur and drop, in DIPs.
    pub shadow_blur: f32,
    pub shadow_y: f32,
    /// The blurred desktop and the dark acrylic veil over it.
    pub backdrop: bool,
}

impl PanelLook {
    /// Smoked glass (brand/DESIGN.md) at tint `tint`.
    pub fn glass(tint: f32, reach: f32, shadow: super::style::Shadow) -> Self {
        use super::style as s;
        Self {
            fill: s::TINT_TOP.alpha(tint),
            fill_bottom: s::TINT_BOTTOM.alpha(tint),
            border: s::RIM,
            highlight: s::HIGHLIGHT,
            highlight_reach: reach,
            shadow: shadow.color,
            shadow_blur: shadow.blur,
            shadow_y: shadow.y,
            backdrop: s::GLASS_BACKDROP,
        }
    }

    /// One flat colour, no rim, no shadow.
    pub fn solid(fill: Rgba, shadow: super::style::Shadow) -> Self {
        let clear = Rgba { r: 0., g: 0., b: 0., a: 0. };
        Self {
            fill,
            fill_bottom: fill,
            border: clear,
            highlight: clear,
            highlight_reach: 0.5,
            shadow: shadow.color,
            shadow_blur: shadow.blur,
            shadow_y: shadow.y,
            backdrop: false,
        }
    }
}

/// A rounded panel, back to front: drop shadow, optional blurred backdrop
/// (the desktop behind the window), a vertical gradient fill, Direct2D
/// content, a top inner highlight and a hairline border. Everything but the
/// shadow is clipped to one rounded rectangle.
pub struct Panel {
    pub root: ContainerVisual,
    /// Casts the shadow through a rounded-rectangle mask; draws nothing itself.
    caster: SpriteVisual,
    shadow: DropShadow,
    mask: Drawing,
    mask_key: (i32, i32, i32),
    body: ContainerVisual,
    clip_geo: CompositionRoundedRectangleGeometry,
    layers: Vec<SpriteVisual>,
    /// The backdrop and the veil, shown only for glass.
    behind: Vec<SpriteVisual>,
    fill_stops: [CompositionColorGradientStop; 2],
    glow_stops: [CompositionColorGradientStop; 2],
    border_brush: CompositionColorBrush,
    look: PanelLook,
    lines: ShapeVisual,
    border_geo: CompositionRoundedRectangleGeometry,
    highlight_geo: CompositionRoundedRectangleGeometry,
    pub content: SpriteVisual,
    pub drawing: Drawing,
    look_blur: f32,
    look_y: f32,
}

impl Panel {
    pub fn new(g: &Gfx, look: &PanelLook) -> Result<Self> {
        let c = &g.comp;
        let color = |x: Rgba| -> Result<CompositionColorBrush> { c.CreateColorBrushWithColor(ui_color(x)) };
        let root = c.CreateContainerVisual()?;

        let shadow = c.CreateDropShadow()?;
        shadow.SetColor(ui_color(Rgba { a: 1., ..look.shadow }))?;
        shadow.SetOpacity(look.shadow.a)?;
        let mask = g.drawing(1, 1)?;
        shadow.SetMask(&mask.brush)?;
        let caster = c.CreateSpriteVisual()?;
        caster.SetShadow(&shadow)?;
        root.Children()?.InsertAtTop(&caster)?;

        let body = c.CreateContainerVisual()?;
        let clip_geo = c.CreateRoundedRectangleGeometry()?;
        body.SetClip(&c.CreateGeometricClipWithGeometry(&clip_geo)?)?;
        let mut layers = Vec::new();
        let mut behind = Vec::new();
        // The blurred desktop (Windows 11), then the dark acrylic veil.
        if let Ok(brush) = c.CreateHostBackdropBrush() {
            let backdrop = c.CreateSpriteVisual()?;
            backdrop.SetBrush(&brush)?;
            layers.push(backdrop.clone());
            behind.push(backdrop);
        }
        let veil = c.CreateSpriteVisual()?;
        veil.SetBrush(&color(super::style::MATERIAL)?)?;
        layers.push(veil.clone());
        behind.push(veil);
        let fill = c.CreateLinearGradientBrush()?;
        fill.SetStartPoint(v2(0., 0.))?;
        fill.SetEndPoint(v2(0., 1.))?;
        let fill_stops = [
            c.CreateColorGradientStopWithOffsetAndColor(0., ui_color(look.fill))?,
            c.CreateColorGradientStopWithOffsetAndColor(1., ui_color(look.fill_bottom))?,
        ];
        for st in &fill_stops {
            fill.ColorStops()?.Append(st)?;
        }
        let tint = c.CreateSpriteVisual()?;
        tint.SetBrush(&fill)?;
        layers.push(tint);
        let drawing = g.drawing(1, 1)?;
        let content = c.CreateSpriteVisual()?;
        content.SetBrush(&drawing.brush)?;
        for v in &layers {
            body.Children()?.InsertAtTop(v)?;
        }
        body.Children()?.InsertAtTop(&content)?;
        root.Children()?.InsertAtTop(&body)?;

        // Hairline border, then the top highlight: the same rounded outline
        // stroked with white that fades out a little way down.
        let lines = c.CreateShapeVisual()?;
        let border_geo = c.CreateRoundedRectangleGeometry()?;
        let border = c.CreateSpriteShapeWithGeometry(&border_geo)?;
        let border_brush = color(look.border)?;
        border.SetStrokeBrush(&border_brush)?;
        border.SetStrokeThickness(1.)?;
        lines.Shapes()?.Append(&border)?;
        let highlight_geo = c.CreateRoundedRectangleGeometry()?;
        let glow = c.CreateLinearGradientBrush()?;
        glow.SetStartPoint(v2(0., 0.))?;
        glow.SetEndPoint(v2(0., 1.))?;
        let fade = Rgba { a: 0., ..look.highlight };
        let glow_stops = [
            c.CreateColorGradientStopWithOffsetAndColor(0., ui_color(look.highlight))?,
            c.CreateColorGradientStopWithOffsetAndColor(look.highlight_reach, ui_color(fade))?,
        ];
        for st in &glow_stops {
            glow.ColorStops()?.Append(st)?;
        }
        let highlight = c.CreateSpriteShapeWithGeometry(&highlight_geo)?;
        highlight.SetStrokeBrush(&glow)?;
        highlight.SetStrokeThickness(1.)?;
        lines.Shapes()?.Append(&highlight)?;
        root.Children()?.InsertAtTop(&lines)?;

        let mut panel = Self {
            root,
            caster,
            shadow,
            mask,
            mask_key: (0, 0, 0),
            body,
            clip_geo,
            layers,
            behind,
            fill_stops,
            glow_stops,
            border_brush,
            look: *look,
            lines,
            border_geo,
            highlight_geo,
            content,
            drawing,
            look_blur: look.shadow_blur,
            look_y: look.shadow_y,
        };
        panel.look.backdrop = !look.backdrop;
        panel.set_look(look)?;
        Ok(panel)
    }

    /// Change the colours (the island: solid black at rest, glass open).
    pub fn set_look(&mut self, look: &PanelLook) -> Result<()> {
        if *look == self.look {
            return Ok(());
        }
        self.fill_stops[0].SetColor(ui_color(look.fill))?;
        self.fill_stops[1].SetColor(ui_color(look.fill_bottom))?;
        self.glow_stops[0].SetColor(ui_color(look.highlight))?;
        self.glow_stops[1].SetColor(ui_color(Rgba { a: 0., ..look.highlight }))?;
        self.glow_stops[1].SetOffset(look.highlight_reach)?;
        self.border_brush.SetColor(ui_color(look.border))?;
        for v in &self.behind {
            v.SetOpacity(if look.backdrop { 1. } else { 0. })?;
        }
        self.shadow.SetColor(ui_color(Rgba { a: 1., ..look.shadow }))?;
        self.shadow.SetOpacity(look.shadow.a)?;
        self.look_blur = look.shadow_blur;
        self.look_y = look.shadow_y;
        self.look = *look;
        Ok(())
    }

    /// Place the panel, in pixels, inside its window.
    pub fn place(&mut self, g: &Gfx, x: f32, y: f32, w: f32, h: f32, radius: f32, scale: f32) -> Result<()> {
        let size = v2(w, h);
        let corner = v2(radius, radius);
        self.root.SetOffset(v3(x.round(), y.round()))?;
        for v in [&self.caster.cast::<Visual>()?, &self.body.cast()?, &self.lines.cast()?] {
            v.SetSize(size)?;
        }
        // The shadow's shape: the panel's rounded rectangle, redrawn when the
        // size changes.
        let key = (w.round() as i32, h.round() as i32, radius.round() as i32);
        if key != self.mask_key {
            self.mask_key = key;
            self.mask.resize(key.0, key.1)?;
            let (dw, dh, r) = (w / scale, h / scale, radius / scale);
            self.mask.draw(g, scale, |cv| {
                cv.fill_round(super::gfx::Rect::new(0., 0., dw, dh), r, Rgba { r: 1., g: 1., b: 1., a: 1. });
                Ok(())
            })?;
        }
        self.shadow.SetBlurRadius(self.look_blur * scale)?;
        self.shadow.SetOffset(v3(0., self.look_y * scale))?;
        self.clip_geo.SetSize(size)?;
        self.clip_geo.SetCornerRadius(corner)?;
        // Border on the outer pixel, highlight one pixel in.
        for (geo, inset) in [(&self.border_geo, 0.5), (&self.highlight_geo, 1.5)] {
            geo.SetOffset(v2(inset, inset))?;
            geo.SetSize(v2((w - 2. * inset).max(0.), (h - 2. * inset).max(0.)))?;
            geo.SetCornerRadius(v2((radius - inset).max(0.), (radius - inset).max(0.)))?;
        }
        for v in &self.layers {
            v.SetSize(size)?;
        }
        self.content.SetSize(v2(self.drawing.w as f32, self.drawing.h as f32))?;
        Ok(())
    }

}