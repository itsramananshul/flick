import AppKit
import SwiftUI

/// A confirmation inside the Card: what Flick wants to do, a countdown that
/// ends in "no", and two buttons, `Cancel` (the default, Esc) and `Do it`.
///
/// `Do it` has no keyboard shortcut: a Return still on its way from the
/// agent's own typed line must never approve. The Card's window drops input
/// Flick posted (`StripPanel.sendEvent`), and `FlickModel.answerConfirm`
/// ignores an approval in the first half second.
public struct ConfirmBar: View {
    public let summary: String
    public let remaining: Double
    public let total: Double
    public var hovering = false
    public var onApprove: (FlickModel.ConfirmSource) -> Void
    public var onCancel: () -> Void

    public init(summary: String, remaining: Double, total: Double, hovering: Bool = false,
                onApprove: @escaping (FlickModel.ConfirmSource) -> Void, onCancel: @escaping () -> Void)
    {
        self.summary = summary
        self.remaining = remaining
        self.total = total
        self.hovering = hovering
        self.onApprove = onApprove
        self.onCancel = onCancel
    }

    public var body: some View {
        let secs = Int(remaining.rounded(.up))
        VStack(alignment: .leading, spacing: 12) {
            HStack(alignment: .top, spacing: 12) {
                VStack(alignment: .leading, spacing: 3) {
                    Text("Flick wants to").font(.system(size: 11.5, weight: .medium)).foregroundStyle(Theme.Strip.text2)
                    Text(summary).font(.system(size: 15, weight: .semibold)).foregroundStyle(Theme.Strip.text)
                        .lineLimit(3).fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 8)
                CountdownRing(remaining: remaining, total: total, paused: hovering)
            }
            HStack(spacing: 8) {
                Button("Cancel", action: onCancel)
                    .buttonStyle(CardButtonStyle(kind: .primary))
                    .keyboardShortcut(.cancelAction)
                // No Return shortcut: see the type's comment. Esc still cancels.
                Button("Do it") { onApprove(Self.buttonSource()) }
                    .buttonStyle(CardButtonStyle(kind: .secondary))
            }
            Text(hovering ? "Paused while you decide." : "Cancels by itself in \(secs) s.")
                .font(.system(size: 11)).foregroundStyle(Theme.Strip.text3)
                .contentTransition(.numericText())
        }
        .padding(14)
        .background(RoundedRectangle(cornerRadius: 16, style: .continuous).fill(Theme.Strip.raised))
        .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).strokeBorder(Theme.Strip.lineStrong, lineWidth: 0.75))
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Flick wants to \(summary.lowercased()). Cancels in \(secs) seconds")
        .accessibilityAction(named: "Cancel", onCancel)
        .accessibilityAction(named: "Do it") { onApprove(.accessibility) }
    }

    /// A click, or a key on the focused button (full keyboard access).
    static func buttonSource() -> FlickModel.ConfirmSource {
        switch (NSApp as NSApplication?)?.currentEvent?.type {
        case .keyDown?, .keyUp?: return .key
        default: return .click
        }
    }
}

/// The confirmation as one line inside the island: what Flick wants to do,
/// the countdown, Cancel (Esc) and Do it (a click only, never Return).
public struct ConfirmLine: View {
    public let summary: String
    public let remaining: Double
    public let total: Double
    public var hovering = false
    public var onApprove: (FlickModel.ConfirmSource) -> Void
    public var onCancel: () -> Void

    public init(summary: String, remaining: Double, total: Double, hovering: Bool = false,
                onApprove: @escaping (FlickModel.ConfirmSource) -> Void, onCancel: @escaping () -> Void)
    {
        self.summary = summary
        self.remaining = remaining
        self.total = total
        self.hovering = hovering
        self.onApprove = onApprove
        self.onCancel = onCancel
    }

    public var body: some View {
        let secs = Int(remaining.rounded(.up))
        HStack(spacing: 10) {
            CountdownRing(remaining: remaining, total: total, paused: hovering, size: 20)
            Text(summary + "?").font(.system(size: 13.5, weight: .semibold)).foregroundStyle(Theme.Strip.text)
                .lineLimit(1).truncationMode(.tail)
                .layoutPriority(1)
            Spacer(minLength: 6)
            Button("Cancel", action: onCancel)
                .buttonStyle(CardButtonStyle(kind: .primary, height: 26, compact: true))
                .keyboardShortcut(.cancelAction)
            // No Return shortcut: Return must never approve a risky step. Esc still cancels.
            Button("Do it") { onApprove(ConfirmBar.buttonSource()) }
                .buttonStyle(CardButtonStyle(kind: .secondary, height: 26, compact: true))
        }
        .fixedSize(horizontal: false, vertical: true)
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Flick wants to \(summary.lowercased()). Cancels in \(secs) seconds")
        .accessibilityAction(named: "Cancel", onCancel)
        .accessibilityAction(named: "Do it") { onApprove(.accessibility) }
    }
}

/// Seconds left, as a thin ring around a mono number.
public struct CountdownRing: View {
    let remaining: Double
    let total: Double
    var paused = false
    var size: CGFloat = 30

    public init(remaining: Double, total: Double, paused: Bool = false, size: CGFloat = 30) {
        self.remaining = remaining
        self.total = total
        self.paused = paused
        self.size = size
    }

    public var body: some View {
        ZStack {
            Circle().stroke(Theme.Strip.lineStrong, lineWidth: 2)
            Circle().trim(from: 0, to: total > 0 ? max(0, min(1, remaining / total)) : 0)
                .stroke(paused ? Theme.Strip.text3 : Theme.Strip.signal, style: StrokeStyle(lineWidth: 2, lineCap: .round))
                .rotationEffect(.degrees(-90))
            Text("\(Int(remaining.rounded(.up)))").font(.system(size: size * 0.4, weight: .semibold, design: .monospaced))
                .foregroundStyle(Theme.Strip.text)
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }
}

/// Pill buttons on the ink Card.
public struct CardButtonStyle: ButtonStyle {
    public enum Kind { case primary, secondary, quiet }
    public var kind: Kind
    public var height: CGFloat = 32
    /// Hug the title instead of filling the row.
    public var compact = false
    public init(kind: Kind, height: CGFloat = 32, compact: Bool = false) {
        self.kind = kind
        self.height = height
        self.compact = compact
    }
    public func makeBody(configuration: Configuration) -> some View {
        let fill: Color, text: Color
        switch kind {
        case .primary: (fill, text) = (Theme.Strip.primary, Theme.Strip.onPrimary)
        case .secondary: (fill, text) = (Color.white.opacity(0.09), Theme.Strip.text)
        case .quiet: (fill, text) = (Color.clear, Theme.Strip.text2)
        }
        return configuration.label
            .font(.system(size: 13, weight: .semibold))
            .foregroundStyle(text)
            .padding(.horizontal, compact ? 13 : 16)
            .frame(maxWidth: kind == .quiet || compact ? nil : .infinity)
            .frame(height: height)
            .background(Capsule(style: .continuous).fill(fill))
            .overlay(Capsule(style: .continuous).stroke(kind == .secondary ? Theme.Strip.lineStrong : .clear, lineWidth: 0.75))
            .shadow(color: kind == .primary ? Theme.Strip.shadow : .clear, radius: 4, y: 2)
            .opacity(configuration.isPressed ? 0.75 : 1)
            .scaleEffect(configuration.isPressed ? 0.98 : 1)
            .animation(.easeOut(duration: 0.12), value: configuration.isPressed)
            .contentShape(Capsule())
    }
}
