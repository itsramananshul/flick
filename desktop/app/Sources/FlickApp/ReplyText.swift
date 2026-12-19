import AppKit
import FlickClient
import SwiftUI

/// A short reply has the original footprint. Measure the actual text, so
/// wide scripts and a user-selected larger type size grow the island too.
struct ReplyLayout {
    static func width(_ text: String, fontSize: CGFloat, screen: CGFloat) -> CGFloat {
        let measured = (text as NSString).size(withAttributes: [.font: NSFont.systemFont(ofSize: fontSize, weight: .medium)])
        let wide = text.contains(where: \.isNewline) || measured.width > 220
        return min(wide ? 560 : StripMetrics.islandWidth, screen - 24)
    }

    static func height(screen: CGFloat, header: CGFloat) -> CGFloat {
        min(StripMetrics.cardMaxHeight, screen * 0.45) - header - 28
    }
}

private struct ReplyBottom: PreferenceKey {
    static var defaultValue: CGRect = .zero
    static func reduce(value: inout CGRect, nextValue: () -> CGRect) { value = nextValue() }
}

struct ReplyText: View {
    let text: String
    let size: CGFloat
    let multiline: Bool
    let limit: CGFloat
    var scrolled: () -> Void
    @ViewState private var bounds: CGRect = .zero

    private var words: some View {
        Text(verbatim: text)
            .font(.system(size: size, weight: multiline ? .regular : .medium))
            .foregroundStyle(Theme.Strip.text)
            .lineSpacing(3)
            .lineLimit(nil)
            .textSelection(.enabled)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
    }

    var body: some View {
        ViewThatFits(in: .vertical) {
            words
            ScrollView {
                words.padding(.vertical, 22).background(GeometryReader { g in
                    Color.clear.preference(key: ReplyBottom.self, value: g.frame(in: .named("reply")))
                })
            }
            .coordinateSpace(name: "reply")
            .onPreferenceChange(ReplyBottom.self) { value in
                if !bounds.isEmpty && value.minY != bounds.minY { scrolled() }
                bounds = value
            }
            .scrollIndicators(.automatic)
            .mask {
                VStack(spacing: 0) {
                    LinearGradient(colors: [.clear, .black], startPoint: .top, endPoint: .bottom).frame(height: 22)
                    Color.black
                    LinearGradient(colors: [.black, .clear], startPoint: .top, endPoint: .bottom).frame(height: 22)
                }
            }
        }
        .frame(maxHeight: limit)
        .fixedSize(horizontal: false, vertical: true)
    }
}
