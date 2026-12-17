import AppKit
import SwiftUI

/// A self-contained backdrop for overlay demos and screenshots: a neutral
/// surface with a small search card, so captures never include the user's own
/// windows. Used by `flick-client overlay-demo` and the app's onboarding preview.
public struct DemoStageView: View {
    @ObservedObject var card: DemoCard
    public init(card: DemoCard) { self.card = card }

    public var body: some View {
        ZStack {
            Theme.Palette.surfaceSunken
            VStack(alignment: .leading, spacing: 12) {
                HStack(spacing: 6) {
                    Circle().fill(Color(nsColor: NSColor(hex: 0x999999))).frame(width: 11, height: 11)
                    Circle().fill(Color(nsColor: NSColor(hex: 0xBBBBBB))).frame(width: 11, height: 11)
                    Circle().fill(Color(nsColor: NSColor(hex: 0xDDDDDD))).frame(width: 11, height: 11)
                    Spacer()
                }
                Text("Directory").font(Theme.Typography.title).foregroundStyle(Color(nsColor: NSColor(hex: 0x111111)))
                HStack(spacing: 8) {
                    HStack(spacing: 6) {
                        Image(systemName: "magnifyingglass").font(.system(size: 11)).foregroundStyle(.gray)
                        Text(card.query.isEmpty ? "Search" : card.query)
                            .font(Theme.Typography.body)
                            .foregroundStyle(card.query.isEmpty ? Color.gray : Color(nsColor: NSColor(hex: 0x111111)))
                        Spacer()
                    }
                    .padding(.horizontal, 8)
                    .frame(width: 220, height: 26)
                    .background(RoundedRectangle(cornerRadius: 7).fill(.white))
                    .overlay(RoundedRectangle(cornerRadius: 7).stroke(card.query.isEmpty ? Color.black.opacity(0.12) : Color.black.opacity(0.35), lineWidth: card.query.isEmpty ? 0.5 : 1.5))
                    Text("Search").font(Theme.Typography.headline).foregroundStyle(Color(nsColor: NSColor(hex: 0x111111)))
                        .padding(.horizontal, 10).frame(height: 26)
                        .background(RoundedRectangle(cornerRadius: 7).fill(Color(nsColor: NSColor(hex: 0xF5F5F5))))
                        .overlay(RoundedRectangle(cornerRadius: 7).stroke(Color.black.opacity(0.12), lineWidth: 0.5))
                }
                Text(card.result).font(Theme.Typography.mono).foregroundStyle(Color(nsColor: NSColor(hex: 0x565656)))
                Spacer()
            }
            .padding(16)
            .frame(width: 360, height: 190)
            .background(
                RoundedRectangle(cornerRadius: 12).fill(.white)
                    .shadow(color: Color(white: 0, opacity: 0.18), radius: 20, y: 12)
            )
            .environment(\.colorScheme, .light)
            .offset(x: -60, y: -20)
        }
    }
}

public final class DemoCard: ObservableObject {
    @Published public var query = ""
    @Published public var result = "No search yet"
    public init() {}
}

/// The cursor's moments side by side: docked in the Strip, in flight,
/// pointing with its tag, landing with the ring.
public struct CursorSheetView: View {
    public init() {}
    public var body: some View {
        TimelineView(.animation) { ctx in
            let t = ctx.date.timeIntervalSinceReferenceDate
            HStack(spacing: 12) {
                tile("In the Strip", "Home, when nothing is acting") {
                    HStack(spacing: 8) {
                        FlickMark(size: 15, color: Theme.Strip.text)
                        Text("Ready").font(Theme.Typography.strip).foregroundStyle(Theme.Strip.text)
                    }
                    .padding(.horizontal, 14).frame(height: 34)
                    .background(InkSurface(Capsule(style: .continuous), elevation: .strip))
                }
                tile("Pointing", "A tag says what it means") {
                    HStack(alignment: .top, spacing: 2) {
                        FlickCursorView()
                        CursorTag(text: "Search").offset(y: 18)
                    }
                }
                tile("Landing", "One blue ring, then home") {
                    ZStack {
                        LandingRing(progress: t.truncatingRemainder(dividingBy: 1.2) / 0.6)
                        FlickCursorView().offset(x: 13 - Theme.Cursor.tip.x, y: 13 - Theme.Cursor.tip.y)
                    }
                }
            }
            .padding(16)
            .background(Theme.Palette.surfaceSunken)
        }
    }

    func tile<C: View>(_ title: String, _ note: String, @ViewBuilder _ content: () -> C) -> some View {
        VStack(spacing: 0) {
            ZStack { Theme.Palette.surfaceSunken; content() }.frame(height: 120)
            VStack(alignment: .leading, spacing: 3) {
                Text(title).font(Theme.Typography.headline).foregroundStyle(Theme.Palette.ink)
                Text(note).font(Theme.Typography.callout).foregroundStyle(Theme.Palette.ink2)
            }
            .frame(maxWidth: .infinity, minHeight: 40, maxHeight: 40, alignment: .topLeading)
            .padding(10)
        }
        .frame(width: 180)
        .background(Theme.Palette.surface)
        .clipShape(RoundedRectangle(cornerRadius: Theme.Radius.card, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: Theme.Radius.card, style: .continuous).stroke(Theme.Palette.hairline, lineWidth: 0.75))
    }
}
