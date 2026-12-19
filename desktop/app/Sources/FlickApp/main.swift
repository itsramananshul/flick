import AppKit
import Carbon
import Combine
import FlickClient
import FlickCore
import SwiftUI

// Flick: a Strip at the top centre of the screen that opens into the Card,
// its own cursor (the logo) that flies out of the Strip to act, and a
// menu-bar item. Onboarding, settings and history are plain windows.
//
//   Flick.app                      normal launch; opened outside the Applications folders it
//                                     moves itself into /Applications first (Relocation.swift)
//   FlickApp --shot NAME [--theme light|dark] [--frame-file PATH]
//                                     render one surface with sample data for screenshots
//                                     (no brain connection, no microphone, no prompts; Shots.swift)
//   Flick --self-test DIR          onboarding to the Demo model and a dry run with the
//                                     app's own brain, settings isolated (see SelfTest.swift)
//   Flick --install-update URL     install the release the JSON at URL offers (GitHub's
//                                     releases/latest format) at once, headless: the updater's
//                                     end-to-end test on a throwaway copy (Updater.swift)
//   FLICK_TEST_HOME=DIR Flick      a build from the repository only: its own settings, history
//                                     and log, never the user's (AppLog.swift). Use it for
//                                     every run beside an installed Flick.
//   FLICK_TEST_LOCK=PREFIX Flick   with FLICK_TEST_HOME: lock and sleep are heard as the notices
//                                     PREFIX.locked, .unlocked, .sleep and .wake, which no other
//                                     app listens for, and not from the system (LockWatch.swift)
//   FLICK_TEST_SOUND=heard Flick   with FLICK_TEST_HOME: a muted output counts as heard, to try
//                                     the guard against a video's voice on a muted Mac (SoundWatch.swift)
//   FLICK_UPDATE_FEED=URL Flick    the same builds: a test's release JSON for Settings > Updates
//   FLICK_TEST_AUDIO=FILE Flick    tests only: FILE (WAV or AIFF, any rate) is heard in place
//                                     of the microphone, at its pace, once the brain connects,
//                                     then silence (RecordedMicrophone.swift)
//   FLICK_TEST_TALK=button|click|key
//                                     button: the app taps its mic button (default); click: it
//                                     waits for a real click; key: the talk key, held to the end
//   FLICK_SETTINGS_SUITE=NAME Flick tests only: settings are read from and written to the defaults
//                                     suite NAME, not the user's own, with no history and its own
//                                     task memory (as FLICK_KEYCHAIN_SERVICE does for keys); with
//                                     it, FLICK_SHOW_WINDOW=settings opens that window at launch
//   FlickApp --render-fast-model DIR
//                                     Settings > Agent > Fast model in its states, to PNG
//                                     (FastModelSettings.swift); nothing shows on screen
//   FlickApp --render-model-picker DIR
//                                     Settings > Agent with the model list open and with its error
//                                     state, to PNG (ModelPicker.swift); made-up data
//   FlickApp --render-onboarding DIR
//                                     every onboarding screen to PNG (ImageRenderer, light
//                                     and dark); needs no visible screen

final class AppDelegate: NSObject, NSApplicationDelegate {
    let state = AppState.shared
    var statusItem: NSStatusItem?
    var windows: [String: NSWindow] = [:]
    var hotkey: Hotkey?
    var stopHotkey: Hotkey?
    var openHotkey: Hotkey?
    private var questionEscape: QuestionEscape?
    /// The listening shortcut when it is modifier keys alone (⌃⌘).
    var chordMonitor: ChordMonitor?
    lazy var strip = StripController(state: state)
    private var indicatorObserver: AnyCancellable?
    /// An accessory app shows no menu bar, but AppKit still finds the editing shortcuts
    /// (Cmd+V, Cmd+C, Cmd+A, Cmd+Z) through the main menu's key equivalents. Without one,
    /// nothing sends them to the focused field, so a key could not be pasted.
    func installMenu() {
        let main = NSMenu()
        let appItem = NSMenuItem()
        let appMenu = NSMenu()
        appMenu.addItem(withTitle: "Quit Flick", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        appItem.submenu = appMenu
        main.addItem(appItem)
        let editItem = NSMenuItem()
        let edit = NSMenu(title: "Edit")
        edit.addItem(withTitle: "Undo", action: Selector(("undo:")), keyEquivalent: "z")
        edit.addItem(withTitle: "Redo", action: Selector(("redo:")), keyEquivalent: "Z")
        edit.addItem(.separator())
        edit.addItem(withTitle: "Cut", action: #selector(NSText.cut(_:)), keyEquivalent: "x")
        edit.addItem(withTitle: "Copy", action: #selector(NSText.copy(_:)), keyEquivalent: "c")
        edit.addItem(withTitle: "Paste", action: #selector(NSText.paste(_:)), keyEquivalent: "v")
        edit.addItem(withTitle: "Select All", action: #selector(NSText.selectAll(_:)), keyEquivalent: "a")
        editItem.submenu = edit
        main.addItem(editItem)
        NSApp.mainMenu = main
    }

    /// The microphone is not open on a locked or sleeping Mac (AppState.micPauseBegan).
    private var lockWatch: LockWatch?

    func watchLockAndSleep() {
        SoundLevel.shared.onLog = { AppLog.write($0) }
        if AppState.store !== UserDefaults.standard, ProcessInfo.processInfo.environment["FLICK_TEST_SOUND"] == "heard" {
            SoundWatch.everyOutputHeard = true  // tests only, with settings of their own
        }
        var source = LockWatch.Source()
        // Tests only, with settings of their own: notices of their own, which no other app hears.
        if AppState.store !== UserDefaults.standard, let prefix = ProcessInfo.processInfo.environment["FLICK_TEST_LOCK"],
           !prefix.isEmpty {
            source = .named(prefix)
        }
        lockWatch = LockWatch(
            source, began: { [weak self] in self?.state.micPauseBegan($0) },
            ended: { [weak self] in self?.state.micPauseEnded($0) })
    }

    func applicationDidFinishLaunching(_ n: Notification) {
        let profile = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("Flick")
        // Apps a crashed or killed run asked for their accessibility tree go back first.
        try? FileManager.default.createDirectory(at: profile, withIntermediateDirectories: true)
        SecureFieldMask.manualStateFile = profile.appendingPathComponent("manual-accessibility.json")
        SecureFieldMask.restoreAfterCrash()
        installMenu()
        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
        item.button?.image = StatusIcon.image(running: false)
        item.button?.target = self
        item.button?.action = #selector(statusClicked)
        item.button?.sendAction(on: [.leftMouseUp, .rightMouseUp])
        item.button?.setAccessibilityLabel("Flick")
        statusItem = item

        state.overlay.model.visible = state.showCursor
        state.overlay.show()
        strip.openSettings = { [weak self] in self?.show("settings") }
        strip.openHistory = { [weak self] in self?.show("history") }
        strip.show()
        questionEscape = QuestionEscape(model: state.overlay.model)
        watchLockAndSleep()
        indicatorObserver = state.$status.combineLatest(state.$live, state.$captureMode, state.$privateApp)
            .combineLatest(state.$label, state.$handsFree)
            .sink { [weak self] _ in
                // Published emits before the properties are set.
                DispatchQueue.main.async { self?.refreshIndicator() }
            }
        state.showDisclosure = { [weak self] in
            guard let self, self.windows["onboarding"]?.isVisible != true else { return }
            self.show("disclosure")
        }

        state.runOnboarding = { [weak self] in self?.rerunOnboarding() }
        state.shortcutsChanged = { [weak self] in self?.registerShortcuts() }
        registerShortcuts()
        // Look for a signed-in Codex CLI up front, so a user on the Demo model
        // or without a key is offered the ChatGPT plan without opening Settings.
        if state.modelOffer != nil { state.checkChatGPTPlan() }
        if !state.onboarded { show("onboarding") } else { state.connect() }
        Updater.shared.busy = { [weak self] in self?.state.busy }
        Updater.shared.stopTask = { [weak self] in self?.state.stopForRestart() }
        Updater.shared.start()
        // Tests only, with settings of their own: a window to start with ("settings").
        if AppState.store !== UserDefaults.standard, let name = ProcessInfo.processInfo.environment["FLICK_SHOW_WINDOW"] {
            show(name)
        }
    }

    /// Settings > General > Run onboarding again: a fresh flow from the welcome.
    /// The consent already given stays; the disclosure page asks again only for a new company.
    func rerunOnboarding() {
        windows["settings"]?.close()
        windows["onboarding"]?.close()
        windows["onboarding"] = nil
        show("onboarding")
    }

    /// Opening Flick again (Dock, Finder, Spotlight) opens the Card.
    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        if !state.onboarded { show("onboarding") } else { openCard() }
        return false
    }

    /// The Card with the cursor in its field, from the shortcut, the menu or a reopen.
    func openCard() {
        strip.expand(focus: true, byUser: true)
    }

    /// macOS acts on this shortcut itself: an input-source shortcut
    /// (symbolic hotkeys 60 and 61) with more than one keyboard input source.
    func systemHolds(_ s: Shortcut) -> Bool {
        SystemShortcuts.holds(s, symbolicHotKeys: AppState.symbolicHotKeys, keyboardSources: AppState.keyboardSources)
    }

    /// The microphone (on and off),
    /// open the Card, and the optional extra stop shortcut, from Settings.
    /// Esc twice is separate (the input tap) and always on.
    func registerShortcuts() {
        hotkey = nil
        stopHotkey = nil
        openHotkey = nil
        chordMonitor = nil
        var taken: [String] = []
        refreshIndicator()  // the tooltip names the microphone's shortcut
        // One shortcut for the microphone: on, and off again. Nothing is held.
        let listen = state.listenShortcut
        if listen.isModifierOnly {
            chordMonitor = ChordMonitor(listen.modifiers) { [weak self] e in
                if case .released(clean: true) = e { self?.state.toggleHandsFree() }
            }
        } else {
            let h = Hotkey(id: 1, keyCode: UInt32(listen.keyCode), modifiers: listen.carbonModifiers,
                           down: { [weak self] in self?.state.toggleHandsFree() }, up: {})
            if h.registered { hotkey = h } else { taken.append(listen.display) }
        }
        if let stop = state.companion.stop {
            let s = Hotkey(id: 2, keyCode: UInt32(stop.keyCode), modifiers: stop.carbonModifiers,
                           down: { [weak self] in self?.state.stop() }, up: {})
            if s.registered { stopHotkey = s } else { taken.append(stop.display) }
        }
        // The open shortcut: refused when it is the talk or stop shortcut, or
        // one macOS holds itself; said so in Settings and onboarding.
        let c = state.companion
        var openProblem = CommandBox.openShortcutProblem(open: c.open, talk: c.start, stop: c.stop,
                                                         systemHeld: c.open.map(systemHolds) ?? false)
        var movedOpen: Shortcut?
        if let open = c.open, openProblem == nil {
            let o = Hotkey(id: 3, keyCode: UInt32(open.keyCode), modifiers: open.carbonModifiers,
                           down: { [weak self] in self?.strip.toggle(focus: true) }, up: {})
            if o.registered {
                openHotkey = o
            } else if open == Shortcut.defaultOpen || open == Shortcut.legacyOpen,
                      let (alt, hk) = registerFreeOpen(avoiding: [open] + c.all) {
                // Another app holds the default (⌥Space: Gemini, ChatGPT):
                // a free one is picked and saved, and Settings says so.
                openHotkey = hk
                movedOpen = alt
            } else {
                openProblem = CommandBox.openShortcutProblem(open: open, talk: c.start, stop: c.stop,
                                                             systemHeld: false, registered: false)
            }
        }
        state.openShortcutNote = openProblem
        state.shortcutNote = !taken.isEmpty
            ? "\(taken.joined(separator: " and ")) is already used by another app. Pick another shortcut."
            : nil
        if let movedOpen {
            state.openMovedNote = CompanionSettings.openMovedNote(to: movedOpen)
            state.companion.open = movedOpen  // saved; registers again with it
        }
    }

    /// The first open shortcut from `Shortcut.openFallbacks` that no app holds.
    func registerFreeOpen(avoiding: [Shortcut]) -> (Shortcut, Hotkey)? {
        for alt in Shortcut.openFallbacks where !avoiding.contains(alt) && !systemHolds(alt) {
            let o = Hotkey(id: 3, keyCode: UInt32(alt.keyCode), modifiers: alt.carbonModifiers,
                           down: { [weak self] in self?.strip.toggle(focus: true) }, up: {})
            if o.registered { return (alt, o) }
        }
        return nil
    }

    func applicationWillTerminate(_ n: Notification) {
        Quitting.step = "closing the session"
        state.session?.close()
        Quitting.step = "stopping the brain"
        state.brain.stop()  // only stops a brain this app started
        Quitting.step = "putting back the apps' accessibility settings"
        SecureFieldMask.restoreManualAccessibility()  // Electron apps and browsers go back as they were
    }

    /// "Screen → OpenAI" next to the icon while frames stream, with the full
    /// sentence as tooltip and accessibility label; the bare icon otherwise.
    func refreshIndicator() {
        guard let item = statusItem, let b = item.button else { return }
        let activity = state.menuBarActivity
        b.image = StatusIcon.image(running: activity.isActive)
        let label = activity.displayLabel
        let word = label == .idle ? "" : ", \(label.word)"
        if state.status == .connected {
            item.length = NSStatusItem.variableLength
            b.imagePosition = .imageLeading
            b.title = " " + state.menuBarTitle
            b.toolTip = "\(state.sendingText). \(state.listenHint)."
            b.setAccessibilityLabel("Flick\(word). \(state.sendingText)")
        } else {
            item.length = NSStatusItem.squareLength
            b.title = ""
            b.imagePosition = .imageOnly
            b.toolTip = "Flick: \(state.listenHint.lowercasedFirst). Not sending anything."
            b.setAccessibilityLabel("Flick\(word)")
        }
    }

    /// Left click opens or closes the Card; right click (or Control-click) shows the menu.
    @objc func statusClicked() {
        guard let b = statusItem?.button else { return }
        if let e = NSApp.currentEvent, e.type == .rightMouseUp || e.modifierFlags.contains(.control) {
            statusMenu().popUp(positioning: nil, at: NSPoint(x: 0, y: b.bounds.height + 4), in: b)
            return
        }
        strip.toggle(focus: true)
    }

    func statusMenu() -> NSMenu {
        let m = NSMenu()
        m.autoenablesItems = false
        func add(_ title: String, _ action: Selector, _ key: String = "") {
            let i = NSMenuItem(title: title, action: action, keyEquivalent: key)
            i.target = self
            m.addItem(i)
        }
        add("Ask Flick", #selector(askFlick))
        if state.overlay.model.state.busy { add("Stop", #selector(stopTask)) }
        m.addItem(.separator())
        add("History\u{2026}", #selector(openHistoryWindow))
        add("Settings\u{2026}", #selector(openSettingsWindow), ",")
        m.addItem(.separator())
        m.addItem(withTitle: "Quit Flick", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        return m
    }

    @objc func askFlick() { openCard() }
    @objc func stopTask() { state.stop() }
    @objc func openHistoryWindow() { show("history") }
    @objc func openSettingsWindow() { show("settings") }

    func show(_ name: String) {
        strip.collapse()
        if let w = windows[name] {
            w.makeKeyAndOrderFront(nil)
            NSApp.activate(ignoringOtherApps: true)
            return
        }
        let w = AppWindows.make(name, state: state) { [weak self] in
            self?.windows[name]?.close()
            if name != "disclosure" { self?.state.connect() }  // accepting connects by itself
        }
        w.isReleasedWhenClosed = false
        w.center()
        windows[name] = w
        w.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
    }
}

enum AppWindows {
    static func make(_ name: String, state: AppState, onboardingDone: @escaping () -> Void = {}) -> NSWindow {
        let view: AnyView
        var style: NSWindow.StyleMask = [.titled, .closable, .miniaturizable]
        var title = "Flick"
        switch name {
        case "onboarding":
            // A first run picks up where it left off (a relaunch for Screen
            // Recording); Run onboarding again starts from the agent page.
            let flow = state.onboarded ? OnboardingFlow()
                : OnboardingFlow.resume(saved: state.onboardingResumeStep,
                                        .init(consentCovered: state.disclosureAccepted,
                                              permissionsGranted: PermissionsModel.allGranted))
            view = AnyView(OnboardingView(state: state, flow: flow, finish: onboardingDone))
            style.insert(.fullSizeContentView)
        case "settings":
            view = AnyView(SettingsView(state: state))
            title = "Settings"
            style.insert(.fullSizeContentView)
        case "history":
            view = AnyView(HistoryView(state: state))
            title = "History"
            style.insert(.fullSizeContentView)
        case "disclosure":
            view = AnyView(DisclosureView(state: state, done: onboardingDone))
            title = "What Flick sends"
        default:
            view = AnyView(SettingsView(state: state))
        }
        let host = NSHostingController(rootView: view)
        host.sizingOptions = []  // the window keeps the size set below; no title-bar inset added
        let w = NSWindow(contentViewController: host)
        w.styleMask = style
        w.title = title
        if name == "onboarding" {
            w.titlebarAppearsTransparent = true
            w.titleVisibility = .hidden
        }
        if name == "settings" || name == "history" {
            // Quiet chrome like the mock: no visible title, content runs under the bar.
            w.titleVisibility = .hidden
            w.titlebarAppearsTransparent = true
        }
        // Setup is white (dot waves); the app after it is black smoked glass, always.
        w.appearance = NSAppearance(named: name == "onboarding" ? .aqua : .darkAqua)
        switch name {
        case "settings": w.setContentSize(SettingsView.size)
        case "onboarding": w.setContentSize(OnboardingView.size)
        // With no sizing options the window does not take its view's size by
        // itself: "What Flick sends" and History opened one point wide.
        default: w.setContentSize(host.sizeThatFits(in: CGSize(width: 4000, height: 4000)))
        }
        return w
    }
}

/// macOS tints the white mask for the current menu-bar appearance.
enum StatusIcon {
    static let mark: NSImage = {
        var url = Bundle.main.url(forResource: "Flick-white", withExtension: "svg")
        #if DEBUG
        // SwiftPM tests and off-screen renders run without an app bundle.
        if url == nil {
            url = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
                .appendingPathComponent("../../Resources/Flick-white.svg")
        }
        #endif
        guard let url, let image = NSImage(contentsOf: url) else {
            return NSImage(systemSymbolName: "cursorarrow", accessibilityDescription: "Flick")!
        }
        return image
    }()

    static func image(running: Bool) -> NSImage {
        let image = NSImage(size: NSSize(width: 18, height: 18), flipped: false) { bounds in
            mark.draw(in: bounds)
            if running {
                NSColor.white.setFill()
                NSBezierPath(ovalIn: NSRect(x: 13, y: 1, width: 4, height: 4)).fill()
            }
            return true
        }
        image.isTemplate = true
        return image
    }
}

/// A shortcut of modifier keys alone (⌃⌘), which Carbon cannot register:
/// watched with event monitors (flagsChanged, keys and clicks, in other apps
/// and in Flick's own windows). The rules are `ModifierChord` (FlickCore).
final class ChordMonitor {
    private var chord: ModifierChord
    private var monitors: [Any] = []
    private let handle: (ModifierChord.Event) -> Void

    init(_ modifiers: Set<Shortcut.Modifier>, handle: @escaping (ModifierChord.Event) -> Void) {
        chord = ModifierChord(modifiers)
        self.handle = handle
        let mask: NSEvent.EventTypeMask = [.flagsChanged, .keyDown, .leftMouseDown, .rightMouseDown, .otherMouseDown]
        if let g = NSEvent.addGlobalMonitorForEvents(matching: mask, handler: { [weak self] e in self?.see(e) }) {
            monitors.append(g)
        }
        if let l = NSEvent.addLocalMonitorForEvents(matching: mask, handler: { [weak self] e in
            self?.see(e)
            return e
        }) {
            monitors.append(l)
        }
    }

    private func see(_ e: NSEvent) {
        let event: ModifierChord.Event?
        if e.type == .flagsChanged {
            let mods = Shortcut.modifiers(fromFlags: UInt64(e.modifierFlags.intersection(.deviceIndependentFlagsMask).rawValue))
            event = chord.flags(mods, at: ProcessInfo.processInfo.systemUptime)
        } else {
            event = chord.otherInput()
        }
        if let event { handle(event) }
    }

    deinit { monitors.forEach(NSEvent.removeMonitor) }
}

/// Global hotkey with press and release (push to talk), via Carbon.
final class Hotkey {
    var ref: EventHotKeyRef?
    var handler: EventHandlerRef?
    let id: UInt32
    let down: () -> Void
    let up: () -> Void
    /// False when another app already registered the same shortcut.
    private(set) var registered = false

    init(id: UInt32, keyCode: UInt32, modifiers: UInt32, down: @escaping () -> Void, up: @escaping () -> Void) {
        self.id = id
        self.down = down
        self.up = up
        var types = [EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyPressed)),
                     EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyReleased))]
        let me = Unmanaged.passUnretained(self).toOpaque()
        InstallEventHandler(GetApplicationEventTarget(), { _, event, data in
            guard let data, let event else { return OSStatus(eventNotHandledErr) }
            let hk = Unmanaged<Hotkey>.fromOpaque(data).takeUnretainedValue()
            var hid = EventHotKeyID()
            GetEventParameter(event, EventParamName(kEventParamDirectObject), EventParamType(typeEventHotKeyID), nil,
                              MemoryLayout<EventHotKeyID>.size, nil, &hid)
            // Each shortcut has its own handler: pass the others' events on.
            guard hid.id == hk.id else { return OSStatus(eventNotHandledErr) }
            if GetEventKind(event) == UInt32(kEventHotKeyPressed) { hk.down() } else { hk.up() }
            return noErr
        }, 2, &types, me, &handler)
        let status = RegisterEventHotKey(keyCode, modifiers, EventHotKeyID(signature: OSType(0x464C_434B), id: id),
                                         GetApplicationEventTarget(), 0, &ref)
        registered = status == noErr
    }

    deinit {
        if let ref { UnregisterEventHotKey(ref) }
        if let handler { RemoveEventHandler(handler) }
    }
}

// MARK: - Entry

let argv = CommandLine.arguments
let app = NSApplication.shared
TestHome.use()
if let i = argv.firstIndex(of: "--render-onboarding"), i + 1 < argv.count {
    exit(MainActor.assumeIsolated { OnboardingRender.run(to: argv[i + 1]) } ? 0 : 1)
} else if let i = argv.firstIndex(of: "--render-link"), i + 1 < argv.count {
    exit(MainActor.assumeIsolated { LinkRender.run(to: argv[i + 1]) } ? 0 : 1)
} else if let i = argv.firstIndex(of: "--render-fast-model"), i + 1 < argv.count {
    exit(MainActor.assumeIsolated { FastModelRender.run(to: argv[i + 1]) } ? 0 : 1)
} else if let i = argv.firstIndex(of: "--render-model-picker"), i + 1 < argv.count {
    exit(MainActor.assumeIsolated { ModelPickerRender.run(to: argv[i + 1]) } ? 0 : 1)
} else if let i = argv.firstIndex(of: "--render-updates"), i + 1 < argv.count {
    exit(MainActor.assumeIsolated { UpdatesRender.run(to: argv[i + 1]) } ? 0 : 1)
} else if let i = argv.firstIndex(of: "--install-update"), i + 1 < argv.count {
    MainActor.assumeIsolated { UpdateRun.run(feed: argv[i + 1]) }
} else if let i = argv.firstIndex(of: "--shot"), i + 1 < argv.count {
    Shots.run(name: argv[i + 1], argv: argv)
} else if let i = argv.firstIndex(of: "--self-test"), i + 1 < argv.count {
    SelfTest.run(outDir: argv[i + 1])
} else if MainActor.assumeIsolated({ Relocation.moveIfNeeded() }) {
    // Moved into Applications: the copy there starts once this one quits.
    exit(0)
} else {
    // Tests only: a live test keeps its settings in a suite of its own.
    if let suite = ProcessInfo.processInfo.environment["FLICK_SETTINGS_SUITE"], !suite.isEmpty,
       let store = UserDefaults(suiteName: suite) {
        AppState.store = store
        AppState.memoryDirectory = FileManager.default.temporaryDirectory.appendingPathComponent(suite + "-memory", isDirectory: true)
        HistoryStore.enabled = false
    }
    let delegate = AppDelegate()
    app.delegate = delegate
    app.setActivationPolicy(.accessory)
    withExtendedLifetime(delegate) { app.run() }
}
