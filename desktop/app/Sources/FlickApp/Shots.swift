import AppKit
import FlickClient
import FlickCore
import SwiftUI

/// `FlickApp --shot NAME`: render one surface with sample data so the design
/// can be checked. No brain, no microphone, no prompts, no input injected.
///
/// The Strip, the Card and the cursor are drawn on a private stage: a
/// window of their own with a plain backdrop and a sample app, so a
/// screenshot of that one window (`screencapture -l`) never contains
/// anything of the user's own screen.
///
///   strip       the idle Strip
///   card        the Card with a typed task
///   steps       the Card mid-task, numbered steps
///   confirm     the Card asking before a risky step
///   listening   the Card while it listens (live transcript)
///   answer      the Card with an answer
///   cursor      the logo cursor pointing at a target, with its tag and ring
///   onboarding[-STEP], settings[-PAGE], history, disclosure: the windows
///   settings-updates-STATE  Updates in one state: uptodate, nomacbuild, checking, available,
///                           downloading, ready, installing, failed
enum Shots {
    static var keep: [AnyObject] = []
    static let suite = "dev.flick.desktop.shots"

    /// Sample settings go to a throwaway suite. They used to go to the user's
    /// own settings: a shot of the dry-run page left the real install on the
    /// Demo model, which plans and never acts.
    static func isolateSettings(store given: UserDefaults? = nil) {
        guard let store = given ?? UserDefaults(suiteName: suite) else { exit(2) }
        if given == nil { store.removePersistentDomain(forName: suite) }
        AppState.store = store
        HistoryStore.enabled = false
    }

    static let stageNames: Set<String> = ["strip", "card", "steps", "confirm", "listening", "answer", "cursor", "full",
                                          "notch-strip", "notch-card", "notch-steps", "notch-working", "notch-confirm", "notch-full",
                                          "notch-listening", "notch-answer", "full-card", "notch-full-card"]

    static func run(name: String, argv: [String]) {
        isolateSettings()
        let app = NSApplication.shared
        app.setActivationPolicy(.accessory)
        if let i = argv.firstIndex(of: "--theme"), i + 1 < argv.count {
            app.appearance = NSAppearance(named: argv[i + 1] == "dark" ? .darkAqua : .aqua)
        }
        let state = sample()
        let w: NSWindow
        if stageNames.contains(name) {
            w = stage(name, state: state)
        } else if name == "onboarding" || name.hasPrefix("onboarding-") {
            let step = OnboardingRender.step(named: String(name.dropFirst("onboarding".count).drop { $0 == "-" }))
            w = AppWindows.make("onboarding", state: state)
            let host = NSHostingController(rootView: OnboardingView(state: state, flow: .walked(to: step)))
            host.sizingOptions = []
            w.contentViewController = host
            w.setContentSize(OnboardingView.size)
            w.titlebarAppearsTransparent = true
            w.titleVisibility = .hidden
        } else if name.hasPrefix("settings-") {
            var pageName = String(name.dropFirst("settings-".count))
            if pageName.hasPrefix("updates-") {
                // settings-updates-STATE: the Updates page in one state, without the network.
                previewUpdate(String(pageName.dropFirst("updates-".count)))
                pageName = "updates"
            }
            let page = SettingsView.Page(rawValue: pageName) ?? .general
            w = AppWindows.make("settings", state: state)
            let host = NSHostingController(rootView: SettingsView(state: state, page: page))
            host.sizingOptions = []
            w.contentViewController = host
            w.setContentSize(SettingsView.size)
        } else {
            w = AppWindows.make(name, state: state)
        }
        w.level = .floating
        w.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        w.center()
        w.orderFrontRegardless()
        keep.append(w)
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.2) {
            let mainH = CGDisplayBounds(CGMainDisplayID()).height
            let f = w.frame
            let s = String(format: "%.0f,%.0f,%.0f,%.0f", f.minX, mainH - f.maxY, f.width, f.height)
            // Window id for `screencapture -l` (captures only this window).
            if let i = argv.firstIndex(of: "--frame-file"), i + 1 < argv.count {
                try? String(w.windowNumber).write(toFile: argv[i + 1], atomically: true, encoding: .utf8)
            }
            print("window \(w.windowNumber) \(s)")
        }
        let seconds = argv.firstIndex(of: "--seconds").flatMap { Double(argv[$0 + 1]) } ?? 5
        DispatchQueue.main.asyncAfter(deadline: .now() + seconds) { exit(0) }
        app.run()
    }

    /// The Updates page states for `settings-updates-STATE`.
    static func previewUpdate(_ state: String) {
        MainActor.assumeIsolated { previewUpdateOnMain(state) }
    }

    @MainActor static func previewUpdateOnMain(_ state: String) {
        let u = Updater.shared
        let at = Calendar.current.date(bySettingHour: 9, minute: 41, second: 0, of: Date())
        // The version offered: one patch past this one.
        let v = ReleaseVersion(u.current).map { "\($0.major).\($0.minor).\($0.patch + 1)" } ?? "0.2.1"
        switch state {
        case "checking": u.preview(.checking)
        case "nomacbuild": u.preview(.noMacBuild(v), checked: at)
        case "available": u.preview(.available(v), checked: at)
        case "downloading": u.preview(.downloading(v), checked: at)
        case "ready": u.preview(.ready(v), checked: at)
        case "installing": u.preview(.installing(v), checked: at)
        case "failed": u.preview(.failed("Update not installed: Flick-mac-\(v).zip doesn't match its SHA-256 in SHA256SUMS.txt."), checked: at)
        default: u.preview(.upToDate(u.current), checked: at)
        }
    }

    // MARK: - The stage

    static let stageSize = CGSize(width: 900, height: 600)

    static func stage(_ full: String, state: AppState) -> NSWindow {
        let model = state.overlay.model
        let presenter = StripPresenter()
        let notched = full.hasPrefix("notch-")
        var name = notched ? String(full.dropFirst("notch-".count)) : full
        // Notched: the camera housing sits in the menu bar and the Strip hangs under it.
        if name == "full" { state.fullAccess = true; name = "steps" }
        if name == "full-card" { state.fullAccess = true; name = "card" }  // the ask island in Full access
        if name == "working" {  // idle shape in the notch while a task runs
            presenter.expanded = false
            name = "steps"
        } else {
            presenter.expanded = name != "strip"
        }
        let size = stageSize
        switch name {
        case "card":
            state.draft = "Open Calculator and add 47 and 38"
            state.tasks = Array(state.tasks.dropFirst())
            model.set(state: .idle)
        case "steps":
            model.set(state: .working, text: "Working")
            state.tasks[0] = calculatorTask(waiting: false)
        case "confirm":
            model.set(state: .waiting, text: "Waiting for you")
            state.tasks[0] = mailTask()
            model.fly(to: CGPoint(x: 600, y: 400))  // out on the target, so the question sits at the cursor
            model.requestConfirm(id: "shot", summary: "Send the email to Sam Lee", countdown: 8)
        case "listening":
            state.handsFree = true
            state.hearing = true
            model.set(state: .listening)
            model.transcript("open calculator and add forty seven and thirty eight")
            model.setMicLevel(0.6)
            state.tasks = Array(state.tasks.dropFirst())
        case "answer":
            state.tasks[0] = calculatorTask(waiting: false, done: true)
            model.set(state: .done)
            state.answer = "47 + 38 = 85. Calculator shows the result."
        case "cursor":
            model.set(state: .working, text: "Working")
            var t = calculatorTask(waiting: false)
            t.steps[1].status = .done
            t.steps[1].act = 640
            t.steps[2].status = .active
            state.tasks[0] = t
        default:
            model.set(state: .idle)
            state.tasks = Array(state.tasks.dropFirst())
        }
        let view = StageView(state: state, model: model, presenter: presenter, showCursor: name == "cursor" || name == "confirm", notched: notched)
            .frame(width: size.width, height: size.height)
            .environment(\.glassBlending, .withinWindow)
            .environment(\.colorScheme, NSApp.effectiveAppearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua ? .dark : .light)
        let w = NSWindow(contentRect: NSRect(origin: .zero, size: size), styleMask: [.borderless], backing: .buffered, defer: false)
        w.isOpaque = true
        w.hasShadow = false
        w.contentView = NSHostingView(rootView: view)
        // Keep the model ticking (countdown, mic level) without the overlay windows.
        let t = Timer(timeInterval: 1.0 / 30, repeats: true) { _ in
            let c = model.confirm
            model.advance(now: FlickModel.now)
            if c != nil && model.confirm == nil { model.requestConfirm(id: "shot", summary: "Send the email to Sam Lee", countdown: 8) }
        }
        RunLoop.main.add(t, forMode: .common)
        keep.append(t)
        return w
    }

    static func calculatorTask(waiting: Bool, done: Bool = false) -> TaskRecord {
        let now = Date()
        func step(_ id: String, _ text: String, _ st: Step.Status, _ ms: Double = 0) -> Step {
            var x = Step(id: id, line: "", text: text, status: st)
            if ms > 0 { x.act = ms }
            return x
        }
        var t = TaskRecord(id: "c", title: "Add 47 and 38 in Calculator", state: done ? "done" : "active",
                           started: now.addingTimeInterval(-7), ended: done ? now : nil, mode: "drive")
        t.steps = [
            step("1", "Open Calculator", .done, 820),
            step("2", "Type 47 + 38", done ? .done : .active, done ? 640 : 0),
            step("3", "Press =", done ? .done : .todo, done ? 210 : 0),
            step("4", "Read the result", done ? .done : .todo, done ? 380 : 0),
        ]
        return t
    }

    static func mailTask() -> TaskRecord {
        var t = TaskRecord(id: "m", title: "Reply to Sam about Thursday", state: "active",
                           started: Date().addingTimeInterval(-12), mode: "drive")
        func step(_ id: String, _ text: String, _ st: Step.Status, _ ms: Double = 0) -> Step {
            var x = Step(id: id, line: "", text: text, status: st)
            if ms > 0 { x.act = ms }
            return x
        }
        t.steps = [
            step("1", "Open Mail", .done, 700),
            step("2", "Find Sam's message", .done, 1300),
            step("3", "Write the reply", .done, 2100),
            step("4", "Send", .waiting),
        ]
        return t
    }

    /// Sample tasks for the windows. Never saved to disk.
    static func sample() -> AppState {
        let s = AppState.shared
        s.keyIsSaved = { _ in true }  // the sample has a working model: no Keychain read, no offer
        s.chatgptSignIn = .missing  // and the Codex CLI is never run for a shot
        s.agentAccounts = [.codex: .signedIn, .claude: .signedIn, .opencode: .installed, .gemini: .installed,
                           .pi: .missing, .qwen: .missing, .cursor: .missing, .antigravity: .missing]
        s.provider = ChatGPTPlan.providerName
        s.model = "default"
        s.status = .connected
        s.label = .idle
        s.mode = .drive
        s.consent = Disclosure.Consent(accepted: Set(s.recipients(includeLive: false)))
        let now = Date()
        func step(_ id: String, _ line: String, _ text: String, _ st: Step.Status, _ c: [Double], waited: Double? = nil) -> Step {
            var x = Step(id: id, line: line, text: text, status: st)
            if c.count == 6 { (x.see, x.send, x.think, x.act, x.app, x.check) = (c[0], c[1], c[2], c[3], c[4], c[5]) }
            x.waitedMs = waited
            return x
        }
        var current = TaskRecord(id: "9", title: "Search for Jev", state: "active", started: now.addingTimeInterval(-6), mode: "drive")
        current.steps = [
            step("c1", "click 712 116", "Click the search field", .done, [90, 40, 610, 60, 210, 130]),
            step("c2", "type \"Jev\"", "Type \"Jev\"", .done, [80, 40, 430, 90, 120, 80]),
            step("c3", "click 852 116", "Press Search", .waiting, []),
        ]
        var t1 = TaskRecord(id: "8", title: "Search for Jev in Directory", state: "done", started: now.addingTimeInterval(-600),
                            ended: now.addingTimeInterval(-591.6), mode: "drive",
                            notes: ["Typed Jev in Directory and pressed Search after the confirm. One result, Jev Lindqvist."])
        t1.steps = [
            step("a1", "click 712 116", "Clicked the search field", .done, [90, 40, 610, 120, 180, 100]),
            step("a2", "type \"Jev\"", "Typed into the field", .done, [80, 40, 430, 90, 120, 80]),
            step("a3", "click 852 116", "Pressed Search", .done, [90, 40, 410, 3260, 120, 100], waited: 3000),
        ]
        let t2 = TaskRecord(id: "7", title: "Rename the Q4 deck in Finder", state: "done", started: now.addingTimeInterval(-7200),
                            ended: now.addingTimeInterval(-7186), mode: "drive")
        let t3 = TaskRecord(id: "6", title: "Find the Kitehouse invoice in Mail", state: "done", started: now.addingTimeInterval(-14400),
                            ended: now.addingTimeInterval(-14378), mode: "dry-run")
        let t4 = TaskRecord(id: "5", title: "Book Thursday 3 pm with Sam", state: "stopped", started: now.addingTimeInterval(-90000),
                            ended: now.addingTimeInterval(-89991), mode: "drive")
        s.tasks = [current, t1, t2, t3, t4]
        return s
    }
}

/// A plain desktop for screenshots: a quiet backdrop, a menu bar, a sample
/// Calculator window, the Strip (or Card) at the top centre and, for the
/// cursor shot, Flick's cursor pointing at the "=" key.
/// A white document window behind the Card, so the glass has something to blur.
private struct SampleNote: View {
    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 6) {
                ForEach(0..<3) { _ in Circle().fill(Color(white: 0.82)).frame(width: 10, height: 10) }
            }
            .padding(.bottom, 6)
            Text("Thursday plan").font(.system(size: 20, weight: .bold)).foregroundStyle(.black)
            ForEach(["Book the room for 10:00", "Send Sam the agenda", "Print two copies of the brief",
                     "Lunch with the design team", "Review the launch checklist", "Call the venue about parking"], id: \.self) {
                Text($0).font(.system(size: 14)).foregroundStyle(.black.opacity(0.8))
            }
        }
        .padding(18)
        .frame(width: 420, height: 330, alignment: .topLeading)
        .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(.white))
        .shadow(color: .black.opacity(0.18), radius: 18, y: 10)
    }
}

struct StageView: View {
    @ObservedObject var state: AppState
    @ObservedObject var model: FlickModel
    @ObservedObject var presenter: StripPresenter
    var showCursor: Bool
    var notched = false

    var body: some View {
        ZStack(alignment: .top) {
            LinearGradient(colors: [Color(white: 0.84), Color(white: 0.74)], startPoint: .top, endPoint: .bottom)
            SampleNote().offset(x: -190, y: 120)
            SampleCalculator(display: showCursor ? "47+38" : "0")
                .offset(x: 170, y: 190)
            if showCursor { cursorScene }
            VStack(spacing: 0) {
                menuBar.overlay(alignment: .top) {
                    // The camera housing: nothing of the Strip goes under it.
                    if notched { NotchShape(bottomRadius: 10).fill(Color.black).frame(width: 186, height: 32) }
                }
                strip
                Spacer(minLength: 0)
            }
        }
        .environment(\.colorScheme, .light)
    }

    var strip: some View {
        StripView(state: state, model: model, strip: presenter)
            .frame(width: StripMetrics.panelSize.width, height: 560, alignment: .top)
            .clipped()
    }

    var menuBar: some View {
        HStack(spacing: 18) {
            Image(systemName: "applelogo").font(.system(size: 13, weight: .semibold))
            Text("Calculator").font(.system(size: 13, weight: .bold))
            Text("Edit").font(.system(size: 13))
            Text("View").font(.system(size: 13))
            Spacer()
            FlickMark(size: 14, color: .black)
            Text("Tue 9:41").font(.system(size: 13))
        }
        .foregroundStyle(.black.opacity(0.85))
        .padding(.horizontal, 16)
        .frame(height: notched ? 32 : 26)
        .background(Color.white.opacity(0.55))
    }

    /// The "=" key of the sample Calculator: where the cursor points.
    var cursorScene: some View {
        let target = CGPoint(x: 450 + 170 + 78, y: 190 + 300 + 26)
        let s = Theme.Cursor.size, hot = Theme.Cursor.tip
        return ZStack(alignment: .topLeading) {
            Color.clear
            LandingRing(progress: 0.32).position(target)
            FlickCursorView().position(x: target.x - hot.x + s / 2, y: target.y - hot.y + s / 2)
            if model.confirm != nil {
                // Near the right edge it opens to the cursor's left, as on screen.
                CursorConfirmView(model: model)
                    .frame(width: 400, alignment: .trailing)
                    .position(x: target.x - 10 - 200, y: target.y + 8 + CursorConfirm.size.height / 2)
            } else {
                CursorTag(text: "Press =").position(x: target.x + s + 34, y: target.y + s * 0.75)
            }
        }
    }
}

/// A small sample app window drawn in SwiftUI (no real app is captured).
struct SampleCalculator: View {
    var display: String
    let keys: [[String]] = [["AC", "\u{00B1}", "%", "\u{00F7}"], ["7", "8", "9", "\u{00D7}"], ["4", "5", "6", "\u{2212}"],
                            ["1", "2", "3", "+"], ["0", ".", "="]]
    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 7) {
                ForEach(0..<3) { _ in Circle().fill(Color(white: 0.72)).frame(width: 11, height: 11) }
                Spacer()
            }
            .padding(.horizontal, 12).frame(height: 30)
            Text(display).font(.system(size: 40, weight: .light)).foregroundStyle(.white)
                .frame(maxWidth: .infinity, alignment: .trailing).padding(.horizontal, 16).frame(height: 64)
            VStack(spacing: 1) {
                ForEach(keys, id: \.self) { row in
                    HStack(spacing: 1) {
                        ForEach(row, id: \.self) { k in
                            Text(k).font(.system(size: 20)).foregroundStyle(.white)
                                .frame(maxWidth: k == "0" ? .infinity : nil)
                                .frame(width: k == "0" ? nil : 59, height: 52)
                                .background(["\u{00F7}", "\u{00D7}", "\u{2212}", "+", "="].contains(k) ? Color(white: 0.45)
                                    : Color(white: ["AC", "\u{00B1}", "%"].contains(k) ? 0.33 : 0.24))
                        }
                    }
                }
            }
        }
        .frame(width: 239)
        .background(Color(white: 0.16))
        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        .shadow(color: .black.opacity(0.3), radius: 20, y: 10)
    }
}
