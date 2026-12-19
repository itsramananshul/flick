import AppKit
import Combine
import FlickClient
import FlickCore
import SwiftUI

/// Owns the Strip's window: places it at the top centre of the main
/// screen, just under the menu bar (on a notched Mac, just under the camera),
/// lets clicks through everywhere but the visible shape, tells the cursor
/// where home is, and opens the Card when there is something to see.
final class StripController {
    let state: AppState
    let presenter = StripPresenter()
    private(set) var panel: StripPanel?
    /// Auto mode's question at the cursor.
    lazy var atCursor = CursorConfirm(model: model)
    var openSettings: () -> Void = {}
    var openHistory: () -> Void = {}
    private var bag: Set<AnyCancellable> = []
    private var observers: [NSObjectProtocol] = []
    private var collapseWork: DispatchWorkItem?
    /// The Card was opened by the user (click, shortcut), not by an event.
    private var openedByUser = false
    private var previousApp: NSRunningApplication?
    private var replyMonitors: [Any] = []

    init(state: AppState) {
        self.state = state
        state.readingReply = { [weak self] in self?.presenter.reading == true || self?.presenter.hovering == true }
        state.returnStripKeyboard = { [weak self] in self?.returnKeyboard() }
        state.prepareStripKeys = { [weak self] in
            guard let self else { return false }
            self.returnKeyboard()
            defer { self.previousApp = nil }
            return self.previousApp?.isTerminated != true
        }
        presenter.submit = { [weak self] in
            guard let self else { return }
            let text = self.state.draft
            guard !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return }
            // A nonactivating panel can keep the keyboard while the target
            // still looks frontmost. Give it back before sending the request.
            self.returnKeyboard()
            self.state.ask(text)
        }
        presenter.onToggle = { [weak self] in self?.toggle(focus: true) }
        presenter.onCollapse = { [weak self] in self?.collapse() }
    }

    var model: FlickModel { state.overlay.model }

    func show() {
        let p = StripPanel(size: StripMetrics.panelSize)
        let view = StripView(state: state, model: model, strip: presenter,
                             openSettings: { [weak self] in self?.openSettings() },
                             openHistory: { [weak self] in self?.openHistory() })
        let host = NSHostingView(rootView: view)
        host.frame = NSRect(origin: .zero, size: StripMetrics.panelSize)
        p.contentView = host
        panel = p
        place()
        p.orderFrontRegardless()
        p.setVisibleToCapture(state.letModelSeeFlick)
        observe()
    }

    /// Top centre of the screen with the menu bar, hanging just under it.
    /// On a notched Mac too: in the notch, the Strip's words sat under the
    /// camera housing where nobody could read them. Below the camera's inset
    /// even when the menu bar hides itself.
    func place() {
        guard let p = panel, let screen = NSScreen.screens.first else { return }
        let size = StripMetrics.panelSize
        presenter.screenSize = screen.visibleFrame.size
        if presenter.notch != .none { presenter.notch = .none }
        let top = min(screen.visibleFrame.maxY, screen.frame.maxY - screen.safeAreaInsets.top)
        p.setFrame(NSRect(x: (screen.frame.midX - size.width / 2).rounded(), y: top - size.height,
                          width: size.width, height: size.height), display: true)
        updateGeometry()
    }

    /// Panel coordinates (top-left origin) to Quartz global points.
    func global(_ r: CGRect) -> CGRect? {
        guard let p = panel, !r.isNull else { return nil }
        let mainHeight = CGDisplayBounds(CGMainDisplayID()).height
        return CGRect(x: p.frame.minX + r.minX, y: mainHeight - p.frame.maxY + r.minY, width: r.width, height: r.height)
    }

    func updateGeometry() {
        panel?.setHitRect(global(presenter.shapeFrame), reply: global(presenter.replyFrame))
        if let m = global(presenter.markFrame) {
            let tip = Theme.Cursor.tipUnit
            model.home = CGPoint(x: m.minX + m.width * tip.x / 100, y: m.minY + m.height * tip.y / 100)
        }
    }

    // MARK: - Open and close

    func toggle(focus: Bool) {
        if state.reply != nil {
            state.endReply()
            expand(focus: focus, byUser: true)
        } else {
            presenter.expanded ? collapse() : expand(focus: focus, byUser: true)
        }
    }

    func expand(focus: Bool, byUser: Bool) {
        collapseWork?.cancel()
        if byUser {
            state.endReply()
            openedByUser = true
            presenter.resetNotice()
        }
        if !presenter.expanded {
            withAnimation(Theme.Motion.morph) { presenter.expanded = true }
        }
        if focus, let p = panel {
            if !p.isKeyWindow {
                previousApp = NSWorkspace.shared.frontmostApplication
            }
            p.makeKeyAndOrderFront(nil)
            DispatchQueue.main.async { if p.isKeyWindow { self.presenter.focusToken += 1 } }
        }
    }

    func collapse() {
        collapseWork?.cancel()
        guard model.confirm == nil else { return }  // a question stays in sight until answered
        openedByUser = false
        if presenter.expanded || presenter.details {
            withAnimation(Theme.Motion.morph) {
                presenter.expanded = false
                presenter.details = false
            }
        }
        returnKeyboard()
    }

    private func returnKeyboard() {
        if let p = panel, p.isKeyWindow {
            // A nonactivating panel borrows the keyboard. Ordering it out
            // releases that grab to the current app without activating a
            // stale app over one the user has since chosen.
            p.orderOut(nil)
            p.orderFrontRegardless()
        }
    }

    /// Close by itself after `delay`, unless the user is in the island
    /// (pointer over it, typing in it, or the step list open). `finished`:
    /// a task just ended, so typing focus alone does not keep it open.
    func collapseLater(_ delay: Double, finished: Bool = false) {
        collapseWork?.cancel()
        let work = DispatchWorkItem { [weak self] in
            guard let self else { return }
            let typing = !finished && self.panel?.isKeyWindow == true
            // A reply (AppState.reply) stays in sight until it has been spoken and read.
            if self.presenter.hovering || self.presenter.details || typing || self.model.state.busy || self.model.confirm != nil
                || self.state.reply != nil {
                self.collapseLater(3, finished: finished)
                return
            }
            self.collapse()
        }
        collapseWork = work
        DispatchQueue.main.asyncAfter(deadline: .now() + delay, execute: work)
    }

    // Observe only while a reply is visible. The original event always
    // reaches its window, including clicks outside the strip.
    private func watchReply(_ shown: Bool) {
        replyMonitors.forEach(NSEvent.removeMonitor)
        replyMonitors.removeAll()
        guard shown else { return }
        let mask: NSEvent.EventTypeMask = [.leftMouseDown, .otherMouseDown, .rightMouseDown, .keyDown]
        let see: (NSEvent) -> Void = { [weak self] event in
            guard let self, self.state.reply != nil, self.model.confirm == nil else { return }
            if event.type == .keyDown {
                guard event.keyCode == 53 else { return }
            } else if let panel = self.panel, event.window === panel { return }
            self.state.endReply()
            if !self.model.state.busy { self.collapse() }
        }
        if let global = NSEvent.addGlobalMonitorForEvents(matching: mask, handler: see) { replyMonitors.append(global) }
        if let local = NSEvent.addLocalMonitorForEvents(matching: mask, handler: { see($0); return $0 }) {
            replyMonitors.append(local)
        }
    }

    // MARK: - Events

    private func observe() {
        presenter.$shapeFrame.combineLatest(presenter.$markFrame, presenter.$replyFrame)
            .receive(on: DispatchQueue.main)
            .sink { [weak self] _ in self?.updateGeometry() }
            .store(in: &bag)
        _ = atCursor
        state.overlay.onStep = { [weak self] pointer in
            self?.panel?.track(pointer: pointer)
            self?.atCursor.track(pointer: pointer)
        }
        // A confirmation always opens the Card: the question must be seen.
        model.$confirm.map { $0 != nil }.removeDuplicates()
            .receive(on: DispatchQueue.main)
            .sink { [weak self] asking in if asking { self?.expand(focus: false, byUser: false) } }
            .store(in: &bag)
        // Saying something, or a task starting, opens it too; when it is
        // over it closes again by itself unless the user opened it.
        model.$state.removeDuplicates()
            .receive(on: DispatchQueue.main)
            .sink { [weak self] s in
                guard let self else { return }
                switch s {
                case .listening, .working, .waiting:
                    self.expand(focus: false, byUser: false)
                case .done:
                    // "Done: 85", then back into the notch.
                    self.collapseLater(StripMetrics.doneLinger, finished: true)
                case .error:
                    self.collapseLater(5, finished: true)
                case .idle:
                    if !self.openedByUser && self.presenter.expanded { self.collapseLater(2.5) }
                default:
                    break
                }
            }
            .store(in: &bag)
        // Replies sit below the resting strip and never request the keyboard.
        state.$reply.map { $0 != nil }.removeDuplicates()
            .receive(on: DispatchQueue.main)
            .sink { [weak self] shown in
                guard let self else { return }
                self.watchReply(shown)
                if shown, !self.model.state.busy, self.state.draft.isEmpty, !self.presenter.details {
                    self.collapse()
                }
            }
            .store(in: &bag)
        // So does a request that was heard and left alone because the Mac
        // plays sound: the line says what to say instead.
        model.$bubble.map { $0?.needsName == true }.removeDuplicates()
            .receive(on: DispatchQueue.main)
            .sink { [weak self] shown in
                guard let self, shown else { return }
                self.expand(focus: false, byUser: false)
                if !self.openedByUser { self.collapseLater(FlickModel.needsNameFor + 0.5) }
            }
            .store(in: &bag)
        state.$letModelSeeFlick.removeDuplicates()
            .sink { [weak self] on in self?.panel?.setVisibleToCapture(on) }
            .store(in: &bag)
        let center = NotificationCenter.default
        observers.append(center.addObserver(forName: NSApplication.didChangeScreenParametersNotification, object: nil,
                                            queue: .main) { [weak self] _ in self?.place() })
        if let p = panel {
            observers.append(center.addObserver(forName: NSWindow.didResignKeyNotification, object: p, queue: .main) { [weak self] _ in
                guard let self, self.presenter.expanded, !self.model.state.busy, self.model.confirm == nil else { return }
                self.collapse()
            })
        }
    }
}
