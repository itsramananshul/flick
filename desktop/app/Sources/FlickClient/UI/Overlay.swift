import AppKit
import SwiftUI

/// Transparent panel covering one screen at screen-saver level. Always
/// click-through: the cursor, its ring and tag, and ink never take a click
/// (confirmations live in the Card, see `StripPanel`). Never activates
/// Flick. `sharingType = .none` keeps it out of ScreenCaptureKit unless the
/// user lets the model see Flick.
final class OverlayPanel: NSPanel {
    let displayID: CGDirectDisplayID

    init(screen: NSScreen, displayID: CGDirectDisplayID) {
        self.displayID = displayID
        super.init(contentRect: screen.frame, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        level = .screenSaver
        isOpaque = false
        backgroundColor = .clear
        hasShadow = false
        ignoresMouseEvents = true
        isReleasedWhenClosed = false
        hidesOnDeactivate = false
        becomesKeyOnlyIfNeeded = true
        collectionBehavior = [.canJoinAllSpaces, .stationary, .fullScreenAuxiliary, .ignoresCycle]
        sharingType = .none
        setFrame(screen.frame, display: false)
    }
    /// Drive mode lets clicks through this window only while it ignores mouse events.
    override var ignoresMouseEvents: Bool {
        didSet { OwnWindows.set(windowNumber, ignoresMouseEvents: ignoresMouseEvents) }
    }
    override var canBecomeKey: Bool { false }
    override var canBecomeMain: Bool { false }

    override func sendEvent(_ event: NSEvent) {
        if Self.dropsInjected(event.type, event.cgEvent) { return }
        super.sendEvent(event)
    }

    static let inputTypes: Set<NSEvent.EventType> = [
        .keyDown, .keyUp, .flagsChanged, .leftMouseDown, .leftMouseUp, .rightMouseDown, .rightMouseUp,
        .otherMouseDown, .otherMouseUp,
    ]

    /// Input Flick posted itself never reaches Flick's own controls: the
    /// agent cannot answer its own question.
    static func dropsInjected(_ type: NSEvent.EventType, _ event: CGEvent?) -> Bool {
        inputTypes.contains(type) && InjectedInput.isOurs(event)
    }
}

/// The window that holds the Strip and the Card, at the top centre of the
/// main screen, just under the menu bar. It never activates Flick by itself,
/// becomes key only for typing, drops input Flick posted (so the agent can
/// never press "Do it" or type into the Card), and stays out of screen
/// capture unless the user lets the model see Flick.
///
/// Its frame is the largest the Card can be; only the visible shape takes
/// clicks (`setHitRect`): everywhere else clicks fall through to the app below.
public final class StripPanel: NSPanel {
    /// Never pushed below the menu bar: in the notch the Strip sits flush
    /// with the top edge of the screen.
    public override func constrainFrameRect(_ frameRect: NSRect, to screen: NSScreen?) -> NSRect { frameRect }

    /// Which of Flick's click-taking surfaces this is (drive mode's own-window check).
    public let clickSource: String

    public init(size: CGSize, clickSource: String = "strip") {
        self.clickSource = clickSource
        super.init(contentRect: NSRect(origin: .zero, size: size), styleMask: [.borderless, .nonactivatingPanel],
                   backing: .buffered, defer: false)
        level = .statusBar
        isOpaque = false
        backgroundColor = .clear
        hasShadow = false  // the views draw their own soft shadows
        isReleasedWhenClosed = false
        hidesOnDeactivate = false
        becomesKeyOnlyIfNeeded = true
        isMovable = false
        collectionBehavior = [.canJoinAllSpaces, .stationary, .fullScreenAuxiliary, .ignoresCycle]
        sharingType = .none
        ignoresMouseEvents = true
        setAccessibilityLabel("Flick")
        setAccessibilityRole(.popover)
    }

    public override var canBecomeKey: Bool { true }  // typing, Esc on a confirmation
    public override var canBecomeMain: Bool { false }

    public override var ignoresMouseEvents: Bool {
        didSet {
            OwnWindows.set(windowNumber, ignoresMouseEvents: ignoresMouseEvents)
            OwnWindows.setLive(clickSource, !ignoresMouseEvents)
        }
    }

    public override func sendEvent(_ event: NSEvent) {
        if OverlayPanel.dropsInjected(event.type, event.cgEvent) { return }
        super.sendEvent(event)
    }

    /// The visible Strip or Card, in Quartz global points: it takes clicks,
    /// the rest of the window lets them through. Drive mode sees the same rect.
    public private(set) var hitRect: CGRect?

    private var replyRect: CGRect?

    public func setHitRect(_ r: CGRect?, reply: CGRect? = nil) {
        hitRect = r
        replyRect = reply
        var areas = r.map { [$0.insetBy(dx: -2, dy: -2)] } ?? []
        if let reply { areas.append(reply) }
        OwnWindows.setTakingClicks(areas, source: clickSource)
    }

    /// Called at 60 Hz with the pointer: mouse events on only over the
    /// shape, and never while Flick posts input (`OwnWindows.passThrough`):
    /// its pointer gliding to an element under the pill must not turn the
    /// pill on and take the click.
    public func track(pointer: CGPoint) {
        let over = Self.takesMouse(pointer: pointer, hitRect: hitRect, flickPosting: OwnWindows.passThrough)
            || (!OwnWindows.passThrough && replyRect?.contains(pointer) == true)
        if ignoresMouseEvents == over { ignoresMouseEvents = !over }
    }

    public func setVisibleToCapture(_ on: Bool) { sharingType = on ? .readOnly : .none }

    static func takesMouse(pointer: CGPoint, hitRect: CGRect?, flickPosting: Bool) -> Bool {
        !flickPosting && (hitRect?.insetBy(dx: -2, dy: -2).contains(pointer) ?? false)
    }
}

/// Everything drawn on one screen: ink, the landing ring, and Flick's own
/// cursor with its tag while it is out of the Strip.
struct OverlayRootView: View {
    @ObservedObject var model: FlickModel
    /// Quartz origin of this screen (global points, top-left).
    let origin: CGPoint
    let size: CGSize

    func local(_ p: CGPoint) -> CGPoint { CGPoint(x: p.x - origin.x, y: p.y - origin.y) }

    var body: some View {
        let pose = model.pose
        let tip = local(pose.tip)
        let onThisScreen = CGRect(origin: .zero, size: size).insetBy(dx: -60, dy: -60).contains(tip)
        let s = Theme.Cursor.size
        let hot = Theme.Cursor.tip
        ZStack(alignment: .topLeading) {
            Color.clear
            if !model.ink.isEmpty { InkLayer(inks: model.ink, origin: origin, time: pose.time) }
            if let r = model.ripple {
                LandingRing(progress: (pose.time - r.time) / 0.6)
                    .position(local(r.point))
                    .allowsHitTesting(false)
            }
            if model.visible && model.away && onThisScreen {
                FlickCursorView()
                    .scaleEffect(pose.scale, anchor: UnitPoint(x: hot.x / s, y: hot.y / s))
                    .position(x: tip.x - hot.x + s / 2, y: tip.y - hot.y + s / 2)
                    .allowsHitTesting(false)
                ZStack {
                    if let label = model.landedLabel {
                        let w = min(240, DrawMetrics.textSize(label, font: DrawMetrics.labelFont).width + 22)
                        // To the right of the mark, below its tip; flipped near the right edge.
                        let right = tip.x + s + 6 + w < size.width
                        let x = right ? tip.x + s + 2 + w / 2 : tip.x - 8 - w / 2
                        let y = min(size.height - 20, tip.y + s * 0.75)
                        CursorTag(text: label)
                            .position(x: max(8 + w / 2, x), y: y)
                            .transition(.scale(scale: 0.85, anchor: right ? .leading : .trailing).combined(with: .opacity))
                    }
                }
                .frame(width: size.width, height: size.height)
                .animation(Theme.Motion.pop, value: model.landedLabel)
                .allowsHitTesting(false)
            }
        }
        .frame(width: size.width, height: size.height)
        .accessibilityHidden(true)
    }
}

/// All ink on one screen, drawn in one canvas. Shapes are clipped to their
/// `clip` rects (the target app's windows); labels are not, so a label next
/// to a window edge stays readable.
struct InkLayer: View {
    let inks: [FlickModel.Ink]
    let origin: CGPoint
    let time: Double

    var body: some View {
        Canvas { ctx, size in
            for ink in inks {
                var c = ctx
                c.opacity = ink.opacity(at: time)
                let r = ink.rect.offsetBy(dx: -origin.x, dy: -origin.y)
                if let clip = ink.clip, ink.shape != "label" {
                    var p = Path()
                    for w in clip { p.addRect(w.offsetBy(dx: -origin.x, dy: -origin.y)) }
                    c.clip(to: p)
                }
                switch ink.shape {
                case "circle":
                    c.stroke(Path(ellipseIn: r), with: .color(ink.color), lineWidth: 3)
                case "highlight":
                    let p = Path(roundedRect: r.insetBy(dx: -3, dy: -3), cornerRadius: 6)
                    c.fill(p, with: .color(ink.color.opacity(0.14)))
                    c.stroke(p, with: .color(ink.color), lineWidth: 2.5)
                case "arrow":
                    guard let e = ink.end else { continue }
                    Self.arrow(&c, from: r.origin, to: CGPoint(x: e.x - origin.x, y: e.y - origin.y), color: ink.color)
                case "label":
                    Self.label(&c, ink.text ?? "", near: r, size: size, color: ink.color)
                case "text":
                    c.draw(c.resolve(Text(ink.text ?? "").font(Theme.Typography.headline).foregroundColor(ink.color)),
                           at: CGPoint(x: r.midX, y: r.midY))
                default:  // rect (inspect)
                    c.stroke(Path(roundedRect: r, cornerRadius: 6), with: .color(ink.color),
                             style: StrokeStyle(lineWidth: 2, dash: [6, 4]))
                }
            }
        }
        .allowsHitTesting(false)
    }

    static func arrow(_ c: inout GraphicsContext, from a: CGPoint, to b: CGPoint, color: Color) {
        let angle = atan2(b.y - a.y, b.x - a.x), head: CGFloat = 14
        var line = Path()
        line.move(to: a)
        line.addLine(to: CGPoint(x: b.x - cos(angle) * head * 0.6, y: b.y - sin(angle) * head * 0.6))
        c.stroke(line, with: .color(color), style: StrokeStyle(lineWidth: 3, lineCap: .round))
        var tip = Path()
        tip.move(to: b)
        tip.addLine(to: CGPoint(x: b.x - cos(angle - .pi / 7) * head, y: b.y - sin(angle - .pi / 7) * head))
        tip.addLine(to: CGPoint(x: b.x - cos(angle + .pi / 7) * head, y: b.y - sin(angle + .pi / 7) * head))
        tip.closeSubpath()
        c.fill(tip, with: .color(color))
    }

    /// A bubble below the target (above it near the bottom edge), kept on screen.
    static func label(_ c: inout GraphicsContext, _ text: String, near r: CGRect, size: CGSize, color: Color) {
        guard !text.isEmpty else { return }
        let t = c.resolve(Text(text).font(Theme.Typography.headline).foregroundColor(.white))
        let m = t.measure(in: CGSize(width: 280, height: 60))
        let w = m.width + 20, h = m.height + 10
        let below = r.maxY + 10 + h < size.height
        let x = min(max(8, r.midX - w / 2), size.width - w - 8)
        let y = below ? r.maxY + 10 : r.minY - 10 - h
        let box = CGRect(x: x, y: y, width: w, height: h)
        c.fill(Path(roundedRect: box, cornerRadius: h / 2), with: .color(color))
        c.draw(t, in: box.insetBy(dx: 10, dy: 5))
    }
}

/// Owns the overlay windows and steps the model at 60 Hz.
public final class OverlayController {
    public let model: FlickModel
    /// The drawing layer: shapes, ink and the answer card (DrawOverlay.swift).
    public let drawing = DrawOverlayController()
    var panels: [OverlayPanel] = []
    var timer: Timer?
    var observer: NSObjectProtocol?

    public init(model: FlickModel = FlickModel()) {
        self.model = model
    }

    public func show() {
        drawing.show()
        rebuild()
        timer?.invalidate()
        let t = Timer(timeInterval: 1.0 / 60, repeats: true) { [weak self] _ in self?.step() }
        RunLoop.main.add(t, forMode: .common)
        timer = t
        if observer == nil {
            observer = NotificationCenter.default.addObserver(
                forName: NSApplication.didChangeScreenParametersNotification, object: nil, queue: .main
            ) { [weak self] _ in
                self?.drawing.rebuild()
                self?.rebuild()
            }
        }
    }

    public func hide() {
        timer?.invalidate()
        timer = nil
        panels.forEach { $0.orderOut(nil) }
        drawing.hide()
    }

    /// Called every frame after the model steps (the Strip tracks the pointer here).
    public var onStep: ((CGPoint) -> Void)?

    /// Let the model see Flick: include the overlay in screen capture.
    public func setVisibleToCapture(_ on: Bool) {
        visibleToCapture = on
        panels.forEach { $0.sharingType = on ? .readOnly : .none }
    }

    /// True when the user lets the model see Flick: then anything on the
    /// overlay or the Card can reach the model through a frame.
    public private(set) var visibleToCapture = false

    /// Window numbers to exclude from capture by id (belt and braces).
    public var windowNumbers: [Int] { panels.map(\.windowNumber) }

    func rebuild() {
        for p in panels {
            p.orderOut(nil)
            OwnWindows.set(p.windowNumber, ignoresMouseEvents: false)  // the number may go to another window of ours
        }
        panels = NSScreen.screens.map { screen in
            let id = (screen.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber)?.uint32Value ?? CGMainDisplayID()
            let p = OverlayPanel(screen: screen, displayID: id)
            let b = CGDisplayBounds(id)
            let host = NSHostingView(rootView: OverlayRootView(model: model, origin: b.origin, size: b.size))
            p.contentView = host
            p.orderFrontRegardless()
            OwnWindows.set(p.windowNumber, ignoresMouseEvents: true)
            return p
        }
    }

    func step() {
        let pointer = Displays.pointer
        model.advance(pointer: pointer)
        drawing.step(pointer: pointer, now: model.pose.time)
        onStep?(pointer)
    }
}
