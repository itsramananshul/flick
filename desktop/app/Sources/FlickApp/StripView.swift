import AppKit
import FlickClient
import FlickCore
import SwiftUI

/// Measurements of the Strip and the Card (docs/design.md, "Strip and Card").
enum StripMetrics {
    static let stripHeight: CGFloat = 34
    static let stripMinWidth: CGFloat = 116
    static let cardWidth: CGFloat = 460
    /// The island when it shows one line.
    static let islandWidth: CGFloat = 420
    static let islandRadius: CGFloat = 20
    /// The one line's height.
    static let rowHeight: CGFloat = 44
    /// How long "Done: …" stays before the island shrinks back.
    static let doneLinger: Double = 2.5
    static let cardRadius: CGFloat = 22
    static let headerHeight: CGFloat = 46
    static let markSize: CGFloat = 15
    /// The idle shape's bottom corners (its top is square against the
    /// screen edge or the menu bar).
    static let stripRadius: CGFloat = 12
    /// A notch wing never narrower than this.
    static let wingMin: CGFloat = 36
    /// The panel: the largest Card plus room for its shadow.
    static let panelSize = CGSize(width: 600, height: 740)
    static let cardMaxHeight: CGFloat = 640
}

/// Frames the Strip reports to its controller (panel coordinates, top-left origin).
struct StripShapeKey: PreferenceKey {
    static var defaultValue: CGRect = .null
    static func reduce(value: inout CGRect, nextValue: () -> CGRect) {
        let n = nextValue()
        if !n.isNull { value = n }
    }
}

struct StripMarkKey: PreferenceKey {
    static var defaultValue: CGRect = .null
    static func reduce(value: inout CGRect, nextValue: () -> CGRect) {
        let n = nextValue()
        if !n.isNull { value = n }
    }
}

/// The Strip at the top centre of the screen, and the Card it opens into.
/// Always ink, in light and dark, like a piece of hardware under the menu bar.
struct StripView: View {
    @ObservedObject var state: AppState
    @ObservedObject var model: FlickModel
    @ObservedObject var strip: StripPresenter
    @ObservedObject var updater: Updater = .shared
    var openSettings: () -> Void = {}
    var openHistory: () -> Void = {}
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @ScaledMetric(relativeTo: .body) private var replySize: CGFloat = 13.5
    @FocusState private var askFocused: Bool
    @ViewState private var rightWingWidth: CGFloat = 0

    var expanded: Bool { strip.expanded }

    var body: some View {
        VStack(spacing: 0) {
            shape
                .background(GeometryReader { g in
                    Color.clear.preference(key: StripShapeKey.self, value: g.frame(in: .named("strip")))
                })
                .onHover { strip.hovering = $0 }
                .task(id: countdownKey) {
                    guard let key = countdownKey else { return }
                    while !Task.isCancelled && countdownKey == key {
                        do { try await Task.sleep(for: .seconds(1)) } catch { return }
                        if countdownKey == key { strip.tickNotice(key) }
                    }
                }
            Spacer(minLength: 0)
        }
        .frame(width: StripMetrics.panelSize.width, height: StripMetrics.panelSize.height, alignment: .top)
        .coordinateSpace(name: "strip")
        .onPreferenceChange(StripShapeKey.self) { strip.shapeFrame = $0 }
        .onPreferenceChange(StripMarkKey.self) { strip.markFrame = $0 }
        .onExitCommand { if model.confirm == nil { strip.collapse() } }
        .onChange(of: strip.focusToken) { _, _ in askFocused = true }
    }

    // MARK: - The morphing shape

    var notch: NotchGeometry { strip.notch }

    /// What the island shows. One thing at a time, one line high; the step
    /// list only when asked for (a click on the line).
    enum Island: Equatable { case idle, ask, listen, step, confirm, done, details, update }

    var quietNotice: Bool {
        updater.notice != nil && state.onboarded && !state.taskRunning && !state.hearing &&
        state.reply == nil && !state.flickSpeaking() && state.draft.isEmpty && heardWords.isEmpty && !needsName &&
        model.confirm == nil && !strip.details && (model.state == .idle || model.state == .listening)
    }

    private var noticeKey: String {
        guard let offer = updater.notice else { return "" }
        return offer.version + (offer.failed ? "-retry" : "")
    }

    var showNotice: Bool {
        quietNotice && (strip.hovering || updater.requestedFromStrip || !strip.minimized(noticeKey))
    }

    var countdownKey: String? {
        showNotice && !strip.hovering && !updater.requestedFromStrip ? noticeKey : nil
    }

    func later(_ version: String) {
        state.returnStripKeyboard()
        strip.resetNotice()
        updater.later(version)
    }

    func updateNow(_ version: String) async {
        state.returnStripKeyboard()
        strip.resetNotice()
        await updater.updateFromStrip(version)
    }

    var island: Island {
        if model.confirm != nil { return .confirm }
        guard expanded else { return showNotice ? .update : .idle }
        if strip.details { return .details }
        if model.state == .listening { return .listen }
        // A request that sound kept from starting: what was heard and how to
        // say it take the line for a moment, unless he is typing.
        if needsName, model.state == .idle, state.draft.isEmpty { return .listen }
        if model.state.busy { return .step }
        if model.state == .done || model.state == .error { return .done }
        return .ask
    }

    var islandWidth: CGFloat {
        if showNotice { return 532 }
        if let reply = visibleReply {
            return ReplyLayout.width(reply, fontSize: replySize, screen: strip.screenSize.width)
        }
        return island == .details ? StripMetrics.cardWidth : StripMetrics.islandWidth
    }

    var shape: some View {
        let open = island != .idle
        let outline = NotchShape(bottomRadius: open ? (island == .details ? StripMetrics.cardRadius : StripMetrics.islandRadius)
                                                    : StripMetrics.stripRadius)
        return VStack(alignment: .leading, spacing: 0) {
            if notch.present {
                notchHeader
                if open {
                    islandRow.padding(.horizontal, 12).frame(minHeight: StripMetrics.rowHeight)
                        .padding(.bottom, 4)
                }
            } else if open {
                HStack(spacing: 10) {
                    markView
                    if island == .update && state.handsFree { LiveDot(hearing: false) }
                    updateMark
                    islandRow
                }
                .padding(.leading, 14).padding(.trailing, 10)
                .frame(minHeight: StripMetrics.rowHeight + 4)
            } else {
                plainHeader
            }
            if expanded && showNotice { updateRow.padding(.horizontal, 12) }
            if island == .ask { notices.padding(.horizontal, 12).padding(.bottom, 10) }
            if island == .details {
                card.transition(.opacity.combined(with: .offset(y: -6)))
            }
        }
        .frame(width: open ? islandWidth : nil, alignment: .topLeading)
        .frame(minWidth: notch.present ? nil : StripMetrics.stripMinWidth)
        .fixedSize(horizontal: !open, vertical: true)
        .clipShape(outline)
        .background {
            // Idle: solid black, so it merges with the notch. Open: smoked glass.
            ZStack {
                InkSurface(outline, elevation: .card).opacity(open ? 1 : 0)
                outline.fill(Theme.Strip.notch).opacity(open ? 0 : 1)
            }
        }
        .contentShape(outline)
        .animation(reduceMotion ? nil : Theme.Motion.snappy, value: visibleReply)
        .animation(reduceMotion ? nil : Theme.Motion.morph, value: island)
        .animation(reduceMotion ? nil : Theme.Motion.snappy, value: model.state)
        .accessibilityElement(children: .contain)
        .accessibilityLabel(open ? "Flick" : "Flick, \(stripWord)")
    }

    // MARK: - The island's one line

    @ViewBuilder var islandRow: some View {
        switch island {
        case .ask: if let r = shownReply { replyRow(r) } else { askRow }
        case .listen: if let r = shownReply { replyRow(r) } else { listenRow }
        case .step: stepRow
        case .confirm: confirmRow
        case .update: updateRow
        case .done: if let r = shownReply, model.state != .error { replyRow(r) } else { doneRow }
        case .details, .idle: EmptyView()
        }
    }

    @ViewBuilder var updateRow: some View {
        if let offer = updater.notice {
            HStack(spacing: 6) {
                VStack(alignment: .leading, spacing: 3) {
                    Text("Flick \(offer.version) is out")
                        .font(.system(size: 13.5, weight: .semibold)).foregroundStyle(Theme.Strip.text)
                    Text(verbatim: offer.highlight)
                        .font(.system(size: 12)).foregroundStyle(Theme.Strip.text2)
                        .lineLimit(1).help(offer.highlight)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .contentShape(Rectangle())
                .onTapGesture { strip.toggle() }
                if updater.requestedFromStrip {
                    Text(updater.phase == .installing(offer.version) ? "Restarting…" : "Downloading…")
                        .foregroundStyle(Theme.Strip.text2).padding(.trailing, 8)
                } else {
                    Button("Later") { later(offer.version) }.focusable(false)
                        .buttonStyle(CardButtonStyle(kind: .quiet, height: 30, compact: true))
                    Button(offer.failed ? "Try again" : "Update now") { Task { await updateNow(offer.version) } }
                        .focusable(false)
                        .buttonStyle(CardButtonStyle(kind: .primary, height: 30, compact: true))
                }
            }
            .padding(.vertical, 11)
        }
    }

    /// Typed asks: one line. ⌘D switches to voice.
    var askRow: some View {
        HStack(spacing: 6) {
            askField1
            if !notch.present { trailingControls }
        }
    }

    var askField1: some View {
        HStack(spacing: 8) {
            ZStack(alignment: .leading) {
                if state.draft.isEmpty {
                    Text("Ask Flick").font(.system(size: 14)).foregroundStyle(Theme.Strip.text3).allowsHitTesting(false)
                }
                TextField("", text: $state.draft)
                    .textFieldStyle(.plain)
                    .font(.system(size: 14))
                    .foregroundStyle(Theme.Strip.text)
                    .tint(Theme.Strip.signal)
                    .focused($askFocused)
                    .onSubmit { strip.submit() }
                    .accessibilityLabel("Ask Flick")
            }
            if !state.draft.isEmpty { Keycap(text: "\u{21A9}", onInk: true).transition(.opacity) }
            micButton
        }
        .padding(.leading, 12).padding(.trailing, 4)
        .frame(height: 34)
        .background(Capsule(style: .continuous).fill(Theme.Strip.field))
        .overlay(Capsule(style: .continuous)
            .strokeBorder(askFocused ? Theme.Strip.signal : Theme.Strip.line, lineWidth: askFocused ? 1.5 : 1))
        .animation(.easeOut(duration: 0.15), value: askFocused)
    }

    /// The mic at the end of the line, in the same place while it listens:
    /// then it is filled, and a click (or ⌘D) ends it.
    var micButton: some View {
        let on = state.micActive
        return Image(systemName: "mic.fill").font(.system(size: 11.5, weight: .semibold))
            .foregroundStyle(on ? Theme.Strip.onPrimary : Theme.Strip.text)
            .frame(width: 26, height: 26)
            .background(Circle().fill(on ? Theme.Strip.primary : Color.white.opacity(0.08)))
            .contentShape(Circle())
            .modifier(MicPress(state: state))
            .accessibilityElement()
            .accessibilityAddTraits(.isButton)
            .accessibilityLabel(on ? "Turn the microphone off" : "Turn the microphone on")
            .accessibilityAction { state.micButtonTapped() }
            .help(on ? "Microphone on: Flick is listening. Click to turn it off (\u{2318}D)"
                : "Turn the microphone on (\u{2318}D), or \(state.listenHint.lowercasedFirst) from any app")
    }

    /// Speaking: a live waveform and the words as they come.
    var listenRow: some View {
        HStack(spacing: 10) {
            if !needsName { Waveform(level: model.micLevel) }
            HStack(spacing: 1) {
                Text(!heardWords.isEmpty ? heardWords : !overheardWords.isEmpty ? overheardWords
                     : state.hearing ? "Hearing you" : "Microphone on")
                    .font(.system(size: 13.5, weight: heardWords.isEmpty ? .regular : .medium))
                    .foregroundStyle(heardWords.isEmpty ? Theme.Strip.text3 : Theme.Strip.text)
                    .lineLimit(1).truncationMode(needsName ? .tail : .head)
                if !needsName { Caret() }
            }
            .layoutPriority(1)  // the words get the room, then the space after them
            Spacer(minLength: 6)
            if notch.present { finishHint }
            if state.micActive { micButton }
            // In the place of the ask line's controls, so the mic does not move
            // from under the pointer: the second click has to land on it.
            if !notch.present { askControls.fixedSize().hidden().overlay(alignment: .leading) { finishHint } }
        }
        .padding(.trailing, 4)
        .frame(height: 34)
    }

    /// Beside the words: how to finish, or, for a request that was heard and
    /// left alone because the Mac plays sound, how to say it so that it is done.
    var finishHint: some View {
        Text(needsName ? Self.needsNameHint : state.finishHint).font(.system(size: 11, weight: .medium))
            .foregroundStyle(needsName ? Theme.Strip.text : Theme.Strip.text3)
            .fixedSize()
            .accessibilityLabel(needsName ? "Sound is playing. Say Flick first." : state.finishHint)
    }

    /// Flick's reply (AppState.reply) takes the island's line until the user
    /// types or speaks again: then their words come first.
    var shownReply: String? {
        guard let r = state.reply, state.draft.isEmpty, heardWords.isEmpty, !state.hearing else { return nil }
        return r
    }

    var visibleReply: String? {
        switch island {
        case .ask, .listen: return shownReply
        case .done where model.state != .error: return shownReply
        default: return nil
        }
    }

    func replyRow(_ text: String) -> some View {
        HStack(alignment: .top, spacing: 10) {
            Image(systemName: "text.bubble.fill").font(.system(size: 12, weight: .semibold))
                .foregroundStyle(Theme.Strip.signal)
                .frame(width: 14).padding(.top, 2)
            ReplyText(text: text, size: islandWidth > StripMetrics.islandWidth ? replySize + 1 : replySize,
                      limit: ReplyLayout.height(screen: strip.screenSize.height, header: notch.present ? notch.height : 0),
                      scrolled: state.replyScrolled)
            if !notch.present { trailingControls }
        }
        .padding(.vertical, 10)
        .frame(minHeight: 34)
        .transition(.opacity)
        .accessibilityElement(children: .contain)
    }

    /// The user's words, as a request. Never words that were only overheard.
    var heardWords: String {
        guard let b = model.bubble, b.style == .transcript, !b.quiet else { return "" }
        return b.text
    }

    /// Words filtered for echo, playback or acknowledgments.
    var overheardWords: String {
        guard let b = model.bubble, b.style == .transcript, b.quiet else { return "" }
        return b.text
    }

    /// The overheard words were a request that sound kept from starting.
    var needsName: Bool { model.bubble.map { $0.style == .transcript && $0.quiet && $0.needsName } ?? false }

    static let needsNameHint = "Say \u{201C}Flick\u{201D} first"

    /// Said while a task runs: the words take the step's line while they are
    /// being said, so talking over a task is seen to be heard.
    var wordsOverTask: String {
        if !overheardWords.isEmpty { return overheardWords }
        return state.hearing ? heardWords : ""
    }

    /// Working: the current step, one line, with a small progress dot.
    var stepRow: some View {
        Button { withAnimation(Theme.Motion.morph) { strip.details = true } } label: {
            HStack(spacing: 10) {
                ProgressDot()
                if state.handsFree && (state.hearing || !wordsOverTask.isEmpty) {
                    // Working and hearing him at once: his words, as they come.
                    Image(systemName: "mic.fill").font(.system(size: 10, weight: .semibold)).foregroundStyle(Theme.Strip.go)
                    Text(wordsOverTask.isEmpty ? "Hearing you" : wordsOverTask)
                        .font(.system(size: 13.5, weight: .regular))
                        .foregroundStyle(overheardWords.isEmpty ? Theme.Strip.text : Theme.Strip.text3)
                        .lineLimit(1).truncationMode(.head)
                } else {
                    Text(currentStep).font(.system(size: 13.5, weight: .medium)).foregroundStyle(Theme.Strip.text)
                        .lineLimit(1).truncationMode(.tail)
                        .contentTransition(.opacity)
                        .id(currentStep)
                        .transition(.opacity.combined(with: .offset(y: 4)))
                }
                Spacer(minLength: 6)
                if let next = state.queuedLine {
                    Text(next).font(.system(size: 11.5, weight: .regular)).foregroundStyle(Theme.Strip.text3)
                        .lineLimit(1).truncationMode(.tail)
                        .frame(maxWidth: 170, alignment: .trailing)
                        .accessibilityLabel(next)
                }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("\(currentStep). Show the steps")
        .frame(height: 34)
        .safeAreaInset(edge: .trailing, spacing: 8) { if !notch.present { trailingControls } }
        .animation(Theme.Motion.snappy, value: currentStep)
    }

    /// The island's one line while a task runs: the task itself ("Add 47
    /// and 38 in Calculator"); "Paused" when the user took over; "Your
    /// turn: …" when Flick needs the user (a login, a check).
    var currentStep: String {
        switch model.state {
        case .paused: return "Paused. Say or type go on to continue"
        case .waiting:
            let what = model.labelText == FlickState.waiting.word ? "" : model.labelText
            return what.isEmpty ? "Your turn" : "Your turn: \(what)"
        default: break
        }
        if let t = state.current, !t.title.isEmpty { return t.title }
        if !heardWords.isEmpty { return heardWords }  // what it heard, before the task has a title
        if !model.labelText.isEmpty { return model.labelText }
        return model.state == .thinking ? "Thinking" : "Working"
    }

    /// Auto mode asks before risky steps: one line, Cancel / Do it.
    @ViewBuilder var confirmRow: some View {
        if let c = model.confirm, model.visible && model.away {
            // The buttons are in the capsule at the cursor; here, the question.
            TimelineView(.animation(minimumInterval: 1.0 / 20)) { _ in
                HStack(spacing: 10) {
                    CountdownRing(remaining: c.remaining(at: FlickModel.now), total: c.total, paused: c.hoverStart != nil, size: 20)
                    Text(c.summary + "?").font(.system(size: 13.5, weight: .semibold)).foregroundStyle(Theme.Strip.text)
                        .lineLimit(1).truncationMode(.tail)
                    Spacer(minLength: 6)
                    Button("Cancel") { model.answerConfirm(false) }
                        .buttonStyle(CardButtonStyle(kind: .quiet, height: 24, compact: true))
                        .keyboardShortcut(.cancelAction)
                }
            }
            .frame(minHeight: 34)
        } else if let c = model.confirm {
            TimelineView(.animation(minimumInterval: 1.0 / 20)) { _ in
                ConfirmLine(summary: c.summary, remaining: c.remaining(at: FlickModel.now), total: c.total,
                            hovering: c.hoverStart != nil,
                            onApprove: { model.answerConfirm(true, source: $0) },
                            onCancel: { model.answerConfirm(false) })
                    .onHover { model.hoverConfirm($0) }
            }
            .frame(minHeight: 34)
        }
    }

    /// Done: one line, then back into the notch.
    var doneRow: some View {
        Button { withAnimation(Theme.Motion.morph) { strip.details = true } } label: {
            HStack(spacing: 10) {
                Image(systemName: model.state == .error ? "exclamationmark" : "checkmark")
                    .font(.system(size: 11, weight: .bold))
                    .foregroundStyle(model.state == .error ? Theme.Strip.stop : Theme.Strip.go)
                    .frame(width: 14)
                Text(doneLine).font(.system(size: 13.5, weight: .medium)).foregroundStyle(Theme.Strip.text)
                    .lineLimit(1).truncationMode(.tail)
                Spacer(minLength: 6)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .frame(height: 34)
        .accessibilityLabel(doneLine)
    }

    var doneLine: String {
        if model.state == .error { return model.labelText.isEmpty ? "Something went wrong" : model.labelText }
        if let a = state.answer, !a.isEmpty {
            let first = a.split(separator: "\n").first.map(String.init) ?? a
            return "Done: " + first
        }
        if !heardWords.isEmpty { return "Done: " + heardWords }
        return "Done"
    }

    /// Without a notch the row holds its own controls at the end.
    @ViewBuilder var trailingControls: some View {
        HStack(spacing: 4) {
            if model.state.busy && model.state != .listening { stopButton }
            if island == .ask { askControls }
            if island == .done { settingsButton }
        }
    }

    var settingsButton: some View { iconButton("gearshape", help: "Settings", action: openSettings) }

    /// Wide enough for the hint that takes their place while Flick listens.
    var askControls: some View {
        HStack(spacing: 4) {
            LinkTargetChip()
            AccessChip(fullAccess: Binding(get: { state.fullAccess }, set: { state.fullAccess = $0 }))
            settingsButton
        }
        .frame(minWidth: 84, alignment: .trailing)
    }

    // MARK: - Header: the Strip itself

    var stripWord: String {
        if model.state == .idle {
            switch state.status {
            case .connecting: return "Connecting"
            case .unreachable: return "Not connected"
            default: return "Ready"
            }
        }
        if model.state == .working, let n = stepProgress { return "Working \u{00B7} step \(n.0) of \(n.1)" }
        return model.labelText.isEmpty ? model.state.stripWord : model.labelText
    }

    /// (current step, steps) while a task runs.
    var stepProgress: (Int, Int)? {
        guard let t = state.current, !t.steps.isEmpty else { return nil }
        let done = t.steps.filter { $0.status == .done }.count
        return (min(t.steps.count, done + 1), t.steps.count)
    }

    @ViewBuilder var header: some View {
        if notch.present {
            notchHeader
        } else {
            plainHeader
        }
    }

    /// No notch: mark, word, accessory, hanging from under the menu bar.
    @ViewBuilder var updateMark: some View {
        if quietNotice && !showNotice {
            Image(systemName: "arrow.up.circle.fill")
                .font(.system(size: 13)).foregroundStyle(Theme.Strip.text)
                .accessibilityLabel("Update available")
        }
    }

    var plainHeader: some View {
        HStack(spacing: 9) {
            markView
            if state.handsFree { LiveDot(hearing: state.hearing) }
            Text(stripWord)
                .font(Theme.Typography.strip)
                .foregroundStyle(model.state == .idle ? Theme.Strip.text2 : Theme.Strip.text)
                .lineLimit(1)
                .contentTransition(.opacity)
                .accessibilityAddTraits(.updatesFrequently)
            updateMark
            stateAccessory
            // The ask island has its own Auto | Full access chip: show one label, not two.
            if state.fullAccess && island != .ask { FullAccessTag() }
            if expanded {
                Spacer(minLength: 6)
                headerTrailing
            }
            if !expanded && model.state.busy && model.state != .listening {
                stopButton
            }
        }
        .padding(.leading, expanded ? 16 : 13)
        .padding(.trailing, expanded ? 10 : (model.state.busy && model.state != .listening ? 5 : 14))
        .frame(height: expanded ? StripMetrics.headerHeight : StripMetrics.stripHeight)
        .contentShape(Rectangle())
        .onTapGesture { strip.toggle() }
        .help(expanded ? "" : "Ask Flick (\(state.workingOpenShortcut?.display ?? "click"))")
    }

    /// A notch: the camera sits in the middle, so content goes on the two
    /// wings. Idle: the mark on the left wing, a dot or a short word on the
    /// right; the wings stay equal so the shape stays centred on the notch.
    var notchHeader: some View {
        let open = island != .idle
        let height = notch.height
        let side = open ? (islandWidth - notch.width) / 2
            : max(StripMetrics.wingMin, rightWingWidth + 22)
        return HStack(spacing: 0) {
            HStack(spacing: 8) {
                markView
                if state.handsFree { LiveDot(hearing: state.hearing) }
                if open && state.fullAccess && island != .ask { FullAccessTag() }
            }
            .padding(.leading, open ? 16 : 12)
            .frame(width: side, alignment: .leading)
            Color.clear.frame(width: notch.width)
            Group {
                if open {
                    HStack(spacing: 4) {
                        if model.state.busy && model.state != .listening { stopButton }
                        if island == .ask { LinkTargetChip(); AccessChip(fullAccess: Binding(get: { state.fullAccess }, set: { state.fullAccess = $0 })) }
                        if island == .ask || island == .done || island == .details {
                            iconButton("gearshape", help: "Settings", action: openSettings)
                        }
                        if island == .details { iconButton("chevron.up", help: "Fewer details") { strip.details = false } }
                    }
                    .padding(.trailing, 10)
                } else {
                    notchStatus
                        .fixedSize()
                        .background(GeometryReader { g in
                            Color.clear.preference(key: WingWidthKey.self, value: g.size.width)
                        })
                        .padding(.trailing, 12)
                }
            }
            .frame(width: side, alignment: .trailing)
        }
        .frame(height: height, alignment: .center)
        .contentShape(Rectangle())
        .onTapGesture { if island == .idle || island == .ask { strip.toggle() } }
        .onPreferenceChange(WingWidthKey.self) { rightWingWidth = $0 }
        .help(expanded ? "" : "Ask Flick (\(state.workingOpenShortcut?.display ?? "click"))")
        .accessibilityElement(children: .contain)
        .accessibilityLabel(stripWord)
    }

    /// The right wing while idle in the notch.
    @ViewBuilder var notchStatus: some View {
        switch model.state {
        case .idle:
            Circle().fill(state.status == .connected ? Theme.Strip.text2 : Theme.Strip.stop).frame(width: 6, height: 6)
        case .listening:
            LevelBars(level: model.micLevel)
        case .working, .thinking:
            HStack(spacing: 6) {
                if let n = stepProgress {
                    Text("\(n.0)/\(n.1)").font(Theme.Typography.step.monospacedDigit()).foregroundStyle(Theme.Strip.text)
                }
                ThinkingDots()
            }
        case .waiting:
            Text("Waiting for you").font(.system(size: 12, weight: .medium)).foregroundStyle(Theme.Strip.text)
        case .done:
            Image(systemName: "checkmark").font(.system(size: 11, weight: .bold)).foregroundStyle(Theme.Strip.go)
        case .error:
            Circle().fill(Theme.Strip.stop).frame(width: 6, height: 6)
        default:
            stateAccessory
        }
    }

    var markView: some View {
        FlickMark(size: StripMetrics.markSize, color: Theme.Strip.text)
            .opacity(model.away && model.visible ? 0.28 : 1)  // the cursor is out doing something
            .animation(.easeOut(duration: 0.2), value: model.away)
            .background(GeometryReader { g in
                Color.clear.preference(key: StripMarkKey.self, value: g.frame(in: .named("strip")))
            })
    }

    @ViewBuilder var stateAccessory: some View {
        switch model.state {
        case .listening:
            LevelBars(level: model.micLevel)
        case .waiting:
            Circle().fill(Theme.Strip.text).frame(width: 6, height: 6)
        case .done:
            Image(systemName: "checkmark").font(.system(size: 10, weight: .bold)).foregroundStyle(Theme.Strip.go)
        case .error:
            Circle().fill(Theme.Strip.stop).frame(width: 6, height: 6)
        case .thinking, .working:
            ThinkingDots()
        default:
            EmptyView()
        }
    }

    var stopButton: some View {
        Button { state.stop() } label: {
            HStack(spacing: 5) {
                RoundedRectangle(cornerRadius: 1.5, style: .continuous).fill(Theme.Strip.stop).frame(width: 7, height: 7)
                Text("Stop").font(.system(size: 12, weight: .semibold)).foregroundStyle(Theme.Strip.text)
            }
            .fixedSize()
            .padding(.horizontal, 10)
            .frame(height: 24)
            .background(Capsule(style: .continuous).fill(Color.white.opacity(0.09)))
            .overlay(Capsule(style: .continuous).strokeBorder(Theme.Strip.lineStrong, lineWidth: 0.75))
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .help("Stop (Esc twice)")
        .accessibilityLabel("Stop task")
    }

    var headerTrailing: some View {
        HStack(spacing: 6) {
            if let t = state.current {
                TimelineView(.periodic(from: .now, by: 1)) { _ in
                    Text(elapsed(t.duration)).font(Theme.Typography.step.monospacedDigit()).foregroundStyle(Theme.Strip.text3)
                }
            }
            if model.state.busy && model.state != .listening { stopButton }
            iconButton("gearshape", help: "Settings", action: openSettings)
            iconButton("chevron.up", help: "Close (Esc)") { strip.collapse() }
        }
    }

    func iconButton(_ symbol: String, help: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: symbol).font(.system(size: 12, weight: .semibold)).foregroundStyle(Theme.Strip.text2)
                .frame(width: 26, height: 26)
                .background(Circle().fill(Color.white.opacity(0.0001)))
                .contentShape(Circle())
        }
        .buttonStyle(HoverCircle())
        .help(help)
        .accessibilityLabel(help)
    }

    // MARK: - The Card

    var card: some View {
        VStack(alignment: .leading, spacing: 0) {
            ScrollView(.vertical) {
                VStack(alignment: .leading, spacing: 12) {
                    notices
                    if let c = model.confirm {
                        TimelineView(.animation(minimumInterval: 1.0 / 20)) { _ in
                            let now = FlickModel.now
                            ConfirmBar(summary: c.summary, remaining: c.remaining(at: now), total: c.total,
                                       hovering: c.hoverStart != nil,
                                       onApprove: { model.answerConfirm(true, source: $0) },
                                       onCancel: { model.answerConfirm(false) })
                                .onHover { model.hoverConfirm($0) }
                        }
                        .transition(.opacity.combined(with: .scale(scale: 0.97, anchor: .top)))
                    }
                    askField
                    heard
                    if let t = shownTask { TaskSteps(task: t, countdown: state.countdown) }
                    if let a = state.answer { answerBlock(a) }
                    if shownTask == nil && state.answer == nil && !state.recent.isEmpty { recent }
                }
                .padding(.horizontal, 14)
                .padding(.top, 2)
                .padding(.bottom, 14)
            }
            .scrollBounceBehavior(.basedOnSize)
            .scrollIndicators(.never)
            .frame(maxHeight: StripMetrics.cardMaxHeight - StripMetrics.headerHeight - 92)
            .fixedSize(horizontal: false, vertical: true)
            footer
        }
        .animation(Theme.Motion.soft, value: model.confirm != nil)
        .animation(Theme.Motion.soft, value: state.answer)
    }

    /// The task in the Card: the running one, else the last one for a short while after it ended.
    var shownTask: TaskRecord? {
        if let c = state.current { return c }
        guard let last = state.tasks.first, let ended = last.ended, Date().timeIntervalSince(ended) < 90,
              !last.steps.isEmpty else { return nil }
        return last
    }

    @ViewBuilder var notices: some View {
        if let note = state.brainNote, state.status != .connected {
            let failed: Bool = { if case .unreachable = state.status { return true }; return false }()
            Notice(symbol: failed ? "exclamationmark.triangle.fill" : nil, tint: failed ? Theme.Strip.stop : Theme.Strip.text2,
                   text: note, action: failed ? ("Retry", { state.connect() }) : nil)
        }
        if let offer = state.modelOffer {
            VStack(alignment: .leading, spacing: 10) {
                Text(offer.note).font(.system(size: 12.5)).foregroundStyle(Theme.Strip.text)
                    .fixedSize(horizontal: false, vertical: true)
                HStack(spacing: 8) {
                    Button(offer.title) { if !state.acceptModelOffer() { openSettings() } }
                        .buttonStyle(CardButtonStyle(kind: .primary, height: 28)).fixedSize()
                    if offer.provider != nil {
                        Button("Other models", action: openSettings).buttonStyle(CardButtonStyle(kind: .quiet, height: 28)).fixedSize()
                    }
                }
            }
            .padding(12)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(RoundedRectangle(cornerRadius: 14, style: .continuous).fill(Theme.Strip.raised))
            .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).stroke(Theme.Strip.lineStrong, lineWidth: 0.75))
            .onAppear { if state.chatgptSignIn == .unchecked { state.checkChatGPTPlan() } }
        }
        if let note = state.talkMovedNote ?? state.shortcutNote {
            Notice(symbol: "keyboard", tint: Theme.Strip.text2, text: note,
                   action: state.talkMovedNote != nil ? ("OK", { state.talkMovedNote = nil }) : ("Change", openSettings))
        }
    }

    /// The input: text, or voice (the mic at the right, or Command-D).
    var askField: some View {
        HStack(spacing: 8) {
            ZStack(alignment: .leading) {
                if state.draft.isEmpty {
                    Text(state.micActive ? "Listening\u{2026}" : "Ask Flick")
                        .font(.system(size: 14)).foregroundStyle(Theme.Strip.text3).allowsHitTesting(false)
                }
                TextField("", text: $state.draft)
                    .textFieldStyle(.plain)
                    .font(.system(size: 14))
                    .foregroundStyle(Theme.Strip.text)
                    .tint(Theme.Strip.signal)
                    .focused($askFocused)
                    .onSubmit { strip.submit() }
                    .accessibilityLabel("Ask Flick")
            }
            if !state.draft.isEmpty {
                Keycap(text: "\u{21A9}", onInk: true).transition(.opacity)
            }
            Group {
                ZStack {
                    Circle().fill(state.micActive ? Theme.Strip.primary : Color.white.opacity(0.08))
                    Circle().strokeBorder(state.micActive ? Color.clear : Theme.Strip.lineStrong, lineWidth: 0.75)
                    if state.micActive {
                        LevelBars(level: model.micLevel, color: Theme.Strip.onPrimary).scaleEffect(0.8)
                    } else {
                        Image(systemName: "mic.fill").font(.system(size: 12, weight: .semibold)).foregroundStyle(Theme.Strip.text)
                    }
                }
                .frame(width: 30, height: 30)
                .contentShape(Circle())
            }
            .modifier(MicPress(state: state))
            .accessibilityElement()
            .accessibilityAddTraits(.isButton)
            .accessibilityAction { state.micButtonTapped() }
            .accessibilityLabel(state.micActive ? "Turn the microphone off" : "Turn the microphone on")
            .help(state.micActive ? "Microphone on: Flick is listening. Click to turn it off (\u{2318}D)"
                : "Turn the microphone on (\u{2318}D), or \(state.listenHint.lowercasedFirst) from any app")
        }
        .padding(.leading, 14)
        .padding(.trailing, 8)
        .frame(height: 46)
        .background(RoundedRectangle(cornerRadius: 14, style: .continuous).fill(Theme.Strip.field))
        .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous)
            .strokeBorder(askFocused ? Theme.Strip.signal : Theme.Strip.lineStrong,
                          lineWidth: askFocused ? 1.5 : 0.75))
        .background(RoundedRectangle(cornerRadius: 17, style: .continuous)
            .fill(Theme.Strip.signalGlow).padding(-3).opacity(askFocused ? 1 : 0))
        .animation(.easeOut(duration: 0.15), value: askFocused)
        .animation(.easeOut(duration: 0.15), value: state.draft.isEmpty)
    }

    /// What Flick heard (live) and what it said.
    @ViewBuilder var heard: some View {
        if let b = model.bubble {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Text(b.style == .transcript ? "You" : "Flick")
                    .font(.system(size: 11, weight: .semibold)).foregroundStyle(Theme.Strip.text3)
                    .frame(width: 34, alignment: .leading)
                HStack(spacing: 1) {
                    Text(b.style == .transcript ? "\u{201C}\(b.text)\u{201D}" : b.text)
                        .font(.system(size: 13.5, weight: b.style == .transcript ? .regular : .medium))
                        .foregroundStyle(b.style == .transcript ? Theme.Strip.text2 : Theme.Strip.text)
                        .fixedSize(horizontal: false, vertical: true)
                        .textSelection(.enabled)
                    if b.style == .transcript && model.state == .listening {
                        Caret()
                    }
                }
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 4)
            .transition(.opacity)
        }
    }

    func answerBlock(_ text: String) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text(state.answerIsProblem ? "What happened" : "Answer")
                    .font(.system(size: 11, weight: .semibold)).foregroundStyle(Theme.Strip.text3)
                Spacer()
                Button { state.answer = nil } label: {
                    Image(systemName: "xmark").font(.system(size: 9.5, weight: .bold)).foregroundStyle(Theme.Strip.text3)
                        .frame(width: 20, height: 20).contentShape(Circle())
                }
                .buttonStyle(HoverCircle())
                .accessibilityLabel("Dismiss")
            }
            Text(verbatim: text).font(.system(size: 13.5)).foregroundStyle(Theme.Strip.text).lineSpacing(2)
                .fixedSize(horizontal: false, vertical: true).textSelection(.enabled)
                .frame(maxWidth: .infinity, alignment: .leading)
            HStack(spacing: 8) {
                Button("Copy") { state.copyAnswer() }.buttonStyle(CardButtonStyle(kind: .secondary, height: 28)).fixedSize()
                if !state.answerIsProblem {  // an error is for reading, never for typing into an app
                    Button("Insert") { state.insertAnswer() }.buttonStyle(CardButtonStyle(kind: .secondary, height: 28)).fixedSize()
                        .help("Types the answer into the field you were in, through the safety checks, in the current mode.")
                }
                Spacer()
                if let note = state.answerNote { Text(note).font(.system(size: 11)).foregroundStyle(Theme.Strip.text3) }
            }
        }
        .padding(14)
        .background(RoundedRectangle(cornerRadius: 16, style: .continuous).fill(Theme.Strip.raised))
        .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).stroke(Theme.Strip.line, lineWidth: 0.75))
    }

    var recent: some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack {
                Text("Recent").font(.system(size: 11, weight: .semibold)).foregroundStyle(Theme.Strip.text3)
                Spacer()
                Button("See all", action: openHistory).buttonStyle(CardButtonStyle(kind: .quiet, height: 20)).fixedSize()
            }
            .padding(.horizontal, 4)
            .padding(.bottom, 2)
            ForEach(state.recent) { t in
                HStack(spacing: 10) {
                    Circle().fill(t.landed ? Theme.Strip.go : Theme.Strip.text3).frame(width: 5, height: 5)
                    Text(t.title).font(.system(size: 13)).foregroundStyle(Theme.Strip.text).lineLimit(1).truncationMode(.middle)
                    Spacer()
                    Text(ago(t.started)).font(Theme.Typography.step).foregroundStyle(Theme.Strip.text3)
                }
                .padding(.horizontal, 4)
                .frame(height: 28)
                .accessibilityElement(children: .combine)
            }
        }
    }

    var footer: some View {
        VStack(spacing: 0) {
            Rectangle().fill(Theme.Strip.line).frame(height: 0.75)
            HStack(spacing: 10) {
                InkModeSegments(mode: $state.mode)
                Spacer(minLength: 4)
            }
            .padding(.horizontal, 14)
            .padding(.top, 10)
            HStack(spacing: 6) {
                AccessSwitch(fullAccess: Binding(get: { state.fullAccess }, set: { state.fullAccess = $0 }))
                    .padding(.trailing, 4)
                if state.status == .connected {
                    Circle().fill(state.menuBarActivity.isActive ? Theme.Strip.go : Theme.Strip.text3).frame(width: 5, height: 5)
                    Text(state.sendingText).lineLimit(1).truncationMode(.tail)
                } else {
                    Text(modeNote).lineLimit(1)
                }
                Spacer(minLength: 8)
                Button("History", action: openHistory).buttonStyle(CardButtonStyle(kind: .quiet, height: 20)).fixedSize()
            }
            .font(.system(size: 11))
            .foregroundStyle(Theme.Strip.text3)
            .padding(.horizontal, 14)
            .padding(.top, 8)
            .padding(.bottom, 11)
        }
    }

    var modeNote: String {
        BrainLaunch.provider(named: state.provider).scripted && state.mode != .guide
            ? "The Demo model always runs as a dry run." : state.mode.note
    }

    func elapsed(_ s: Double) -> String { String(format: "%d:%02d", Int(s) / 60, Int(s) % 60) }

    func ago(_ d: Date) -> String {
        let s = Date().timeIntervalSince(d)
        if s < 3600 { return "\(max(1, Int(s / 60))) m" }
        if s < 86400 { return "\(Int(s / 3600)) h" }
        let f = DateFormatter()
        f.dateFormat = "EEE"
        return f.string(from: d)
    }
}

// MARK: - Pieces

/// The numbered steps of a task: `1  Open Calculator  ✓`.
struct TaskSteps: View {
    let task: TaskRecord
    let countdown: Int

    var body: some View {
        TimelineView(.periodic(from: .now, by: 0.1)) { ctx in
            let time = ctx.date.timeIntervalSinceReferenceDate
            VStack(alignment: .leading, spacing: 0) {
                HStack(spacing: 8) {
                    Text(task.title).font(.system(size: 13, weight: .semibold)).foregroundStyle(Theme.Strip.text).lineLimit(1)
                    Spacer(minLength: 8)
                    Text(statusWord).font(.system(size: 11, weight: .medium)).foregroundStyle(statusColor)
                }
                .padding(.bottom, 6)
                ForEach(Array(task.steps.enumerated()), id: \.element.id) { i, s in
                    row(i + 1, s, time: time)
                        .transition(.opacity.combined(with: .offset(y: -4)))
                }
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 12)
            .background(RoundedRectangle(cornerRadius: 16, style: .continuous).fill(Theme.Strip.raised))
            .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).stroke(Theme.Strip.line, lineWidth: 0.75))
            .animation(Theme.Motion.soft, value: task.steps)
        }
    }

    var statusWord: String {
        switch task.state {
        case "active": return task.steps.contains { $0.status == .waiting } ? "Waiting for you" : "Working"
        case "done": return "Done"
        case "stopped": return "Stopped"
        default: return task.state.capitalized
        }
    }

    var statusColor: Color {
        switch task.state {
        case "active": return Theme.Strip.text2
        case "done": return Theme.Strip.go
        default: return Theme.Strip.text3
        }
    }

    func row(_ n: Int, _ s: Step, time: Double) -> some View {
        let active = s.status == .active || s.status == .waiting
        return HStack(spacing: 10) {
            Text("\(n)")
                .font(Theme.Typography.step)
                .foregroundStyle(active ? Theme.Strip.signal : Theme.Strip.text3)
                .frame(width: 16, alignment: .trailing)
            Text(s.text)
                .font(.system(size: 13, weight: active ? .semibold : .regular))
                .foregroundStyle(s.status == .todo ? Theme.Strip.text3 : (active ? Theme.Strip.text : Theme.Strip.text2))
                .lineLimit(1)
                .truncationMode(.tail)
            Spacer(minLength: 6)
            trailing(s, time: time)
        }
        .frame(height: 28)
        .background(alignment: .leading) {
            if active {
                RoundedRectangle(cornerRadius: 1, style: .continuous).fill(Theme.Strip.signal)
                    .frame(width: 2, height: 14).offset(x: -14)
            }
        }
        .accessibilityElement(children: .combine)
        .accessibilityLabel("Step \(n), \(s.text)")
        .accessibilityValue(s.status.rawValue)
    }

    @ViewBuilder func trailing(_ s: Step, time: Double) -> some View {
        switch s.status {
        case .done:
            HStack(spacing: 8) {
                if s.totalMs > 0 {
                    Text(String(format: "%.1f s", s.totalMs / 1000)).font(Theme.Typography.step.monospacedDigit())
                        .foregroundStyle(Theme.Strip.text3)
                }
                Image(systemName: "checkmark").font(.system(size: 10, weight: .bold)).foregroundStyle(Theme.Strip.text2)
            }
        case .active:
            Spinner(time: time)
        case .waiting:
            Text("Waiting").font(.system(size: 11, weight: .medium)).foregroundStyle(Theme.Strip.signal)
        case .failed:
            Image(systemName: "xmark").font(.system(size: 10, weight: .bold)).foregroundStyle(Theme.Strip.stop)
        case .todo:
            EmptyView()
        }
    }
}

/// A small arc that turns (no system spinner on ink).
/// Always listening is on: a small green dot beside the mark (green is the
/// status colour for on). Brighter while it hears speech; no idle animation.
/// The microphone is on: a steady dot. Hearing him: a ring pulses around it,
/// so the two never look the same, and neither looks like working.
struct LiveDot: View {
    var hearing: Bool

    var body: some View {
        TimelineView(.animation(minimumInterval: 1.0 / 30, paused: !hearing)) { ctx in
            let t = ctx.date.timeIntervalSinceReferenceDate
            let phase = Theme.Motion.reduce ? 0.5 : (t.truncatingRemainder(dividingBy: 0.9)) / 0.9
            ZStack {
                if hearing {
                    Circle().stroke(Theme.Strip.go, lineWidth: 1.2)
                        .frame(width: 6 + 7 * phase, height: 6 + 7 * phase)
                        .opacity(1 - phase)
                }
                Circle().fill(Theme.Strip.go).frame(width: 6, height: 6)
            }
            .frame(width: 13, height: 13)
        }
        .accessibilityElement()
        .accessibilityLabel(hearing ? "Microphone on, hearing you" : "Microphone on")
    }
}

struct Spinner: View {
    let time: Double
    var body: some View {
        Circle().trim(from: 0, to: 0.7)
            .stroke(Theme.Strip.text2, style: StrokeStyle(lineWidth: 1.6, lineCap: .round))
            .frame(width: 11, height: 11)
            .rotationEffect(.degrees(Theme.Motion.reduce ? 0 : (time * 360).truncatingRemainder(dividingBy: 360)))
            .accessibilityHidden(true)
    }
}

/// Three dots that breathe in turn while Flick thinks or works.
struct ThinkingDots: View {
    var body: some View {
        TimelineView(.animation(minimumInterval: 1.0 / 30)) { ctx in
            let t = ctx.date.timeIntervalSinceReferenceDate
            HStack(spacing: 3) {
                ForEach(0..<3) { i in
                    Circle().fill(Theme.Strip.text)
                        .frame(width: 3.5, height: 3.5)
                        .opacity(Theme.Motion.reduce ? 0.7 : 0.25 + 0.75 * max(0, sin(t * 4.2 - Double(i) * 0.7)))
                }
            }
        }
        .accessibilityHidden(true)
    }
}

/// Five bars that follow the microphone level.
struct LevelBars: View {
    let level: Double
    var color: Color = Theme.Strip.text
    var body: some View {
        TimelineView(.animation(minimumInterval: 1.0 / 30)) { ctx in
            let t = ctx.date.timeIntervalSinceReferenceDate
            HStack(alignment: .center, spacing: 2) {
                ForEach(0..<5) { i in
                    let wobble = Theme.Motion.reduce ? 0.5 : 0.5 + 0.5 * sin(t * 9 + Double(i) * 1.3)
                    let shape = [0.55, 0.8, 1.0, 0.8, 0.55][i]
                    Capsule().fill(color)
                        .frame(width: 2.2, height: 3 + 11 * min(1, level * 1.6) * shape * (0.6 + 0.4 * wobble))
                }
            }
            .frame(height: 14)
        }
        .accessibilityHidden(true)
    }
}

struct Caret: View {
    var body: some View {
        TimelineView(.periodic(from: .now, by: 0.5)) { ctx in
            Rectangle().fill(Theme.Strip.text).frame(width: 1.5, height: 15)
                .opacity(Int(ctx.date.timeIntervalSinceReferenceDate * 2) % 2 == 0 ? 1 : 0)
        }
        .accessibilityHidden(true)
    }
}

/// A one-line notice on the Card, with an optional action.
struct Notice: View {
    var symbol: String?
    var tint: Color
    var text: String
    var action: (String, () -> Void)?
    var body: some View {
        HStack(alignment: .top, spacing: 8) {
            if let symbol {
                Image(systemName: symbol).font(.system(size: 11)).foregroundStyle(tint).padding(.top, 1)
            } else {
                Spinner(time: Date().timeIntervalSinceReferenceDate)
            }
            Text(text).font(.system(size: 12)).foregroundStyle(Theme.Strip.text2)
                .fixedSize(horizontal: false, vertical: true).textSelection(.enabled)
            Spacer(minLength: 0)
            if let action {
                Button(action.0, action: action.1).buttonStyle(CardButtonStyle(kind: .quiet, height: 20)).fixedSize()
            }
        }
        .padding(.horizontal, 4)
        .accessibilityElement(children: .combine)
    }
}

/// Guide | Drive | Dry run, small, on ink.
struct InkModeSegments: View {
    @Binding var mode: InputMode
    var body: some View {
        HStack(spacing: 1) {
            ForEach(InputMode.flickOrder, id: \.self) { m in
                Button { mode = m } label: {
                    Text(m.title)
                        .font(.system(size: 11.5, weight: mode == m ? .semibold : .regular))
                        .foregroundStyle(mode == m ? Theme.Strip.onPrimary : Theme.Strip.text2)
                        .padding(.horizontal, 9)
                        .frame(height: 24)
                        .background { if mode == m { Capsule(style: .continuous).fill(Theme.Strip.primary) } }
                        .contentShape(Capsule())
                }
                .buttonStyle(.plain)
                .help(m.note)
                .accessibilityLabel(m.title)
                .accessibilityAddTraits(mode == m ? .isSelected : [])
            }
        }
        .padding(2)
        .background(Capsule(style: .continuous).fill(Theme.Strip.line))
        .animation(Theme.Motion.snappy, value: mode)
    }
}

struct HoverCircle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        HoverCircleBody(configuration: configuration)
    }
    struct HoverCircleBody: View {
        let configuration: ButtonStyleConfiguration
        @ViewState var hover = false
        var body: some View {
            configuration.label
                .background(Circle().fill(Color.white.opacity(configuration.isPressed ? 0.14 : (hover ? 0.08 : 0))))
                .onHover { hover = $0 }
        }
    }
}

/// What the Strip shows and where it is: the controller's side of the view.
final class StripPresenter: ObservableObject {
    @Published var expanded = false
    /// The step list, opened by a click on the island's line.
    @Published var details = false
    @Published var focusToken = 0
    /// The visible shape and the mark, in the panel's top-left coordinates.
    @Published var shapeFrame: CGRect = .null
    @Published var markFrame: CGRect = .null
    /// The screen's notch (none: the Strip hangs under the menu bar).
    @Published var screenSize = CGSize(width: 1440, height: 900)
    @Published var notch = NotchGeometry.none
    @Published var hovering = false
    @Published private var minimizedKey: String?
    private var countingKey: String?
    private var secondsShown = 0

    func minimized(_ key: String) -> Bool { minimizedKey == key }

    func resetNotice() {
        minimizedKey = nil
        countingKey = nil
        secondsShown = 0
    }

    func tickNotice(_ key: String) {
        if countingKey != key {
            resetNotice()
            countingKey = key
        }
        secondsShown += 1
        if secondsShown >= 20 { minimizedKey = key }
    }

    var submit: () -> Void = {}
    var onToggle: () -> Void = {}
    var onCollapse: () -> Void = {}

    func toggle() { onToggle() }
    func collapse() { onCollapse() }
}


/// The notch of the screen the Strip is on.
struct NotchGeometry: Equatable {
    var width: CGFloat
    var height: CGFloat
    var present: Bool { width > 0 }
    static let none = NotchGeometry(width: 0, height: StripMetrics.stripHeight)

    /// From `NSScreen.safeAreaInsets` and the areas beside the notch.
    static func of(_ screen: NSScreen) -> NotchGeometry {
        let top = screen.safeAreaInsets.top
        guard top > 0, let left = screen.auxiliaryTopLeftArea, let right = screen.auxiliaryTopRightArea else { return .none }
        let width = screen.frame.width - left.width - right.width
        return width > 0 ? NotchGeometry(width: width, height: top) : .none
    }
}

struct WingWidthKey: PreferenceKey {
    static var defaultValue: CGFloat = 0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) { value = max(value, nextValue()) }
}

/// The Strip's outline: square top (against the screen edge or the menu
/// bar), rounded bottom corners.
struct NotchShape: InsettableShape {
    var bottomRadius: CGFloat
    var inset: CGFloat = 0

    var animatableData: CGFloat {
        get { bottomRadius }
        set { bottomRadius = newValue }
    }

    func path(in rect: CGRect) -> Path {
        let r = rect.insetBy(dx: inset, dy: inset)
        let rad = min(bottomRadius, r.height / 2, r.width / 2)
        var p = Path()
        p.move(to: CGPoint(x: r.minX, y: r.minY))
        p.addLine(to: CGPoint(x: r.maxX, y: r.minY))
        p.addLine(to: CGPoint(x: r.maxX, y: r.maxY - rad))
        p.addArc(tangent1End: CGPoint(x: r.maxX, y: r.maxY), tangent2End: CGPoint(x: r.maxX - rad, y: r.maxY), radius: rad)
        p.addLine(to: CGPoint(x: r.minX + rad, y: r.maxY))
        p.addArc(tangent1End: CGPoint(x: r.minX, y: r.maxY), tangent2End: CGPoint(x: r.minX, y: r.maxY - rad), radius: rad)
        p.closeSubpath()
        return p
    }

    func inset(by amount: CGFloat) -> NotchShape { NotchShape(bottomRadius: max(0, bottomRadius - amount), inset: inset + amount) }
}

/// "Full access" in the header: no confirmations.
struct FullAccessTag: View {
    var body: some View {
        Text("Full access").font(.system(size: 10.5, weight: .semibold))
            .foregroundStyle(Theme.Strip.text)
            .padding(.horizontal, 7).frame(height: 18)
            .overlay(Capsule(style: .continuous).strokeBorder(Theme.Strip.lineStrong, lineWidth: 1))
            .fixedSize()
            .accessibilityLabel("Full access: Flick does not ask before risky steps")
    }
}

/// Auto | Full access, small, in the Card's footer.
struct AccessSwitch: View {
    @Binding var fullAccess: Bool

    var body: some View {
        HStack(spacing: 0) {
            item("Auto", on: !fullAccess) { fullAccess = false }
            item("Full access", on: fullAccess) { fullAccess = true }
        }
        .padding(2)
        .background(Capsule(style: .continuous).fill(Color.white.opacity(0.07)))
        .overlay(Capsule(style: .continuous).strokeBorder(Theme.Strip.line, lineWidth: 1))
        .fixedSize()
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Access")
        .accessibilityValue(fullAccess ? "Full access: never asks" : "Auto: asks before risky steps")
        .accessibilityAdjustableAction { _ in fullAccess.toggle() }
    }

    func item(_ title: String, on: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(title).font(.system(size: 10.5, weight: on ? .semibold : .medium))
                .foregroundStyle(on ? Theme.Strip.onPrimary : Theme.Strip.text2)
                .padding(.horizontal, 8).frame(height: 18)
                .background(Capsule(style: .continuous).fill(on ? Theme.Strip.primary : Color.clear))
                .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .help(title == "Auto" ? "Asks before deleting, paying, sending or signing out" : "Never asks")
    }
}

/// A small white dot that breathes while a task runs (no glow).
struct ProgressDot: View {
    var body: some View {
        TimelineView(.animation(minimumInterval: 1.0 / 30)) { ctx in
            let t = ctx.date.timeIntervalSinceReferenceDate
            let k = (sin(t * 4) + 1) / 2
            Circle().fill(Theme.Strip.text).frame(width: 6, height: 6)
                .opacity(0.45 + 0.55 * k)
                .frame(width: 14, height: 14)
        }
        .accessibilityHidden(true)
    }
}

/// A live waveform: bars that follow the microphone level.
/// The mic button's press: the microphone turns on or off when the pointer
/// goes down (AppState.micButtonDown). ⌘D does the same.
struct MicPress: ViewModifier {
    let state: AppState
    @GestureState private var down = false

    func body(content: Content) -> some View {
        content
            .gesture(DragGesture(minimumDistance: 0).updating($down) { _, down, _ in down = true })
            .onChange(of: down) { _, d in if d { state.micButtonDown() } }
            .background {
                Button("") { state.micButtonTapped() }
                    .buttonStyle(.plain).keyboardShortcut("d", modifiers: .command)
                    .opacity(0).allowsHitTesting(false).accessibilityHidden(true)
            }
    }
}

struct Waveform: View {
    let level: Double
    var bars = 14
    var body: some View {
        TimelineView(.animation(minimumInterval: 1.0 / 30)) { ctx in
            let t = ctx.date.timeIntervalSinceReferenceDate
            HStack(spacing: 2) {
                ForEach(0..<bars, id: \.self) { i in
                    let wave = (sin(t * 9 + Double(i) * 0.75) + 1) / 2
                    let h = 3 + 15 * min(1, level * 1.6) * (0.35 + 0.65 * wave)
                    Capsule().fill(Theme.Strip.text).frame(width: 2, height: h)
                }
            }
            .frame(height: 20)
        }
        .accessibilityHidden(true)
    }
}

/// Auto | Full access as a tiny chip in the island (click to switch).
struct AccessChip: View {
    @Binding var fullAccess: Bool
    var body: some View {
        Button { fullAccess.toggle() } label: {
            Text(fullAccess ? "Full access" : "Auto")
                .font(.system(size: 10.5, weight: .semibold))
                .foregroundStyle(fullAccess ? Theme.Strip.onPrimary : Theme.Strip.text2)
                .padding(.horizontal, 8).frame(height: 20)
                .background(Capsule(style: .continuous).fill(fullAccess ? Theme.Strip.primary : Color.white.opacity(0.07)))
                .overlay(Capsule(style: .continuous).strokeBorder(fullAccess ? Color.clear : Theme.Strip.line, lineWidth: 1))
                .fixedSize()
        }
        .buttonStyle(.plain)
        .help(fullAccess ? "Full access: never asks. Click for Auto." : "Auto: asks before deleting, paying, sending or signing out. Click for Full access.")
        .accessibilityLabel("Access")
        .accessibilityValue(fullAccess ? "Full access" : "Auto")
    }
}
