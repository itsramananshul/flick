import FlickClient
import FlickCore
import SwiftUI

typealias P = Theme.Palette
typealias T = Theme.Typography

/// A key or shortcut, in the system monospace.
struct Keycap: View {
    let text: String
    var lit = false
    var onInk = false
    var body: some View {
        Text(text)
            .font(.system(size: 11, weight: .medium, design: .monospaced))
            .foregroundStyle(onInk ? Theme.Strip.text2 : P.ink2)
            .padding(.horizontal, 6)
            .frame(height: 20)
            .background(RoundedRectangle(cornerRadius: Theme.Radius.keycap, style: .continuous)
                .fill(onInk ? Theme.Strip.raised : P.surfaceSunken))
            .overlay(RoundedRectangle(cornerRadius: Theme.Radius.keycap, style: .continuous)
                .stroke(lit ? P.signal : (onInk ? Theme.Strip.lineStrong : P.hairlineStrong), lineWidth: lit ? 1.5 : 0.75))
    }
}

/// Guide | Background | Drive | Dry run, as a capsule track (windows).
struct ModeSegments: View {
    @Binding var mode: InputMode
    var driveAllowed: Bool
    var body: some View {
        HStack(spacing: 2) {
            ForEach(InputMode.flickOrder, id: \.self) { m in
                let disabled = m == .drive && !driveAllowed
                Button { if !disabled { mode = m } } label: {
                    Text(m.title)
                        .font(.system(size: 12, weight: mode == m ? .semibold : .regular))
                        .foregroundStyle(disabled ? P.ink3 : (mode == m ? P.ink : P.ink2))
                        .frame(maxWidth: .infinity)
                        .frame(height: 26)
                        .background {
                            if mode == m {
                                Capsule(style: .continuous).fill(P.raised)
                                    .shadow(color: .black.opacity(0.10), radius: 2, y: 1)
                                    .overlay(Capsule(style: .continuous).stroke(P.hairline, lineWidth: 0.5))
                            }
                        }
                        .contentShape(Capsule())
                }
                .buttonStyle(.plain)
                .help(disabled ? "Turn on Allow Drive in Settings first" : m.note)
                .accessibilityLabel(m.title)
                .accessibilityAddTraits(mode == m ? .isSelected : [])
            }
        }
        .padding(2)
        .background(Capsule(style: .continuous).fill(P.surfaceSunken))
        .overlay(Capsule(style: .continuous).stroke(P.hairline, lineWidth: 0.5))
        .animation(Theme.Motion.snappy, value: mode)
    }
}

extension InputMode {
    /// The order people meet them in: safest first.
    static let flickOrder: [InputMode] = [.guide, .background, .drive, .dryRun]

    var title: String {
        switch self {
        case .dryRun: return "Dry run"
        case .background: return "Background"
        case .drive: return "Drive"
        case .guide: return "Guide"
        }
    }
    var note: String {
        switch self {
        case .dryRun: return "Shows what it would do. Nothing is clicked."
        case .background: return "Acts in your apps while you keep working. Your pointer stays put."
        case .drive: return "Uses your real mouse and keyboard. Move to take over."
        case .guide: return "Explains, points and draws. You do the clicking; it never acts."
        }
    }
    var symbol: String {
        switch self {
        case .dryRun: return "eye"
        case .background: return "square.stack.3d.up"
        case .drive: return "cursorarrow.motionlines"
        case .guide: return "hand.point.up.left"
        }
    }
}

/// 16 pt status glyph for a step or task.
struct StepGlyph: View {
    let status: Step.Status
    var time: Double = 0
    var body: some View {
        ZStack {
            switch status {
            case .done:
                Circle().fill(P.accentSoft)
                Image(systemName: "checkmark").font(.system(size: 7.5, weight: .bold)).foregroundStyle(P.ink)
            case .active:
                Circle().fill(P.signalSoft)
                Circle().fill(P.signal).frame(width: 6, height: 6)
                    .opacity(Theme.Motion.reduce ? 1 : 0.55 + 0.45 * cos(time * 4))
            case .waiting:
                Circle().stroke(P.signal, lineWidth: 1.6).padding(2)
            case .todo:
                Circle().stroke(P.ink3.opacity(0.7), lineWidth: 1).padding(2)
            case .failed:
                Circle().fill(P.stop.opacity(0.14))
                Image(systemName: "xmark").font(.system(size: 7, weight: .bold)).foregroundStyle(P.stop)
            }
        }
        .frame(width: 16, height: 16)
        .accessibilityHidden(true)
    }
}

struct SectionHeader: View {
    let text: String
    var trailing: AnyView? = nil
    var body: some View {
        HStack {
            Text(text).font(.system(size: 11, weight: .semibold)).foregroundStyle(P.ink3)
            Spacer()
            trailing
        }
    }
}

struct PrimaryButton: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.system(size: 12.5, weight: .semibold))
            .foregroundStyle(P.surface)
            .padding(.horizontal, 14)
            .frame(height: 28)
            .background(Capsule(style: .continuous).fill(P.ink.opacity(configuration.isPressed ? 0.8 : 1)))
            .shadow(color: .black.opacity(0.12), radius: 3, y: 1.5)
            .contentShape(Capsule())
    }
}

struct SecondaryButton: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.system(size: 12.5, weight: .medium))
            .foregroundStyle(P.ink)
            .padding(.horizontal, 14)
            .frame(height: 28)
            .background(Capsule(style: .continuous).fill(P.raised))
            .overlay(Capsule(style: .continuous).stroke(P.hairlineStrong, lineWidth: 0.75))
            .shadow(color: .black.opacity(0.04), radius: 1, y: 0.5)
            .opacity(configuration.isPressed ? 0.7 : 1)
            .contentShape(Capsule())
    }
}

struct LinkButton: ButtonStyle {
    var color: Color = P.ink2
    func makeBody(configuration: Configuration) -> some View {
        configuration.label.font(T.callout).foregroundStyle(color).opacity(configuration.isPressed ? 0.6 : 1)
            .contentShape(Rectangle())
    }
}

/// Monochrome switch in every window state (the system switch greys out
/// in inactive windows, which reads as "off").
struct FlickSwitch: ToggleStyle {
    func makeBody(configuration: Configuration) -> some View {
        HStack {
            configuration.label
            Spacer()
            Button { configuration.isOn.toggle() } label: {
                ZStack(alignment: configuration.isOn ? .trailing : .leading) {
                    Capsule().fill(configuration.isOn ? P.ink : P.fill).frame(width: 34, height: 20)
                    Circle().fill(configuration.isOn ? P.surface : Color.white)
                        .shadow(color: .black.opacity(0.22), radius: 1.2, y: 0.6).frame(width: 16, height: 16).padding(2)
                }
                .animation(Theme.Motion.snappy, value: configuration.isOn)
            }
            .buttonStyle(.plain)
        }
        .accessibilityRepresentation {
            Toggle(isOn: configuration.$isOn) { configuration.label }
                .toggleStyle(.switch)
        }
    }
}

struct FormHeader: View {
    let text: String
    init(_ text: String) { self.text = text }
    var body: some View { Text(text).font(.system(size: 11, weight: .semibold)).foregroundStyle(P.ink3) }
}

/// A grouped block in a window: paper on the sunken page, hairline, 14 pt corners.
struct Panel<Content: View>: View {
    var padding: CGFloat = 14
    @ViewBuilder var content: Content
    var body: some View {
        VStack(alignment: .leading, spacing: 0) { content }
            .padding(padding)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(RoundedRectangle(cornerRadius: Theme.Radius.card, style: .continuous).fill(P.raised))
            .overlay(RoundedRectangle(cornerRadius: Theme.Radius.card, style: .continuous).stroke(P.hairline, lineWidth: 0.75))
    }
}

func formatDuration(_ s: Double) -> String {
    if s < 10 { return String(format: "%.1f s", s) }
    if s < 60 { return String(format: "%.0f s", s) }
    if s < 3600 { return String(format: "%.0f min", s / 60) }
    return String(format: "%.0f h", s / 3600)
}
