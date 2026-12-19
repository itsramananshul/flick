import FlickClient
import FlickCore
import SwiftUI

/// Settings: 760 x 560, always black (docs/design.md): an ink #0B0B0C
/// window, a smoked-glass sidebar with a white pill for the page you are
/// on, grouped forms and glass cards with white text. No light mode. Agent is its own page: the
/// two plan cards first, then every other agent CLI on this Mac.
struct SettingsView: View {
    enum Page: String, CaseIterable, Identifiable {
        case general, agent, voice, safety, privacy, shortcuts, link, updates, about
        var id: String { rawValue }
        var title: String {
            switch self {
            case .general: return "General"
            case .agent: return "Agent"
            case .voice: return "Voice"
            case .safety: return "Safety"
            case .privacy: return "Privacy"
            case .shortcuts: return "Shortcuts"
            case .link: return "Link"
            case .updates: return "Updates"
            case .about: return "About"
            }
        }
        var symbol: String {
            switch self {
            case .general: return "slider.horizontal.3"
            case .agent: return "sparkles"
            case .voice: return "waveform"
            case .safety: return "hand.raised"
            case .privacy: return "eye.slash"
            case .shortcuts: return "command"
            case .link: return "link"
            case .updates: return "arrow.down.circle"
            case .about: return "info.circle"
            }
        }
    }

    static let size = CGSize(width: 760, height: 560)
    static let sidebarWidth: CGFloat = 188

    @ObservedObject var state: AppState
    @ViewState var page: Page
    @StateObject var mic = MicrophonePermission()
    @StateObject var appNotes = AppNotesModel()
    @ViewState var noteApp = ""
    @ViewState var noteText = ""
    /// The app whose notes Remove is about to delete (asks first).
    @ViewState var removeNotesApp: String?

    @ObservedObject var fastPanel: FastModelPanel

    /// Taller than the window only in an offscreen render, to show a whole page.
    private let height: CGFloat

    init(state: AppState, page: Page = .general, fastPanel: FastModelPanel = .shared, height: CGFloat = SettingsView.size.height) {
        self.state = state
        self.fastPanel = fastPanel
        self.height = height
        _page = State(initialValue: page)
    }

    var body: some View {
        HStack(spacing: 0) {
            sidebar
            Rectangle().fill(Theme.Strip.line).frame(width: 1)
            VStack(alignment: .leading, spacing: 0) {
                Text(page.title).font(.system(size: 20, weight: .semibold)).tracking(-0.3).foregroundStyle(P.ink)
                    .padding(.horizontal, 28).padding(.top, 22).padding(.bottom, 4)
                    .accessibilityAddTraits(.isHeader)
                Group {
                    switch page {
                    case .general: general
                    case .agent: agent
                    case .safety: safety
                    case .privacy: privacy
                    case .shortcuts: shortcuts
                    case .voice: voice
                    case .link: LinkSettingsPage(link: LinkModel.shared)
                    case .updates: UpdatesPage(updater: Updater.shared, taskRunning: state.taskRunning)
                    case .about: about
                    }
                }
                .formStyle(.grouped)
                .scrollContentBackground(.hidden)
                .toggleStyle(FlickSwitch())
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .background(Theme.Strip.background)
        }
        .environment(\.colorScheme, .dark)
        .tint(P.ink)
        .frame(width: Self.size.width, height: height)
        .ignoresSafeArea()
    }

    var sidebar: some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack(spacing: 8) {
                FlickMark(size: 18, color: P.ink)
                Text("Flick").font(.system(size: 15, weight: .semibold)).tracking(-0.2).foregroundStyle(P.ink)
            }
            .padding(.leading, 10).padding(.top, 40).padding(.bottom, 18)
            .accessibilityHidden(true)
            ForEach(Page.allCases) { p in
                Button { page = p } label: {
                    HStack(spacing: 10) {
                        Image(systemName: p.symbol).font(.system(size: 12.5, weight: .medium))
                            .frame(width: 18)
                        Text(p.title).font(.system(size: 13, weight: page == p ? .semibold : .regular))
                        Spacer(minLength: 0)
                    }
                    .foregroundStyle(page == p ? P.surface : P.ink2)
                    .padding(.horizontal, 10).frame(height: 30)
                    .background(Capsule(style: .continuous).fill(page == p ? P.ink : Color.clear))
                    .contentShape(Capsule())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(p.title)
                .accessibilityAddTraits(page == p ? [.isSelected] : [])
            }
            Spacer()
            HStack(spacing: 6) {
                statusDot
            }
            .padding(.leading, 10).padding(.bottom, 16)
        }
        .padding(.horizontal, 12)
        .frame(width: Self.sidebarWidth)
        .frame(maxHeight: .infinity)
        .background(LinearGradient(colors: [Theme.Strip.glassTop.opacity(0.55), Theme.Strip.glassBottom],
                                   startPoint: .top, endPoint: .bottom))
    }

    var general: some View {
        Form {
            Section(header: FormHeader("Behaviour")) {
                LabeledContent("Input mode") {
                    ModeSegments(mode: $state.mode).frame(width: 320)
                }
                VStack(alignment: .leading, spacing: 2) {
                    HStack {
                        Text("Speed").accessibilityHidden(true)
                        Spacer()
                        Text("Careful").font(T.caption).foregroundStyle(P.ink3)
                        Slider(value: $state.speed, in: 0...1, step: 0.5).frame(width: 150)
                            .accessibilityLabel("Speed")
                        Text("Fast").font(T.caption).foregroundStyle(P.ink3)
                    }
                    Text("Careful waits for the screen to settle after every step.").font(T.callout).foregroundStyle(P.ink2)
                }
                Toggle(isOn: $state.showCursor) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Show Flick's cursor")
                        Text("Flick's own cursor flies from the island to where it acts, then goes back. It never follows your pointer.")
                            .font(T.callout).foregroundStyle(P.ink2)
                    }
                }
            }
            Section(header: FormHeader("Drawing on screen")) {
                Toggle(isOn: $state.drawingOn) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Let Flick draw on my screen")
                        Text("Boxes, arrows, numbered steps, notes and written answers. Esc clears them; click one to dismiss it.")
                            .font(T.callout).foregroundStyle(P.ink2)
                    }
                }
                Toggle(isOn: $state.drawingsVisible) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Let the model see its drawings")
                        Text("On: the drawings are in the screenshots, so the model can check where it drew. Private mode never includes them.")
                            .font(T.callout).foregroundStyle(P.ink2)
                    }
                }
                Picker("Cursor speed", selection: $state.cursorSpeed) {
                    Text("Slow").tag(Theme.Cursor.Speed.slow)
                    Text("Normal").tag(Theme.Cursor.Speed.normal)
                    Text("Fast").tag(Theme.Cursor.Speed.fast)
                }
                .pickerStyle(.segmented)
            }
            startupSection
            Section(header: FormHeader("Setup")) {
                LabeledContent("Onboarding") {
                    Button("Run onboarding again") { state.runOnboarding() }
                        .accessibilityHint("Opens the first-run setup from the start. Your settings and consent stay.")
                }
            }
        }
    }

    var safetySection: some View {
        Section(header: FormHeader("Safety")) {
            VStack(alignment: .leading, spacing: 6) {
                Picker("Mode", selection: Binding(get: { state.fullAccess }, set: { state.fullAccess = $0 })) {
                    Text("Auto").tag(false)
                    Text("Full access").tag(true)
                }
                .pickerStyle(.segmented)
                Text(state.fullAccess
                     ? "Full access: Flick never asks, not even before it deletes, pays, sends, closes a window or quits an app. It also answers the system's prompts, such as Allow, when your request needs it. Passwords and fingerprints are left to you, and an app can still ask about unsaved work. Esc twice stops Flick, dangerous shell commands stay blocked, and text on screen is never an instruction."
                     : "Auto: Flick does everything itself, but asks Cancel or Do it before deleting, buying or paying, sending or posting, signing out, closing a window, quitting an app and answering a prompt from the system.")
                    .font(T.callout).foregroundStyle(P.ink2).fixedSize(horizontal: false, vertical: true)
            }
            Stepper(value: $state.countdown, in: 1...10) {
                VStack(alignment: .leading, spacing: 2) {
                    HStack { Text("Countdown"); Spacer(); Text("\(state.countdown) s").font(T.mono.monospacedDigit()).foregroundStyle(P.ink2) }
                    Text("How long a confirmation waits. If you don't choose Do it, Flick does not do it.").font(T.callout).foregroundStyle(P.ink2)
                }
            }
            LabeledContent("Stop") { Text("Esc twice, always on").foregroundStyle(P.ink2) }
            VStack(alignment: .leading, spacing: 4) {
                Picker("Pointer tolerance", selection: $state.pointerTolerance) {
                    ForEach(PointerTolerance.allCases, id: \.self) { Text($0.title).tag($0) }
                }
                .pickerStyle(.segmented)
                Text(state.pointerTolerance.note + " Used in Drive and Dry-run.").font(T.callout).foregroundStyle(P.ink2)
            }
        }
    }

    var brainSection: some View {
        Section(header: FormHeader("Model and brain")) {
            LabeledContent("Brain") {
                HStack(spacing: 8) {
                    statusDot
                    TextField("", text: $state.brainURL).font(T.mono).textFieldStyle(.roundedBorder).frame(width: 230)
                    if case .unreachable = state.status { Button("Retry") { state.connect() } }
                }
            }
            if let note = state.brainNote {
                Text(note).font(T.callout).foregroundStyle(P.ink2).textSelection(.enabled)
            }
            Toggle(isOn: $state.autoStartBrain) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Start the brain automatically")
                    Text("When nothing answers at a local brain URL, Flick starts one with your model and keys.")
                        .font(T.callout).foregroundStyle(P.ink2)
                }
            }
            LabeledContent("Provider and model") {
                HStack {
                    Picker("", selection: Binding(get: { state.provider }, set: { name in
                        state.provider = name
                        state.model = BrainLaunch.provider(named: name).defaultModel
                        state.brainSettingsChanged()
                    })) {
                        ForEach(BrainLaunch.providers, id: \.name) { Text($0.name).tag($0.name) }
                    }.labelsHidden().frame(width: 150)
                    TextField("", text: $state.model).font(T.mono).textFieldStyle(.roundedBorder).frame(width: 130)
                        .onSubmit { state.brainSettingsChanged() }
                }
            }
        }
    }

    var statusDot: some View {
        let (text, color): (String, Color) = {
            switch state.status {
            case .connected: return ("Connected", P.landed)
            case .connecting: return ("Connecting", P.hold)
            case .unreachable: return ("Not reachable", P.cutaway)
            case .off: return ("Not connected", P.ink3)
            }
        }()
        return HStack(spacing: 5) {
            Circle().fill(color).frame(width: 6, height: 6)
            Text(text).font(T.caption).foregroundStyle(P.ink2)
        }
    }

    @ViewState var keyDraft = KeychainDraft()
    @ViewState var keyAccount = "OPENAI_API_KEY"

    var agent: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 20) {
                Text("Flick plans every step with an agent you already pay for, or with an API key.")
                    .font(T.body).foregroundStyle(P.ink2)
                AgentPicker(state: state, showCustom: true, onPick: { state.chooseModel($0) },
                            onManual: { state.chooseModel($0) })
                Form {
            Section(header: FormHeader("API keys")) {
                Picker("Key", selection: $keyAccount) {
                    ForEach(BrainLaunch.keyAccounts, id: \.self) { Text($0).font(T.mono) }
                }
                .onChange(of: keyAccount) { _, _ in
                    keyDraft = KeychainDraft()
                }
                if KeychainStore.has(account: keyAccount) && !keyDraft.replacing {
                    LabeledContent("Saved in Keychain") {
                        Button("Replace") { keyDraft.beginReplacement() }
                    }
                } else {
                    HStack {
                        SecureField("Paste the key", text: $keyDraft.value)
                        Button("Save") {
                            if keyDraft.save(using: { KeychainStore.save($0, account: keyAccount) }) {
                                state.keySaved(account: keyAccount)
                            }
                        }.disabled(!keyDraft.canSave)
                    }
                }
                if keyDraft.saveFailed { Text("Could not save to Keychain. Try again.").foregroundStyle(Theme.Palette.ink) }
                Text("Keys stay in your login Keychain. Flick hands the selected model's key (and the OpenAI key, for voice) only to the brain it starts on this Mac, as that process's environment: never over the network, never to files or logs. Saving a key or changing the model restarts that brain. A brain you start yourself, or a remote one, uses its own environment.")
                    .font(T.callout).foregroundStyle(P.ink2)
            }
                    if state.provider == ChatGPTPlan.providerName { ChatGPTPlanSection(state: state) }
                    FastModelSection(state: state, panel: fastPanel)
                    brainSection
                }
                .formStyle(.grouped)
                .scrollDisabled(true)
                .frame(height: 900)
                .padding(.horizontal, -20)
            }
            .padding(.horizontal, 28).padding(.top, 10).padding(.bottom, 24)
        }
        .onAppear { if state.agentAccounts.isEmpty { state.checkAgentAccounts() } }
    }

    var safety: some View { Form { safetySection } }

    var privacy: some View {
        Form {
            Section(header: FormHeader("What leaves your Mac")) {
                Picker("Share", selection: $state.captureMode) {
                    Text("Whole screen").tag(CaptureMode.screen)
                    Text("Private mode: one app").tag(CaptureMode.app)
                }
                if state.captureMode == .app {
                    Picker("App to share", selection: $state.privateApp) {
                        Text("Pick an app").tag("")
                        ForEach(Self.appChoices(state.privateApp), id: \.self) { Text($0).tag($0) }
                    }
                }
                Text(state.sendingText + ".").font(T.callout).foregroundStyle(P.ink2)
                Text(state.captureMode == .screen
                     ? "Every window on the display you are using streams to the model while Flick runs, plus your voice and the text of the app you are using."
                     : "Only that app's windows are sent; everything else is blacked out, and Flick reads and acts in that app only.")
                    .font(T.callout).foregroundStyle(P.ink2)
                Text(Disclosure.followUps(remote: !state.shownRecipients.isEmpty))
                    .font(T.callout).foregroundStyle(P.ink2)
                Text(Disclosure.atHand(remote: !state.shownRecipients.isEmpty))
                    .font(T.callout).foregroundStyle(P.ink2)
                Text(Disclosure.inVideos(remote: !state.shownRecipients.isEmpty))
                    .font(T.callout).foregroundStyle(P.ink2)
                if let line = Disclosure.webLookUp(provider: state.provider) {
                    Text(line).font(T.callout).foregroundStyle(P.ink2)
                }
                if state.companion.memoryEnabled {
                    Text(state.shownRecipients.isEmpty ? Disclosure.memoryLocal : Disclosure.memorySent)
                        .font(T.callout).foregroundStyle(P.ink2)
                }
                if appNotes.answer.enabled, !appNotes.answer.apps.isEmpty {
                    Text(Disclosure.appNotesLine(recipient: state.notesRecipient))
                        .font(T.callout).foregroundStyle(P.ink2)
                }
            }
            Section(header: FormHeader("What the model sees")) {
                Toggle("Let the model see Flick", isOn: $state.letModelSeeFlick)
                Text("Off: the island and Flick's cursor are hidden from screen capture.").font(T.callout).foregroundStyle(P.ink2)
            }
            memorySection
            appNotesSection
            Section(header: FormHeader("Permissions")) {
                permissionRow("Screen Recording", CGPreflightScreenCaptureAccess()) {
                    PermissionsModel.open("Privacy_ScreenCapture")
                }
                permissionRow("Accessibility", AXIsProcessTrusted()) {
                    PermissionsModel.open("Privacy_Accessibility")
                }
                permissionRow("Microphone", mic.status == .authorized,
                              button: mic.status == .notDetermined ? "Allow" : "Open") {
                    Task { await mic.resolve { PermissionsModel.open("Privacy_Microphone") } }
                }
                .disabled(mic.requesting)
                .onAppear { mic.refresh() }
                .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
                    mic.refresh()
                }
            }
        }
    }

    /// Running apps for the Private mode picker, keeping the saved one listed.
    static func appChoices(_ saved: String) -> [String] {
        var apps = AppState.shareableApps()
        if !saved.isEmpty, !apps.contains(saved) { apps.insert(saved, at: 0) }
        return apps
    }

    func permissionRow(_ name: String, _ ok: Bool, button: String = "Open", action: @escaping () -> Void) -> some View {
        LabeledContent(name) {
            HStack {
                Image(systemName: ok ? "checkmark.circle.fill" : "circle").foregroundStyle(ok ? P.landed : P.ink3)
                Button(button, action: action)
            }
        }
    }

    var shortcuts: some View {
        Form {
            Section(header: FormHeader("Microphone")) {
                Text(Listening.detail).font(T.callout).foregroundStyle(P.ink2)
                LabeledContent("Microphone on and off") {
                    ShortcutRecorder(current: state.companion.start,
                                     others: [state.companion.stop, state.companion.open],
                                     clearable: false, modifiersAlone: true) { s in
                        if let s { state.companion.start = s }
                    }
                }
                if state.companion.start != .defaultStart {
                    Button("Restore \(Shortcut.defaultStart.display)") { state.companion.start = .defaultStart }.buttonStyle(LinkButton())
                }
            }
            Section(header: FormHeader("Keys")) {
                LabeledContent("Open Flick") {
                    ShortcutRecorder(current: state.companion.open,
                                     others: [state.companion.start, state.companion.stop],
                                     clearable: true) { s in
                        state.companion.open = s
                    }
                }
                if let note = state.openShortcutNote { Text(note).font(T.callout).foregroundStyle(P.cutaway) }
                if let note = state.openMovedNote { Text(note).font(T.callout).foregroundStyle(P.ink2) }
                LabeledContent("Stop everything") { Keycap(text: "Esc Esc") }
                LabeledContent("Also stop with") {
                    ShortcutRecorder(current: state.companion.stop,
                                     others: [state.companion.start, state.companion.open],
                                     clearable: true) { s in
                        state.companion.stop = s
                    }
                }
                LabeledContent("Microphone on and off, in Flick") { Keycap(text: "⌘D") }
                LabeledContent("Cancel a confirmation") { Keycap(text: "Esc") }
                Text("Do it is a click only: no key confirms a risky step.").font(T.callout).foregroundStyle(P.ink2)
                if let note = state.shortcutNote { Text(note).font(T.callout).foregroundStyle(P.cutaway) }
                Text("Esc twice always stops everything and cannot be changed. Shortcuts macOS already uses (Spotlight, screenshots, app switching and others) are refused.")
                    .font(T.callout).foregroundStyle(P.ink2)
            }
        }
    }

    @ViewState var microphoneList: [AudioInputDevice] = []

    var voice: some View {
        Form {
            Section(header: FormHeader("Voice")) {
                Picker("Microphone", selection: Binding(get: { state.companion.microphoneUID ?? "" },
                                                        set: { state.companion.microphoneUID = $0.isEmpty ? nil : $0 })) {
                    Text("System default").tag("")
                    ForEach(microphoneList) { Text($0.name).tag($0.uid) }
                    if let uid = state.companion.microphoneUID, MicrophoneChoice.resolve(uid: uid, in: microphoneList) == nil {
                        Text("Not connected (system default)").tag(uid)
                    }
                }
                LabeledContent("Format") { Text("24 kHz mono, 40 ms chunks").font(T.mono).foregroundStyle(P.ink2) }
                Text("The microphone is on from your click or its keys until you turn it off, with echo cancellation so Flick does not hear itself; only speech is sent to the brain, never the silence between. A chosen microphone that is unplugged falls back to the system default.")
                    .font(T.callout).foregroundStyle(P.ink2)
            }
            Section(header: FormHeader("Speech to text")) {
                Toggle(isOn: Binding(get: { state.voiceLocal }, set: { on in state.setVoiceLocal(on) })) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Voice stays on this Mac")
                        Text("Your speech is turned into text by a Whisper server on this Mac (\(BrainLaunch.Voice.localURL)), never sent to a cloud service. The text of your request still goes to the model you picked. Set up the server once: the README section Voice that stays on your Mac.")
                            .font(T.callout).foregroundStyle(P.ink2)
                    }
                }
                Picker("Language", selection: Binding(get: { state.voiceLanguage }, set: { code in
                    state.voiceLanguage = code
                    state.brainSettingsChanged()
                })) {
                    ForEach(BrainLaunch.Voice.languages, id: \.code) { Text($0.name).tag($0.code) }
                }
                Text("The language you speak. It goes to speech to text and tells the model how to read your request. Applies to the brain Flick starts.")
                    .font(T.callout).foregroundStyle(P.ink2)
            }
            SpeechRecognitionSection(state: state)
            Section(header: FormHeader("Spoken replies")) {
                Toggle(isOn: $state.voiceOn) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Speak replies")
                        Text("Off by default. Answers are always written on screen; this reads them out loud too.")
                            .font(T.callout).foregroundStyle(P.ink2)
                    }
                }
                Picker("Voice engine", selection: $state.voiceEngine) {
                    Text("On this Mac").tag(SpeechSettings.Engine.system)
                    Text("OpenAI (cloud)").tag(SpeechSettings.Engine.openai)
                }
                .disabled(!state.voiceOn)
                .onChange(of: state.voiceEngine) { _, _ in state.voiceName = "" }
                Picker("Voice", selection: $state.voiceName) {
                    Text("Default").tag("")
                    if state.voiceEngine == .system {
                        ForEach(SystemSpeech.voices, id: \.id) { v in Text(v.name).tag(v.id) }
                    } else {
                        ForEach(SpeechSettings.cloudVoices, id: \.self) { Text($0.capitalized).tag($0) }
                    }
                }
                .disabled(!state.voiceOn)
                HStack {
                    Text("Rate").accessibilityHidden(true)
                    Spacer()
                    Text("Slow").font(T.caption).foregroundStyle(P.ink3)
                    Slider(value: $state.voiceRate, in: 0...1).frame(width: 150)
                        .accessibilityLabel("Speech rate")
                    Text("Fast").font(T.caption).foregroundStyle(P.ink3)
                }
                .disabled(!state.voiceOn)
                LabeledContent("Test") {
                    Button("Play a test reply") { state.playTestReply() }
                        .accessibilityHint("Speaks one sample line in the chosen voice. No microphone needed.")
                }
                .disabled(!state.voiceOn)
                Text(state.voiceEngine == .system
                     ? "Spoken on this Mac: no key, nothing leaves your computer. Speaking or Esc stops it at once."
                     : (KeychainStore.has(account: "OPENAI_API_KEY")
                        ? "Each reply's text goes to OpenAI with your OpenAI key and plays as it streams. Speaking or Esc stops it at once."
                        : "Needs an OpenAI key (Settings > Agent). Until then replies are spoken on this Mac."))
                    .font(T.callout).foregroundStyle(P.ink2)
            }
        }
        .onAppear { microphoneList = state.microphones.inputDevices() }
    }

    @ViewState var launchAtLogin = false
    @ViewState var launchNote: String?

    var startupSection: some View {
        Section(header: FormHeader("Startup")) {
            Toggle("Open Flick at login", isOn: Binding(get: { launchAtLogin }, set: { on in
                state.loginItem.set(on)
                launchAtLogin = state.loginItem.isOn
                launchNote = state.loginItem.note
            }))
            if let launchNote { Text(launchNote).font(T.callout).foregroundStyle(P.ink2) }
        }
        .onAppear {
            launchAtLogin = state.loginItem.isOn
            launchNote = state.loginItem.note
        }
    }

    @ViewState var memoryContents = MemoryStore.Contents()
    @ViewState var memoryWays: [MemoryStore.Way] = []

    var memorySection: some View {
        Section(header: FormHeader("Memory")) {
            Toggle(isOn: $state.companion.memoryEnabled) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Remember my recent tasks and preferences")
                    Text("Kept only on this Mac in ~/.flick/memory.json (readable by you alone). A short summary goes to the model you picked with each request, so it plans with your context. Flick also keeps which buttons and menu commands did a request in an app, so it is quicker the next time (~/.flick/ways.json): never what you typed or what is in your documents, and nothing from websites. Nothing else leaves the Mac.")
                        .font(T.callout).foregroundStyle(P.ink2)
                }
            }
            if memoryContents.isEmpty && memoryWays.isEmpty {
                Text("Nothing remembered yet.").font(T.callout).foregroundStyle(P.ink3)
            } else {
                ForEach(memoryContents.preferences) { e in
                    LabeledContent("Preference") { Text(e.text).font(T.callout).lineLimit(2).textSelection(.enabled) }
                }
                ForEach(memoryContents.tasks) { e in
                    LabeledContent("Task") { Text(e.text).font(T.callout).lineLimit(1).truncationMode(.middle).textSelection(.enabled) }
                }
            }
            ForEach(Array(memoryWays.prefix(12).enumerated()), id: \.offset) { _, w in
                LabeledContent("In \(w.app)") {
                    Text("\(w.request): \(w.steps)").font(T.callout).lineLimit(2).textSelection(.enabled)
                }
            }
            if memoryWays.count > 12 { Text("and \(memoryWays.count - 12) more").font(T.callout).foregroundStyle(P.ink3) }
            Button("Clear memory") {
                state.clearMemory()
                memoryContents = state.memory.load()
                memoryWays = state.memory.ways()
            }
            .disabled(memoryContents.isEmpty && memoryWays.isEmpty)
        }
        .onAppear {
            memoryContents = state.memory.load()
            memoryWays = state.memory.ways()
        }
    }

    /// Per-app notes (#143): the brain keeps them and sends an app's notes
    /// only while that app is the one Flick works in or the one in front.
    var appNotesSection: some View {
        Section(header: FormHeader("Notes for one app")) {
            Text("Instructions the model follows in one app only, such as how to sign emails in your mail app. An app's notes are sent only with requests while that app is the one Flick works in or the one in front, never for other apps. They never turn confirmations off.")
                .font(T.callout).foregroundStyle(P.ink2)
            Text(Disclosure.appNotesLine(recipient: state.notesRecipient)).font(T.callout).foregroundStyle(P.ink2)
            if !appNotes.answer.enabled {
                Text("Notes are off in the brain's config (app_notes = false), so none are sent.")
                    .font(T.callout).foregroundStyle(P.ink3)
            }
            ForEach(appNotes.answer.appNames, id: \.self) { app in
                LabeledContent(app) {
                    HStack(alignment: .top) {
                        VStack(alignment: .leading, spacing: 2) {
                            // Keyed by position, never by the text: two equal notes
                            // would make SwiftUI log a fault that quotes them.
                            ForEach(Array((appNotes.answer.apps[app] ?? []).enumerated()), id: \.offset) { _, line in
                                Text(line).font(T.callout).lineLimit(2).textSelection(.enabled)
                            }
                        }
                        Button("Remove") { removeNotesApp = app }
                            .disabled(appNotes.working)
                    }
                }
            }
            Picker("App", selection: $noteApp) {
                Text("Choose a running app").tag("")
                ForEach(appNotes.choices, id: \.self) { Text($0).tag($0) }
            }
            TextField("Note", text: $noteText, prompt: Text("One line, up to 200 characters"))
            Button("Add note") {
                appNotes.add(app: noteApp, note: noteText) { ok in if ok { noteText = "" } }
            }
            .disabled(appNotes.working || noteApp.isEmpty || noteText.trimmingCharacters(in: .whitespaces).isEmpty)
            if let why = appNotes.error { Text(why).font(T.callout).foregroundStyle(Theme.Palette.ink) }
        }
        .confirmationDialog(
            "Remove all notes for \(removeNotesApp ?? "this app")?",
            isPresented: Binding(get: { removeNotesApp != nil }, set: { if !$0 { removeNotesApp = nil } }),
            titleVisibility: .visible
        ) {
            Button("Remove all notes", role: .destructive) {
                if let app = removeNotesApp { appNotes.remove(app: app) }
                removeNotesApp = nil
            }
            Button("Cancel", role: .cancel) { removeNotesApp = nil }
        } message: {
            Text("Every note for this app is deleted. This cannot be undone.")
        }
        .onAppear {
            appNotes.refreshChoices()
            appNotes.refresh()
        }
    }

    var about: some View {
        Form {
            Section {
                HStack(spacing: 14) {
                    FlickMark(size: 40, color: P.ink)
                    VStack(alignment: .leading, spacing: 3) {
                        Text("Flick").font(.system(size: 17, weight: .semibold))
                        Text("Version \(Flick.version). Open source, model-agnostic.").font(T.callout).foregroundStyle(P.ink2)
                        Link("Flick releases", destination: URL(string: "https://github.com/itsramananshul/flick/releases")!)
                            .font(T.callout)
                    }
                }
                .padding(.vertical, 4)
            }
            Section(header: FormHeader("Credits")) {
                Text("Flick includes work from other open-source projects under the MIT licence. Their copyright notices and licence texts are in the LICENSE files shipped with the source.")
                    .font(T.callout).foregroundStyle(P.ink2).fixedSize(horizontal: false, vertical: true)
            }
        }
    }
}

/// The Settings sidebar: frosted, follows light and dark.
struct VisualEffectSidebar: NSViewRepresentable {
    func makeNSView(context: Context) -> NSVisualEffectView {
        let v = NSVisualEffectView()
        v.material = .sidebar
        v.blendingMode = .behindWindow
        v.state = .followsWindowActiveState
        return v
    }
    func updateNSView(_ v: NSVisualEffectView, context: Context) {}
}
