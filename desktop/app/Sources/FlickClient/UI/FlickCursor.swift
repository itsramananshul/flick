import AppKit
import SwiftUI

/// The Flick mark, the "curved sail" (assets/flick-mark.svg), as a shape in
/// a 100 x 100 view box scaled to the rect. The tip at (24, 14) is the hot spot.
public struct FlickMarkShape: Shape {
    public init() {}
    public func path(in rect: CGRect) -> Path {
        let k = min(rect.width, rect.height) / 100
        func p(_ x: CGFloat, _ y: CGFloat) -> CGPoint { CGPoint(x: rect.minX + x * k, y: rect.minY + y * k) }
        var path = Path()
        path.move(to: p(24, 14))
        path.addCurve(to: p(82, 56), control1: p(50, 26), control2: p(70, 40))
        path.addCurve(to: p(56, 62), control1: p(70, 56), control2: p(62, 58))
        path.addCurve(to: p(44, 88), control1: p(52, 70), control2: p(48, 78))
        path.addCurve(to: p(24, 14), control1: p(36, 64), control2: p(30, 40))
        path.closeSubpath()
        return path
    }
}

/// The mark drawn the brand way: fill plus a 6-unit stroke with round
/// joins, so the sail's corners read soft at small sizes.
public struct FlickMark: View {
    public var size: CGFloat
    public var color: Color
    public init(size: CGFloat = 16, color: Color = Theme.Palette.ink) {
        self.size = size
        self.color = color
    }
    public var body: some View {
        ZStack {
            FlickMarkShape().fill(color)
            FlickMarkShape().stroke(color, style: StrokeStyle(lineWidth: size * 0.06, lineJoin: .round))
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }
}

/// Flick's on-screen cursor: the mark in ink with a thin white outline (so
/// it reads on dark screens) and a soft shadow. No glow, no colour.
public struct FlickCursorView: View {
    public var size: CGFloat
    public init(size: CGFloat = Theme.Cursor.size) { self.size = size }

    public var body: some View {
        let contrast = Theme.Accessibility.increaseContrast
        ZStack {
            // Outline first, wide, so the ink sits inside a white keyline.
            FlickMarkShape().stroke(Color.white, style: StrokeStyle(lineWidth: size * (contrast ? 0.16 : 0.12), lineJoin: .round))
            FlickMarkShape().fill(Theme.Palette.cursor)
            FlickMarkShape().stroke(Theme.Palette.cursor, style: StrokeStyle(lineWidth: size * 0.06, lineJoin: .round))
        }
        .frame(width: size, height: size)
        .compositingGroup()
        .shadow(color: .black.opacity(0.28), radius: 3, x: 0, y: 2)
        .shadow(color: .black.opacity(0.12), radius: 10, x: 0, y: 6)
        .accessibilityHidden(true)
    }
}

/// Where the cursor lands: one blue ring that opens and fades (0.6 s).
public struct LandingRing: View {
    public let progress: Double  // 0...1
    public init(progress: Double) { self.progress = progress }
    public var body: some View {
        let k = min(max(progress, 0), 1)
        let eased = 1 - pow(1 - k, 3)
        Circle()
            .stroke(Theme.Palette.signal, lineWidth: 2 - 1.2 * k)
            .frame(width: 34, height: 34)
            .scaleEffect(0.35 + 0.9 * eased)
            .opacity(0.9 * (1 - k))
            .accessibilityHidden(true)
    }
}

/// The small black tag next to the pointing cursor ("Search", "Right here").
public struct CursorTag: View {
    public let text: String
    public init(text: String) { self.text = text }
    public var body: some View {
        Text(text)
            .font(.system(size: 12, weight: .medium))
            .foregroundStyle(Theme.Strip.text)
            .lineLimit(1)
            .padding(.horizontal, 10)
            .frame(height: 24)
        .background(InkSurface(Capsule(style: .continuous), elevation: .tag))
        .fixedSize()
        .accessibilityHidden(true)
    }
}
