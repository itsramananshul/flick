import AppKit
import SwiftUI

/// Flick's floating surface (the Strip, the Card, the cursor's tag): smoked
/// glass in black and white only (brand/DESIGN.md).
///
/// Layers, back to front:
/// 1. a soft shadow, drawn only outside the shape so the glass stays clear;
/// 2. a background blur, forced dark (`NSVisualEffectView`, `.hudWindow`);
/// 3. ink tint: a monochrome gradient #2A2A2D → #0B0B0C at 76–84 %;
/// 4. a 1 px inner highlight white 14 % along the top edge;
/// 5. a hairline border white 8 %.
///
/// Reduce Transparency draws the same gradient opaque, without blur.
/// Increase Contrast brightens the border.
public struct InkSurface<S: InsettableShape>: View {
    let shape: S
    var elevation: Elevation
    @Environment(\.glassBlending) private var blending

    public enum Elevation: Sendable { case strip, card, tag }

    public init(_ shape: S, elevation: Elevation = .card) {
        self.shape = shape
        self.elevation = elevation
    }

    public var body: some View {
        let contrast = Theme.Accessibility.increaseContrast
        let solid = NSWorkspace.shared.accessibilityDisplayShouldReduceTransparency
        ZStack {
            OuterShadow(shape: shape, opacity: shadowOpacity, radius: shadowRadius, y: shadowY)
            if !solid {
                // Always active: a panel that never becomes key must not fall
                // back to the opaque inactive look.
                VisualEffectBlur(blending: blending).clipShape(shape)
            }
            shape.fill(LinearGradient(colors: [Theme.Strip.glassTop, Theme.Strip.glassBottom],
                                      startPoint: .top, endPoint: .bottom))
                .opacity(solid ? 1 : tint)
            shape.strokeBorder(contrast ? Theme.Strip.text.opacity(0.5) : Theme.Strip.line, lineWidth: 1)
            shape.strokeBorder(LinearGradient(stops: [.init(color: Theme.Strip.highlight, location: 0),
                                                      .init(color: .clear, location: highlightReach)],
                                              startPoint: .top, endPoint: .bottom), lineWidth: 1)
        }
    }

    /// Ink opacity over the blur: the Card is the most opaque so long text
    /// stays readable over any screen.
    var tint: Double {
        switch elevation {
        case .card: return Theme.Glass.cardTint
        case .strip: return Theme.Glass.stripTint
        case .tag: return Theme.Glass.tagTint
        }
    }

    /// How far down the top highlight fades out (fraction of the height).
    var highlightReach: CGFloat { elevation == .card ? 0.12 : 0.5 }
    var shadowOpacity: Double { elevation == .card ? 0.32 : 0.24 }
    var shadowRadius: CGFloat { elevation == .card ? 28 : (elevation == .tag ? 6 : 10) }
    var shadowY: CGFloat { elevation == .card ? 16 : (elevation == .tag ? 3 : 4) }
}

/// A drop shadow drawn only outside `shape`, so a translucent surface does
/// not show its own shadow through itself.
struct OuterShadow<S: Shape>: View {
    let shape: S
    let opacity: Double
    let radius: CGFloat
    let y: CGFloat

    var body: some View {
        shape.fill(Color.black)
            .shadow(color: .black.opacity(opacity), radius: radius, y: y)
            .shadow(color: .black.opacity(0.18), radius: 1.5, y: 1)
            .compositingGroup()
            .mask { Outside(shape: shape).fill(style: FillStyle(eoFill: true)) }
            .allowsHitTesting(false)
            .accessibilityHidden(true)
    }
}

/// Everything around `shape` (an even-odd cut-out), for the shadow mask.
struct Outside<S: Shape>: Shape {
    let shape: S
    func path(in rect: CGRect) -> Path {
        var p = Path(rect.insetBy(dx: -160, dy: -160))
        p.addPath(shape.path(in: rect))
        return p
    }
}

/// Where the glass takes its blur from. The live Strip blurs the screen
/// behind its window; a design stage (one window with its own backdrop)
/// blurs what is behind it in the same window, so a screenshot never holds
/// anything of the user's screen.
public enum GlassBlending: Sendable { case behindWindow, withinWindow }

private struct GlassBlendingKey: EnvironmentKey {
    static let defaultValue: GlassBlending = .behindWindow
}

extension EnvironmentValues {
    public var glassBlending: GlassBlending {
        get { self[GlassBlendingKey.self] }
        set { self[GlassBlendingKey.self] = newValue }
    }
}

/// A dark background blur.
public struct VisualEffectBlur: NSViewRepresentable {
    var blending: GlassBlending

    public init(blending: GlassBlending = .behindWindow) { self.blending = blending }

    public func makeNSView(context: Context) -> NSVisualEffectView {
        let v = NSVisualEffectView()
        v.material = .hudWindow
        v.state = .active
        v.appearance = NSAppearance(named: .darkAqua)
        v.blendingMode = blending == .behindWindow ? .behindWindow : .withinWindow
        return v
    }

    public func updateNSView(_ v: NSVisualEffectView, context: Context) {
        v.blendingMode = blending == .behindWindow ? .behindWindow : .withinWindow
    }
}
