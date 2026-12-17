import AppKit
import Combine
import FlickClient
import FlickCore
import SwiftUI

/// Auto mode's question, at Flick's cursor: a small smoked-glass capsule by
/// the target ("Send the email to Sam Lee?  Cancel  Do it") instead of a
/// dialog. The island shows the same question as its one line.
///
/// Its own click-taking panel: clicks go through everywhere but the
/// capsule, injected input is dropped (StripPanel), approvals in the first
/// moment and from injected events are refused (FlickModel.answerConfirm),
/// and running out of time means no.
final class CursorConfirm {
    let model: FlickModel
    private(set) var panel: StripPanel?
    private var bag: Set<AnyCancellable> = []
    static let size = CGSize(width: 440, height: 72)

    init(model: FlickModel) {
        self.model = model
        model.$confirm.map { $0 != nil }.removeDuplicates()
            .receive(on: DispatchQueue.main)
            .sink { [weak self] asking in asking ? self?.show() : self?.hide() }
            .store(in: &bag)
    }

    /// The capsule shows at the cursor only while the cursor is out on the target.
    var atCursor: Bool { model.visible && model.away }

    func show() {
        guard atCursor, let screen = NSScreen.screens.first else { return }
        let p = panel ?? makePanel()
        let size = CGSize(width: min(Self.size.width, p.contentView?.fittingSize.width ?? Self.size.width), height: Self.size.height)
        let mainHeight = CGDisplayBounds(CGMainDisplayID()).height
        let tip = model.pose.tip  // Quartz, top-left origin
        let x = Self.origin(tip: tip, width: size.width, screenMaxX: screen.frame.maxX)
        let yTop = min(max(tip.y + 8, 30), mainHeight - size.height)
        let frame = NSRect(x: x, y: mainHeight - yTop - size.height, width: size.width, height: size.height)
        p.setFrame(frame, display: true)
        p.contentView?.frame = NSRect(origin: .zero, size: size)
        p.setHitRect(CGRect(x: x, y: yTop, width: size.width, height: size.height))
        p.alphaValue = 0
        p.orderFrontRegardless()
        NSAnimationContext.runAnimationGroup { c in
            c.duration = Theme.Motion.reduce ? 0 : 0.16
            p.animator().alphaValue = 1
        }
    }

    /// Right of the cursor; to its left when that would leave the screen.
    static func origin(tip: CGPoint, width: CGFloat, screenMaxX: CGFloat) -> CGFloat {
        let right = tip.x + Theme.Cursor.size + 6
        return right + width > screenMaxX ? tip.x - width - 10 : right
    }

    func hide() {
        panel?.setHitRect(nil)
        panel?.orderOut(nil)
    }

    func track(pointer: CGPoint) { if panel?.isVisible == true { panel?.track(pointer: pointer) } }

    private func makePanel() -> StripPanel {
        let p = StripPanel(size: Self.size)
        p.clickSource = "confirm"
        let host = NSHostingView(rootView: CursorConfirmView(model: model).environment(\.glassBlending, .behindWindow))
        host.frame = NSRect(origin: .zero, size: Self.size)
        p.contentView = host
        panel = p
        return p
    }
}

/// The capsule itself.
struct CursorConfirmView: View {
    @ObservedObject var model: FlickModel

    var body: some View {
        Group {
            if let c = model.confirm {
                TimelineView(.animation(minimumInterval: 1.0 / 20)) { _ in
                    ConfirmLine(summary: c.summary, remaining: c.remaining(at: FlickModel.now), total: c.total,
                                hovering: c.hoverStart != nil,
                                onApprove: { model.answerConfirm(true, source: $0) },
                                onCancel: { model.answerConfirm(false) })
                        .onHover { model.hoverConfirm($0) }
                }
                .padding(.leading, 10).padding(.trailing, 8)
                .frame(height: 44)
                .background(InkSurface(Capsule(style: .continuous), elevation: .strip))
                .fixedSize(horizontal: true, vertical: false)
            }
        }
        .padding(.top, 4).padding(.horizontal, 6)
        .frame(height: CursorConfirm.size.height, alignment: .top)
        .fixedSize(horizontal: true, vertical: false)
    }
}
