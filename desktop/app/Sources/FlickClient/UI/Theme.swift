import AppKit
import SwiftUI

/// Flick design tokens (brand/DESIGN.md). Every colour, font, radius,
/// spring and timing used by the Strip, the Card, the cursor and the app
/// windows comes from here.
///
/// Two surfaces:
/// - `Palette` follows the system appearance: windows (onboarding,
///   settings, history), drawings.
/// - `Strip` is always ink: the Strip, the Card and the cursor's tag, like
///   a piece of hardware at the top of the screen.
public enum Theme {
    /// Light/dark colour from two hex values (alpha optional).
    static func dynamic(_ light: UInt32, _ dark: UInt32, la: CGFloat = 1, da: CGFloat = 1) -> Color {
        Color(nsColor: NSColor(name: nil) { app in
            let isDark = app.bestMatch(from: [.darkAqua, .vibrantDark, .accessibilityHighContrastDarkAqua]) != nil
            return isDark ? NSColor(hex: dark, alpha: da) : NSColor(hex: light, alpha: la)
        })
    }

    static func fixed(_ hex: UInt32, _ alpha: CGFloat = 1) -> Color { Color(nsColor: NSColor(hex: hex, alpha: alpha)) }

    /// Brand hex values, for the places that need raw numbers (contrast checks, NSColor).
    public enum Hex {
        public static let ink: UInt32 = 0x0B0B0C
        public static let paper: UInt32 = 0xFFFFFF
        public static let grey1: UInt32 = 0xF2F2F3
        public static let grey2: UInt32 = 0xE7E7E9
        public static let grey3: UInt32 = 0x9A9AA0
        public static let grey4: UInt32 = 0x6E6E73
        public static let signal: UInt32 = 0x2F6FF6
        public static let go: UInt32 = 0x34C46A
        public static let stop: UInt32 = 0xE5484D
        public static let darkLine: UInt32 = 0x2A2A2C
    }

    public enum Palette {
        // Text
        public static let ink = dynamic(Hex.ink, 0xF5F5F7)
        public static let ink2 = dynamic(0x55555A, 0xB4B4BA)
        public static let ink3 = dynamic(Hex.grey4, 0x8E8E94)
        // Surfaces
        public static let surface = dynamic(Hex.paper, 0x1C1C1E)
        public static let surfaceSunken = dynamic(Hex.grey1, 0x141416)
        public static let raised = dynamic(Hex.paper, 0x242426)
        public static let fill = dynamic(Hex.grey2, 0x2C2C2E)
        public static let hairline = dynamic(Hex.grey2, Hex.darkLine)
        public static let hairlineStrong = dynamic(0xD6D6D9, 0x3A3A3D)
        // The one accent and the two status dots
        public static let signal = dynamic(Hex.signal, 0x4C82F7)
        public static let signalSoft = dynamic(Hex.signal, 0x4C82F7, la: 0.10, da: 0.18)
        public static let go = fixed(Hex.go)
        public static let stop = fixed(Hex.stop)

        // Roles used across the app. Monochrome on purpose: blue is only
        // for focus, the active step and the cursor's landing ring.
        public static let accent = ink
        public static let accentMuted = ink2
        public static let accentSoft = dynamic(Hex.ink, 0xFFFFFF, la: 0.07, da: 0.10)
        public static let midGray = ink3
        public static let hold = ink2  // waiting, paused
        public static let cutaway = stop  // error, danger
        public static let landed = go  // done
        public static let cursor = fixed(Hex.ink)
        public static let charcoal = fixed(Hex.ink)
        public static let materialTint = dynamic(0xFFFFFF, 0x1C1C1E, la: 0.86, da: 0.9)
    }

    /// The Strip and the Card: ink in light and dark, like a piece of
    /// hardware under the menu bar. Values in brand/DESIGN.md.
    public enum Strip {
        /// The idle Strip: pure black, so it merges with the notch.
        public static let notch = fixed(0x000000)
        /// Solid ink, for anything that is not glass.
        public static let background = fixed(0x0B0B0C)
        /// Smoked glass tint: top and bottom of the monochrome gradient.
        public static let glassTop = fixed(0x2A2A2D)
        public static let glassBottom = fixed(0x0B0B0C)
        /// 1 px inner highlight along the glass's top edge.
        public static let highlight = fixed(0xFFFFFF, 0.14)
        /// A raised block on the glass (the confirmation, the answer).
        public static let raised = fixed(0xFFFFFF, 0.06)
        /// The text field on the glass.
        public static let field = fixed(0x000000, 0.28)
        public static let line = fixed(0xFFFFFF, 0.08)
        public static let lineStrong = fixed(0xFFFFFF, 0.14)
        public static let outline = fixed(0x000000, 0.35)
        public static let text = fixed(0xF5F5F7)
        public static let text2 = fixed(0xA1A1A6)
        public static let text3 = fixed(0x8A8A90)
        public static let signal = fixed(0x4C82F7)
        public static let signalGlow = fixed(0x4C82F7, 0.22)
        public static let go = fixed(Hex.go)
        public static let stop = fixed(Hex.stop)
        /// Primary pill on ink: paper with ink text.
        public static let primary = fixed(0xF5F5F7)
        public static let onPrimary = fixed(0x0B0B0C)
        public static let shadow = fixed(0x000000, 0.30)
    }

    /// Ink opacity over the background blur (brand/DESIGN.md: 72–80 %;
    /// the tag is smaller and sits on busy content, so a little more).
    public enum Glass {
        public static let stripTint = 0.62
        public static let cardTint = 0.68
        public static let tagTint = 0.74
    }

    public enum Typography {
        public static let display = Font.system(size: 26, weight: .semibold)
        public static let title = Font.system(size: 15, weight: .semibold)
        public static let headline = Font.system(size: 13, weight: .semibold)
        public static let body = Font.system(size: 13)
        public static let bubble = Font.system(size: 13.5, weight: .medium)
        public static let label = Font.system(size: 12, weight: .semibold)
        public static let callout = Font.system(size: 12)
        public static let caption = Font.system(size: 11, weight: .medium)
        public static let mono = Font.system(size: 11, design: .monospaced)
        public static let monoStrong = Font.system(size: 11, weight: .semibold, design: .monospaced)
        /// The Strip's state word.
        public static let strip = Font.system(size: 13, weight: .medium)
        /// Step numbers and shortcuts.
        public static let step = Font.system(size: 11.5, weight: .medium, design: .monospaced)
    }

    public enum Radius {
        public static let bubble: CGFloat = 14, popover: CGFloat = 20, window: CGFloat = 12, card: CGFloat = 14
        public static let field: CGFloat = 14, button: CGFloat = 999, segment: CGFloat = 999, keycap: CGFloat = 6
        /// The Card when the Strip opens.
        public static let stripCard: CGFloat = 22
    }

    public enum Space {
        public static let s4: CGFloat = 4, s6: CGFloat = 6, s8: CGFloat = 8, s12: CGFloat = 12
        public static let s16: CGFloat = 16, s20: CGFloat = 20, s24: CGFloat = 24, s32: CGFloat = 32
        public static let popoverPadding: CGFloat = 16
    }

    public enum Motion {
        public static var reduce: Bool { NSWorkspace.shared.accessibilityDisplayShouldReduceMotion }
        static func spring(_ r: Double, _ d: Double) -> Animation {
            reduce ? .easeOut(duration: 0.18) : .spring(response: r, dampingFraction: d)
        }
        public static var snappy: Animation { spring(0.28, 0.86) }
        /// The Strip opening into the Card and back (about 250 ms).
        public static var morph: Animation { spring(0.34, 0.86) }
        public static var soft: Animation { spring(0.5, 0.92) }
        public static var pop: Animation { spring(0.3, 0.78) }
    }

    public enum Duration {
        public static let micro = 0.12, fast = 0.18, base = 0.24, slow = 0.40
    }

    /// Flick's own cursor: the logo (brand/flick-mark.svg).
    public enum Cursor {
        /// Drawn size of the mark (its 100-unit view box).
        public static let size: CGFloat = 26
        /// The sail's tip in the 100-unit view box: the hot spot.
        public static let tipUnit = CGPoint(x: 24, y: 14)
        public static var tip: CGPoint { CGPoint(x: tipUnit.x / 100 * size, y: tipUnit.y / 100 * size) }
        public static func flightDuration(_ d: CGFloat) -> Double { min(max(Double(d) / 900, 0.45), 1.1) / speed.factor }

        /// How fast the cursor glides to a target (Settings > Cursor).
        public enum Speed: String, CaseIterable, Sendable {
            case slow, normal, fast
            public var factor: Double { self == .slow ? 0.65 : self == .fast ? 1.6 : 1 }
        }
        nonisolated(unsafe) public static var speed: Speed = .normal
        /// A gentle curve: the arc bows a little to one side of the straight line.
        public static func arcLift(_ d: CGFloat) -> CGFloat { min(d * 0.14, 70) }
        /// The cursor waits this long on its last target before it goes home to the Strip.
        public static let linger: Double = 2.2
        /// How long after a task ends the cursor goes home.
        public static let taskEndLinger: Double = 0.8
        /// After an action the cursor settles this far from the target, after this long.
        public static let restOffset = CGSize(width: 16, height: 18)
        public static let restDelay: Double = 0.45
    }

    public enum Accessibility {
        public static var increaseContrast: Bool { NSWorkspace.shared.accessibilityDisplayShouldIncreaseContrast }
        public static var reduceTransparency: Bool { NSWorkspace.shared.accessibilityDisplayShouldReduceTransparency }
    }
}

/// What Flick is doing. One mapping from protocol labels, in one place.
public enum FlickState: String, CaseIterable, Sendable {
    case idle, listening, thinking, working, waiting, paused, error, done

    public init(label: String) {
        switch label {
        case "Listening": self = .listening
        case "Thinking": self = .thinking
        case "Working": self = .working
        case "Paused": self = .paused
        case "Waiting for you": self = .waiting
        default: self = .idle
        }
    }

    public var word: String {
        switch self {
        case .idle: return ""
        case .listening: return "Listening"
        case .thinking: return "Thinking"
        case .working: return "Working"
        case .waiting: return "Waiting for you"
        case .paused: return "Paused"
        case .error: return "Error"
        case .done: return "Done"
        }
    }

    /// The Strip's word: "Ready" when idle.
    public var stripWord: String { self == .idle ? "Ready" : word }

    /// Status dot (windows).
    public var dot: Color {
        switch self {
        case .waiting, .listening: return Theme.Palette.signal
        case .error: return Theme.Palette.stop
        case .done: return Theme.Palette.go
        case .idle, .paused: return Theme.Palette.ink3
        default: return Theme.Palette.ink
        }
    }

    /// Status dot on the Strip (always dark).
    public var stripDot: Color {
        switch self {
        case .waiting, .listening, .thinking, .working: return Theme.Strip.signal
        case .error: return Theme.Strip.stop
        case .done: return Theme.Strip.go
        case .idle, .paused: return Theme.Strip.text3
        }
    }

    /// Something is in progress: the Strip shows Stop.
    public var busy: Bool { self == .thinking || self == .working || self == .waiting || self == .listening }
}

extension NSColor {
    convenience init(hex: UInt32, alpha: CGFloat = 1) {
        self.init(srgbRed: CGFloat((hex >> 16) & 0xFF) / 255, green: CGFloat((hex >> 8) & 0xFF) / 255,
                  blue: CGFloat(hex & 0xFF) / 255, alpha: alpha)
    }
}

/// A floating surface: flat fill, hairline, and soft layered shadows (no
/// blur, no glass). Honours Increase Contrast.
public struct FloatingSurface<S: Shape>: ViewModifier {
    let shape: S
    let material: Material
    public func body(content: Content) -> some View {
        let contrast = Theme.Accessibility.increaseContrast
        content
            .background(shape.fill(Theme.Palette.surface))
            .overlay(shape.stroke(contrast ? Theme.Palette.ink.opacity(0.4) : Theme.Palette.hairline,
                                  lineWidth: contrast ? 1 : 0.75))
            .shadow(color: .black.opacity(0.10), radius: 18, y: 10)
            .shadow(color: .black.opacity(0.06), radius: 2, y: 1)
    }
}

extension View {
    public func floatingSurface<S: Shape>(_ shape: S, material: Material = .ultraThinMaterial) -> some View {
        modifier(FloatingSurface(shape: shape, material: material))
    }
}
