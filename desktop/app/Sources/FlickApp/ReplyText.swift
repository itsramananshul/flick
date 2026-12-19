import AppKit
import FlickClient
import SwiftUI

struct ReplyFrameKey: PreferenceKey {
    static var defaultValue: CGRect = .null
    static func reduce(value: inout CGRect, nextValue: () -> CGRect) {
        // The spacer below the reply contributes the default rectangle.
        let next = nextValue()
        if !next.isNull { value = next }
    }
}

enum ReplyLayout {
    static func width(_ text: String, fontSize: CGFloat, screen: CGFloat) -> CGFloat {
        let font = NSFont.systemFont(ofSize: fontSize)
        let longest = text.split(whereSeparator: \.isNewline)
            .map { (String($0) as NSString).size(withAttributes: [.font: font]).width }.max() ?? 0
        return min(560, screen - 24, ceil(longest) + 48)
    }

    /// The most the text may take: whole lines only, so none is cut in half.
    static func height(screen: CGFloat, line: CGFloat, spacing: CGFloat) -> CGFloat {
        let room = min(StripMetrics.cardMaxHeight, screen * 0.6) - 35
        return max(1, ((room + spacing) / (line + spacing)).rounded(.down)) * (line + spacing) - spacing
    }

    /// The height of one line as the system lays it out.
    static func line(fontSize: CGFloat) -> CGFloat {
        NSHostingView(rootView: Text(verbatim: "Ay").font(.system(size: fontSize)).fixedSize()).fittingSize.height
    }
}

private struct ReplyPosition: PreferenceKey {
    static var defaultValue: CGRect = .zero
    static func reduce(value: inout CGRect, nextValue: () -> CGRect) {
        let next = nextValue()  // the scroll view's own parts add empty ones
        if next.height > 0 { value = next }
    }
}

/// Always in sight beside a text that goes on: the system's own hides.
struct ReplyScrollBar: View {
    let content: CGRect
    var body: some View {
        GeometryReader { g in
            let h = g.size.height, all = max(content.height, 1)
            if all > h + 1 {
                let knob = max(24, h * h / all)
                let at = min(max(-content.minY / (all - h), 0), 1)
                ZStack(alignment: .top) {
                    Capsule().fill(.white.opacity(0.10))
                    Capsule().fill(.white.opacity(0.45)).frame(height: knob).offset(y: (h - knob) * at)
                }
            }
        }
        .frame(width: 4)
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}

struct ReplyText: View {
    let text: String
    let screen: CGSize
    var scrolled: () -> Void
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.accessibilityReduceTransparency) private var solid
    @ScaledMetric(relativeTo: .body) private var size: CGFloat = 16.5
    @ViewState private var shown = ""
    private var width: CGFloat { ReplyLayout.width(text, fontSize: size, screen: screen.width) }
    private var spacing: CGFloat { size * 0.31 }
    @ViewState private var position = CGRect.zero

    private var words: some View {
        let complete = reduceMotion || shown == text
        let visible = complete ? text : shown
        // Reserve the rest of the sentence so previously revealed words
        // stay on their lines. Only the finished text is selectable.
        let line = complete ? Text(verbatim: text) :
            Text(verbatim: visible) + Text(verbatim: "▏") +
            Text(verbatim: String(text.dropFirst(visible.count))).foregroundColor(.clear)
        return line.font(.system(size: size, weight: .regular))
            .foregroundStyle(Color(red: 245/255, green: 245/255, blue: 247/255))
            .lineSpacing(spacing)
            .lineLimit(nil)
            .textSelection(.enabled)
            .allowsHitTesting(complete)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
            .accessibilityLabel(Text(verbatim: text))
    }

    var body: some View {
        let outline = RoundedRectangle(cornerRadius: 18, style: .continuous)
        ViewThatFits(in: .vertical) {
            words
            ScrollView(showsIndicators: false) {
                words.background(GeometryReader { g in
                    Color.clear.preference(key: ReplyPosition.self, value: g.frame(in: .named("reply")))
                })
            }
            .coordinateSpace(name: "reply")
            .onPreferenceChange(ReplyPosition.self) { position = $0; scrolled() }
            .overlay(alignment: .trailing) { ReplyScrollBar(content: position).offset(x: 14) }
        }
        .frame(maxHeight: ReplyLayout.height(screen: screen.height, line: ReplyLayout.line(fontSize: size), spacing: spacing))
        .fixedSize(horizontal: false, vertical: true)
        .padding(.horizontal, 22).padding(.top, 17).padding(.bottom, 18)
        .frame(width: width)
        .background {
            ZStack {
                if !solid { VisualEffectBlur().clipShape(outline) }
                outline.fill(Color(red: 24/255, green: 24/255, blue: 26/255).opacity(solid ? 1 : 0.84))
                outline.strokeBorder(.white.opacity(0.12), lineWidth: 0.5)
            }
            .shadow(color: .black.opacity(0.28), radius: 22, y: 14)
        }
        .task(id: text) {
            if reduceMotion { shown = text; return }
            if !text.hasPrefix(shown) { shown = "" }
            let chunk = max(1, (text.count - shown.count + 29) / 30)
            while shown != text && !Task.isCancelled {
                shown += text.dropFirst(shown.count).prefix(chunk)
                do { try await Task.sleep(for: .milliseconds(24)) } catch { return }
            }
        }
    }
}
