import AppKit
import AVFoundation
import Combine
import FlickClient
import FlickCore
import Security

/// One executed line and its six clocks (ms), for the popover and History.
struct Step: Identifiable, Codable, Equatable {
    enum Status: String, Codable { case done, active, waiting, todo, failed }
    var id: String  // cmd_id
    var line: String
    var text: String  // plain words: "Typed \"Jev\""
    var status: Status
    var ok = true
    var via = ""
    var see: Double?, send: Double?, think: Double?, act: Double?, app: Double?, check: Double?
    var waitedMs: Double?  // confirmation wait inside Act
    var totalMs: Double { [see, send, think, act, app, check].compactMap { $0 }.reduce(0, +) }
}

struct TaskRecord: Identifiable, Codable, Equatable {
    /// A UUID the app assigns when it first sees the task. Older history.json
    /// records kept the brain's task id here; they still load.
    var id: String
    /// "<brain session>/<task id>": the brain numbers tasks from 1 in every
    /// session, so the raw task id is not unique. Nil in older records.
    var run: String?
    var title: String
    var state: String  // active | queued | done | stopped
    var started: Date
    var ended: Date?
    var mode: String
    var notes: [String] = []
    var steps: [Step] = []
    var duration: Double { (ended ?? Date()).timeIntervalSince(started) }
    var landed: Bool { state == "done" }
}

/// A request waiting for the brain. A string literal is a typed request.
struct PendingText: Equatable, ExpressibleByStringLiteral {
    var text: String
    var replay = false
    init(text: String, replay: Bool = false) {
        self.text = text
        self.replay = replay
    }
    init(stringLiteral value: String) { self.init(text: value) }
}

/// History bookkeeping: brain events land on the record of their own run.
enum TaskBook {
    static func run(session: String?, task: String) -> String { "\(session ?? "")/\(task)" }

    /// Applies a task update; a task first seen gets a new record (fresh
    /// UUID, start time and mode) even when an older run had the same task id.
    static func update(_ t: TaskUpdated, session: String?, mode: String, in tasks: inout [TaskRecord], now: Date = Date()) {
        let key = run(session: session, task: t.task_id)
        if let i = tasks.firstIndex(where: { $0.run == key }) {
            tasks[i].state = t.state
            tasks[i].title = t.title
            if let n = t.notes { tasks[i].notes = n }
            if t.state == "done" || t.state == "stopped" { tasks[i].ended = tasks[i].ended ?? now }
        } else {
            let ended: Date? = t.state == "done" || t.state == "stopped" ? now : nil
            tasks.insert(TaskRecord(id: UUID().uuidString, run: key, title: t.title, state: t.state, started: now, ended: ended,
                                    mode: mode, notes: t.notes ?? []), at: 0)
        }
        tasks = retainingHistory(tasks, session: session)
    }

    /// Keep the newest 200 finished records and this session's unfinished
    /// runs. An unfinished record of an earlier session (the app or the brain
    /// quit mid-task) never finishes, so it counts toward the 200 like a
    /// finished one instead of staying forever.
    static func retainingHistory(_ tasks: [TaskRecord], session: String?) -> [TaskRecord] {
        let prefix = run(session: session, task: "")
        var kept = 0
        return tasks.filter { task in
            if task.state == "active" || task.state == "queued", task.run?.hasPrefix(prefix) ?? false { return true }
            kept += 1
            return kept <= 200
        }
    }

    /// A task of a session that is over (Flick quit, crashed or was updated
    /// mid-task, or the brain went away) never gets its end from a brain:
    /// it ended there. Left "active", it would count as running for good.
    static func endingUnfinished(_ tasks: [TaskRecord]) -> [TaskRecord] {
        tasks.map { t in
            guard t.state == "active" || t.state == "queued" else { return t }
            var t = t
            t.state = "stopped"
            t.ended = t.ended ?? t.started
            t.notes.append(cutOff)
            return t
        }
    }
    static let cutOff = "Cut off: Flick or its brain stopped."

    /// The active task of this session (never a stale record from history).
    static func activeIndex(session: String?, in tasks: [TaskRecord]) -> Int? {
        let prefix = run(session: session, task: "")
        return tasks.firstIndex { $0.state == "active" && ($0.run?.hasPrefix(prefix) ?? false) }
    }

    /// Records a finished command as a step of the active task, matching
    /// command ids within that record only.
    static func record(_ step: Step, session: String?, in tasks: inout [TaskRecord]) {
        guard let i = activeIndex(session: session, in: tasks) else { return }
        if let j = tasks[i].steps.firstIndex(where: { $0.id == step.id }) { tasks[i].steps[j] = step } else { tasks[i].steps.append(step) }
    }

    /// The step a clock report belongs to: command ids restart with each
    /// brain session, so only this session's records are searched.
    static func stepIndex(cmd: String, session: String?, in tasks: [TaskRecord]) -> (Int, Int)? {
        let prefix = run(session: session, task: "")
        for i in tasks.indices where tasks[i].run?.hasPrefix(prefix) ?? false {
            if let j = tasks[i].steps.firstIndex(where: { $0.id == cmd }) { return (i, j) }
        }
        return nil
    }
}

enum ConnectionStatus: Equatable { case off, connecting, connected, unreachable(String) }

/// The brain uses Listening between tasks even when the client microphone is closed.
struct MenuBarActivity {
    let label: FlickState
    let microphoneOpen: Bool

    var displayLabel: FlickState {
        guard label == .idle || label == .listening else { return label }
        return microphoneOpen ? .listening : .idle
    }

    var isActive: Bool {
        microphoneOpen || label == .thinking || label == .working || label == .waiting
    }
}

/// App-wide state. Settings persist in UserDefaults, history in Application
/// Support, API keys in the Keychain (never in files).
final class AppState: ObservableObject {
    /// Where settings persist. `--self-test` swaps in a throwaway suite before
    /// `shared` is first touched, so a test never changes the user's settings.
    /// Only the app's entry points set it. Tests pass their own store to
    /// `init(store:)` instead: tests run in parallel, and one that swapped this
    /// global changed the settings another test's AppState read.
    static var store = UserDefaults.standard
    /// Where task memory lives; `--self-test` points it at its own folder.
    static var memoryDirectory = MemoryStore.defaultDirectory
    /// `FLICK_TEST_AUDIO` (tests only) hears a recording in place of the microphone.
    static let shared = AppState(memory: MemoryStore(directory: memoryDirectory),
                                 mic: TestAudio.microphone() ?? MicStreamer())

    @Published var mode: InputMode {
        didSet {
            defaults.set(mode.rawValue, forKey: "mode")
            if mode != oldValue, let active = session {
                active.close()
                session = nil
                status = .off
                // Live sends no request that would reconnect: without a new
                // session its open mic would stream to nothing.
                if live { connect() }
            }
        }
    }
    @Published var brainURL: String { didSet { defaults.set(brainURL, forKey: "brainURL") } }
    @Published var provider: String { didSet { defaults.set(provider, forKey: "provider") } }
    @Published var model: String { didSet { defaults.set(model, forKey: "model") } }
    /// Ask before sending, deleting, paying or entering credentials (default
    /// on). Off: Flick never asks. Sent to the brain in session.create.
    @Published var confirmRisky: Bool { didSet { defaults.set(confirmRisky, forKey: "confirmRisky"); captureChanged(oldValue != confirmRisky) } }
    /// The two modes (docs/design.md): Auto asks Cancel / Do it before
    /// deleting, buying or paying, sending or posting, and signing out (the
    /// safety gate's confirmation tier); Full access never asks. Both keep
    /// the gate's deny rules and treat on-screen text as data, never as
    /// instructions. It is the brain's `confirmations` flag.
    var fullAccess: Bool {
        get { !confirmRisky }
        set { confirmRisky = !newValue }
    }
    @Published var countdown: Int {
        didSet {
            let clamped = min(10, max(1, countdown))
            if clamped != countdown {
                countdown = clamped
                return
            }
            defaults.set(countdown, forKey: "countdown")
            session?.confirmCountdown = Double(countdown)
        }
    }
    /// Flick's own cursor (the logo) flies out of the Strip to what it acts
    /// on. Off: actions still run, nothing flies.
    @Published var showCursor: Bool { didSet { defaults.set(showCursor, forKey: "showCursor"); overlay.model.visible = showCursor } }
    /// Settings > Model > Custom command: an absolute program with {prompt}
    /// and {screenshot} arguments; only used with the "Custom command" model.
    @Published var customCommand: String {
        didSet {
            defaults.set(customCommand, forKey: "customCommand")
            if provider == "Custom command", oldValue != customCommand { brainSettingsChanged() }
        }
    }
    @Published var speed: Double { didSet { defaults.set(speed, forKey: "speed") } }
    @Published var letModelSeeFlick: Bool { didSet { defaults.set(letModelSeeFlick, forKey: "seeFlick") } }
    /// Drawings (Settings > General): the model may draw on screen, sees its
    /// own drawings in the frames (on by default, so it can check them), and
    /// the companion glides at this speed.
    @Published var drawingOn: Bool {
        didSet { defaults.set(drawingOn, forKey: "drawingOn"); overlay.drawing.store.setPaused(!drawingOn) }
    }
    @Published var drawingsVisible: Bool {
        didSet {
            defaults.set(drawingsVisible, forKey: "drawingsVisible")
            overlay.drawing.setVisibleToModel(drawingsVisible)
            captureChanged(oldValue != drawingsVisible)
        }
    }
    @Published var cursorSpeed: Theme.Cursor.Speed {
        didSet { defaults.set(cursorSpeed.rawValue, forKey: "cursorSpeed"); Theme.Cursor.speed = cursorSpeed }
    }
    @Published var onboarded: Bool { didSet { defaults.set(onboarded, forKey: "onboarded") } }
    /// `screen` (default): the whole display goes to the model. `app`: Private
    /// mode, only `privateApp`'s windows.
    @Published var captureMode: CaptureMode { didSet { defaults.set(captureMode.rawValue, forKey: "captureMode"); captureChanged(oldValue != captureMode) } }
    @Published var privateApp: String { didSet { defaults.set(privateApp, forKey: "privateApp"); captureChanged(oldValue != privateApp && captureMode == .app) } }
    /// The companies the user accepted in the disclosure (what Flick
    /// sends, and to whom). Stored as a set, so turning Live on or switching
    /// the model to a company not in it asks again before any frame or audio
    /// goes there.
    @Published var consent: Disclosure.Consent {
        didSet { defaults.set(consent.stored, forKey: "disclosureRecipients") }
    }
    /// Live was asked for, but its company is not accepted yet: the
    /// disclosure names it, and accepting turns Live on.
    @Published var wantsLive = false
    /// Who receives data right now (with the Live model while Live is on or asked for).
    var shownRecipients: [String] { recipients(includeLive: live || wantsLive) }
    /// Accepted, and the acceptance covers everyone who would receive data now.
    /// No frame is sent before this (connect() waits for it).
    var disclosureAccepted: Bool { consent.covers(shownRecipients) }
    /// Set when something wanted to connect before the disclosure was accepted.
    @Published var needsDisclosure = false
    /// Shows the disclosure window (set by the app delegate).
    var showDisclosure: () -> Void = {}

    @Published var autoStartBrain: Bool { didSet { defaults.set(autoStartBrain, forKey: "autoStartBrain") } }
    /// Settings > Startup: check GitHub for a signed newer release once a day.
    /// "Voice stays on this Mac": speech-to-text on a local Whisper server (README: Voice that stays on your Mac).
    @Published var voiceLocal: Bool { didSet { defaults.set(voiceLocal, forKey: "voiceLocal") } }
    /// Spoken language, ISO 639-1 ("" = detect).
    @Published var voiceLanguage: String { didSet { defaults.set(voiceLanguage, forKey: "voiceLanguage") } }
    /// How much pointer motion counts as "you took control" in Drive and Dry-run.
    @Published var pointerTolerance: PointerTolerance {
        didSet {
            defaults.set(pointerTolerance.rawValue, forKey: "pointerTolerance")
            if pointerTolerance != oldValue, session != nil { connect() }  // the input tap reads it at session start
        }
    }

    // Spoken replies (Settings > Voice). Applied to the next session.
    @Published var voiceOn: Bool { didSet { defaults.set(voiceOn, forKey: "voiceOn"); speechChanged() } }
    @Published var voiceEngine: SpeechSettings.Engine { didSet { defaults.set(voiceEngine.rawValue, forKey: "voiceEngine"); speechChanged() } }
    @Published var voiceName: String { didSet { defaults.set(voiceName, forKey: "voiceName"); speechChanged() } }
    @Published var voiceRate: Double { didSet { defaults.set(voiceRate, forKey: "voiceRate"); speechChanged() } }

    /// The Live model's voice plays only with Speak replies on (opt-in, off by
    /// default) and never in a quiet session.
    var liveVoice: Bool { voiceOn && !quietSessions }

    /// Replies to what the user said aloud are spoken on this Mac's voice
    /// until they choose Speak replies either way (no "voiceOn" saved yet):
    /// a spoken "hi, how are you?" gets a spoken answer. Turned off, nothing
    /// is spoken; turned on, every reply is, in the chosen voice.
    var speechSettings: SpeechSettings {
        let undecided = defaults.object(forKey: "voiceOn") == nil
        return SpeechSettings(enabled: voiceOn, engine: voiceEngine, voice: voiceName.isEmpty ? nil : voiceName, rate: voiceRate,
                              spokenRequests: !voiceOn && undecided)
    }

    /// The running session keeps its engine; swap it for the new settings.
    func speechChanged() {
        session?.speakLive = liveVoice
        session?.setSpeech(speechSettings, key: { KeychainStore.read(account: "OPENAI_API_KEY") })
    }

    /// "Play a test reply" (onboarding and Settings > Voice): one fixed line in
    /// the picked voice. No microphone, no brain. The cloud voice sends only
    /// this line to OpenAI, and only with its key saved; otherwise it plays on this Mac.
    static let testReplyText = "Hi, I'm Flick. Turn the microphone on and tell me what to do."
    var testVoice: SpeechEngine?

    func playTestReply(_ text: String = AppState.testReplyText) {
        testVoice?.stop()
        var s = speechSettings
        s.enabled = true
        testVoice = Speech.make(s, openAIKey: { KeychainStore.read(account: "OPENAI_API_KEY") })
        testVoice?.speak(text)
    }

    /// Opens onboarding again (Settings > General). Set by the app delegate.
    var runOnboarding: () -> Void = {}

    /// Shortcuts, microphone and memory (one JSON value in UserDefaults).
    @Published var companion: CompanionSettings {
        didSet {
            companion.save(to: defaults)
            if companion.stop != oldValue.stop || companion.open != oldValue.open || companion.start != oldValue.start {
                shortcutsChanged?()
            }
            if companion.memoryEnabled != oldValue.memoryEnabled { sendMemory() }
        }
    }
    /// Set by the app delegate: re-register the global shortcuts.
    var shortcutsChanged: (() -> Void)?
    /// A shortcut another app or macOS already holds, in plain words.
    @Published var shortcutNote: String?
    /// Why the open shortcut does not work on this Mac (set when shortcuts
    /// are registered); nil when it works. Settings and onboarding show it.
    @Published var openShortcutNote: String?
    /// The open shortcut, only when it works on this Mac.
    var workingOpenShortcut: Shortcut? { openShortcutNote == nil ? companion.open : nil }
    /// Set on the launch where a saved push to talk became the one microphone mode.
    @Published var talkMovedNote: String?
    /// Set on the launch where a saved ⌥Space open shortcut was moved, or
    /// when another app held the open shortcut and a free one was picked.
    @Published var openMovedNote: String?
    /// The latest answer Flick gave in words (Copy / Insert).
    @Published var answer: String?
    /// A reply Flick just gave (a `say` line: "Hi! How can I help?"), shown
    /// in the island instead of Listening or the ask field. Live on the Mac
    /// it was never seen: always listening went straight back to Listening.
    /// It stays while it is spoken and `replyLinger` after (at least its
    /// reading time when nothing speaks), never less than `replyMinimum` in
    /// all, and goes once the user speaks again.
    @Published var reply: String?
    static let replyLinger: TimeInterval = 3
    /// No reply is shown for less: a short "Hi!" said in a second was gone
    /// after about 4 s, before it could be read.
    static let replyMinimum: TimeInterval = 6
    var replyClock: () -> TimeInterval = { ProcessInfo.processInfo.systemUptime }
    private var replySince: TimeInterval = 0
    private var replyLastSpoke: TimeInterval = 0
    /// The reply is a task's start acknowledgement, and that task has been seen running.
    private var replyIsAck = false
    private var replySawTask = false
    private var replyTimer: Timer?
    @Published var answerNote: String?
    /// The card holds what went wrong (an error, a lost connection), not an
    /// answer: it says so and offers no Insert.
    @Published var answerIsProblem = false
    /// Tries the brain again by itself after the connection drops.
    let reconnectPolicy = ReconnectPolicy()
    /// The try in progress after a drop; 0 when connected or not recovering.
    private(set) var reconnectAttempt = 0
    private var reconnectWork: DispatchWorkItem?
    let memory: MemoryStore
    let loginItem: LaunchAtLogin
    let microphones: AudioInputListing
    var pasteboard: PasteboardWriting = SystemPasteboard()

    @Published var status: ConnectionStatus = .off
    @Published var label: FlickState = .idle
    @Published var tasks: [TaskRecord] = []
    @Published var draft = ""
    @Published var listening = false
    /// Always listening is on: the microphone stays open and each utterance
    /// (voice activity detection) is the next instruction.
    @Published var handsFree = false
    /// Always listening heard speech start and the utterance is not over yet.
    @Published var hearing = false
    @Published var live = false
    @Published var liveDetail: String?
    /// The model that transcribes on this Mac (LocalSpeechModel id); "" = in the cloud.
    @Published var speechModel: String {
        didSet {
            guard speechModel != oldValue else { return }
            defaults.set(speechModel, forKey: "speechModel")
            if !speechModel.isEmpty && live { endLive(notify: true) }
            brainSettingsChanged()
        }
    }
    @Published var liveProvider: String { didSet { defaults.set(liveProvider, forKey: "liveProvider") } }
    /// One line about the brain: who runs it, or what went wrong, in plain words.
    @Published var brainNote: String?
    /// "Use my ChatGPT plan": is the user's Codex CLI there and signed in (category only).
    @Published var chatgptSignIn: ChatGPTPlan.SignIn = .unchecked
    /// Onboarding's "Signed in on this Mac": each agent CLI's own status check (category only).
    @Published var agentAccounts: [AgentCLI: AgentAccount] = [:]
    /// The onboarding page a first run left off on (`OnboardingStep.key`), so a
    /// relaunch (macOS asks to quit and reopen after Screen Recording) resumes there.
    var onboardingResumeStep: String? {
        get { defaults.string(forKey: "onboardingStep") }
        set { defaults.set(newValue, forKey: "onboardingStep") }
    }
    /// The first-run dry run: nil = not run, else what happened.
    @Published var demo: DemoState = .idle

    enum DemoState: Equatable { case idle, running, done(planned: Int, said: String), failed(String) }

    let defaults: UserDefaults
    let overlay = OverlayController()
    let brain = BrainProcess()
    /// Keychain read for the brain we start; `--self-test` reads nothing.
    var brainKeys: ([String]) -> [String: String] = { KeychainStore.keys(for: $0) }
    /// Is a key saved for this account (existence only); `--shot` answers without the Keychain.
    var keyIsSaved: (String) -> Bool = { AppState.keyPresence.has($0) }
    /// Remembered for a few seconds: the popover's model card asks on every redraw.
    static let keyPresence = KeyPresence(lookup: { KeychainStore.has(account: $0) })
    /// `--self-test` sessions: no screen capture (plain gray frames instead),
    /// no input tap, no cursor flight and no voice, so its dry run asks for no
    /// permission, records nothing, draws nothing on screen and stays silent.
    var quietSessions = false
    var pendingText: [PendingText] = []
    var forcedMode: InputMode?
    var session: ClientSession?
    let mic: any MicrophoneStreaming
    var audioSeq: UInt32 = 0
    /// Monotonic clock for the microphone arrival watchdog; replaced in tests.
    var audioClock: () -> TimeInterval = { ProcessInfo.processInfo.systemUptime }
    /// Runs repeated audio arrival checks while capture is active; returns a
    /// cancel function. Replaced in tests so no timer runs.
    var startAudioWatch: (@escaping () -> Void) -> () -> Void = { tick in
        let timer = Timer.scheduledTimer(withTimeInterval: 0.25, repeats: true) { _ in tick() }
        return { timer.invalidate() }
    }
    private var audioWatch = MicrophoneAudioWatch()
    private let audioWatchLock = NSLock()
    private var stopAudioWatch: (() -> Void)?
    private var audioGeneration = 0
    private var audioWarningShowing = false
    static let noAudioWarning = "No microphone audio"
    var confirmStarted: [String: Date] = [:]
    /// The brain session task and command ids belong to (set on connect).
    var brainSession: String?

    /// `store`: where settings persist (default: `AppState.store`, read once here).
    init(store: UserDefaults = AppState.store, memory: MemoryStore = MemoryStore(),
         loginItem: LaunchAtLogin = LaunchAtLogin(), microphones: AudioInputListing = CoreAudioInputs(),
         mic: any MicrophoneStreaming = MicStreamer()) {
        self.defaults = store
        self.memory = memory
        self.loginItem = loginItem
        self.microphones = microphones
        self.mic = mic
        let d = store
        // Settings saved with push to talk chosen load as the one microphone
        // mode, and the strip says so once.
        var talkMoved = false
        if d === UserDefaults.standard {
            talkMoved = CompanionSettings.movedToOneMic(in: d)
            if CompanionSettings.moveLegacyOpen(in: d) {
                companion = CompanionSettings.load(from: d)
                openMovedNote = CompanionSettings.openMovedNote()
            } else {
                companion = CompanionSettings.load(from: d)
            }
        } else {
            companion = CompanionSettings.load(from: d)
        }
        mode = InputMode(rawValue: d.string(forKey: "mode") ?? "") ?? .drive
        brainURL = d.string(forKey: "brainURL") ?? Flick.defaultBrainURL
        provider = d.string(forKey: "provider") ?? "OpenAI"
        model = d.string(forKey: "model") ?? "gpt-6-luna"
        fastModel = FastModel(on: d.bool(forKey: "fastModelOn"), address: d.string(forKey: "fastModelAddress") ?? "",
                              model: d.string(forKey: "fastModelName") ?? "")
        confirmRisky = d.object(forKey: "confirmRisky") as? Bool ?? true
        let storedCountdown = d.object(forKey: "countdown") as? Int ?? 3
        countdown = min(10, max(1, storedCountdown))
        showCursor = d.object(forKey: "showCursor") as? Bool ?? true
        customCommand = d.string(forKey: "customCommand") ?? ""
        speed = d.object(forKey: "speed") as? Double ?? 0.5
        letModelSeeFlick = d.bool(forKey: "seeFlick")
        drawingOn = d.object(forKey: "drawingOn") as? Bool ?? true
        drawingsVisible = d.object(forKey: "drawingsVisible") as? Bool ?? true
        cursorSpeed = Theme.Cursor.Speed(rawValue: d.string(forKey: "cursorSpeed") ?? "") ?? .normal
        onboarded = d.bool(forKey: "onboarded")
        captureMode = CaptureMode(rawValue: d.string(forKey: "captureMode") ?? "") ?? .defaultMode
        privateApp = d.string(forKey: "privateApp") ?? ""
        consent = Disclosure.Consent()
        speechModel = LocalSpeechModel.named(d.string(forKey: "speechModel"))?.id ?? ""
        liveProvider = LiveProviders.forApp(d.string(forKey: "liveProvider"))
        autoStartBrain = d.object(forKey: "autoStartBrain") as? Bool ?? true
        voiceLocal = d.bool(forKey: "voiceLocal")
        voiceLanguage = d.string(forKey: "voiceLanguage") ?? ""
        // Answers are written on screen; speaking them is opt-in (off until turned on).
        voiceOn = d.object(forKey: "voiceOn") as? Bool ?? false
        voiceEngine = SpeechSettings.Engine(rawValue: d.string(forKey: "voiceEngine") ?? "") ?? .system  // cloud is opt-in
        voiceName = d.string(forKey: "voiceName") ?? ""
        voiceRate = d.object(forKey: "voiceRate") as? Double ?? 0.5
        pointerTolerance = PointerTolerance(rawValue: d.string(forKey: "pointerTolerance") ?? "") ?? .standard
        tasks = TaskBook.endingUnfinished(HistoryStore.load())
        // Before the set existed a plain flag was stored. An old `true`
        // counts as accepted for the current recipients (Live off): turning
        // Live on, or a new company, asks again.
        consent = Disclosure.Consent.load(stored: d.stringArray(forKey: "disclosureRecipients"),
                                          legacyAccepted: d.bool(forKey: "disclosureAccepted"),
                                          legacyRecipients: { self.recipients(includeLive: false) })
        if d.object(forKey: "disclosureAccepted") != nil {
            d.set(consent.stored, forKey: "disclosureRecipients")
            d.removeObject(forKey: "disclosureAccepted")
        }
        if talkMoved { talkMovedNote = companion.oneMicNote() }
        Theme.Cursor.speed = cursorSpeed  // didSet does not run in init
        overlay.drawing.setVisibleToModel(drawingsVisible)
        if !drawingOn { overlay.drawing.store.setPaused(true) }
    }

    /// macOS's own shortcut table and enabled keyboards (read-only preferences).
    static var symbolicHotKeys: [String: Any]? {
        UserDefaults(suiteName: "com.apple.symbolichotkeys")?.dictionary(forKey: "AppleSymbolicHotKeys")
    }
    static var keyboardSources: Int {
        SystemShortcuts.keyboardSources(
            UserDefaults(suiteName: "com.apple.HIToolbox")?.array(forKey: "AppleEnabledInputSources") as? [[String: Any]])
    }

    var providerSpec: String { BrainLaunch.spec(provider: provider, model: model) }

    /// Voice flags for the brain we start (a brain someone else runs keeps its own).
    /// The voice is set to stay on this Mac: the Whisper server or a speech
    /// model downloaded in Settings > Voice. Live, which streams the mic, stays off.
    var voiceKeptLocal: Bool { voiceLocal || !speechModel.isEmpty }
    var brainArguments: [String] {
        BrainLaunch.Voice(local: voiceLocal, language: voiceLanguage, model: speechModel).serveArguments
            + fastModel.serveArguments + ChatGPTPlanModel.serveArguments(provider: provider, defaults: defaults)
    }

    /// Settings > Agent > Fast model (off by default). Saved as typed; the
    /// brain is restarted by `fastModelChanged()`, which the page calls when
    /// the switch flips or a field is committed, not on every keystroke.
    @Published var fastModel: FastModel {
        didSet {
            defaults.set(fastModel.on, forKey: "fastModelOn")
            defaults.set(fastModel.address, forKey: "fastModelAddress")
            defaults.set(fastModel.model, forKey: "fastModelName")
        }
    }

    /// The fast model's switch, address, name or key changed: the brain we
    /// started takes it from a restart. A new server is a new recipient, so
    /// connecting shows "What Flick sends" first and nothing goes to that
    /// server before the user accepts it.
    func fastModelChanged() {
        AppState.keyPresence.clear()
        brainSettingsChanged()
    }

    /// What the connected brain says about its speech-to-text
    /// (`session.created.voice_local`); nil before it says so or for an older brain.
    @Published var brainReportsVoiceLocal: Bool?

    /// True only when the connected brain reported that the voice stays on
    /// this Mac: what the disclosure says, and what drops the Live model's
    /// company from the recipients. The setting alone never counts.
    var voiceStaysLocal: Bool { BrainLaunch.Voice.staysLocal(brainReported: brainReportsVoiceLocal) }

    /// "Voice stays on this Mac" turned on or off: Live streams the microphone
    /// to its model, so turning it on ends Live; then restart our brain.
    func setVoiceLocal(_ on: Bool) {
        voiceLocal = on
        if on && live { endLive(notify: true) }
        brainSettingsChanged()
    }

    // MARK: - What leaves the Mac

    /// Who receives data: the model's company, the Live model's (only while
    /// Live is on), and OpenAI when its key is saved (speech-to-text and the
    /// safety check).
    func recipients(includeLive: Bool) -> [String] {
        var out = Disclosure.recipients(provider: provider, model: model,
                                        liveProvider: includeLive ? LiveProviders.forApp(liveProvider) : nil,
                                        openAIKey: KeychainStore.has(account: "OPENAI_API_KEY"), localBaseURL: localBaseURL,
                                        voiceLocal: voiceStaysLocal)
        // The fast model's server gets the request and the screen's text for simple steps.
        if let server = fastModel.recipient, !out.contains(server) { out.append(server) }
        return out
    }

    /// Where the Local (Ollama) model runs, as the brain will read it.
    var localBaseURL: String? { brainBaseURL(vendor: "ollama") }

    /// A vendor's custom base URL as the brain will read it (environment, then
    /// its config file); nil for the company's own API. The onboarding key
    /// check sends the key there, as the brain will.
    func brainBaseURL(vendor: String) -> String? {
        let config = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".config/flick/config.toml")
        return Disclosure.baseURL(vendor: vendor, env: ProcessInfo.processInfo.environment,
                                  configText: try? String(contentsOf: config, encoding: .utf8))
    }

    /// Who receives per-app notes (the planner only), named like the disclosure.
    var notesRecipient: String? {
        Disclosure.notesRecipient(provider: provider, model: model, localBaseURL: localBaseURL)
    }

    /// Where speech goes (`Disclosure.speech`): this Mac, or OpenAI when its
    /// key is saved and no speech model runs here.
    var speechText: String {
        Disclosure.speech(voiceLocal: voiceStaysLocal, service: keyIsSaved("OpenAI") ? "OpenAI" : nil)
    }

    /// "Next: open Notes": what was said for afterwards and still waits.
    var queuedLine: String? { Self.queuedLine(tasks.filter { $0.state == "queued" }.map(\.title)) }

    /// `titles`: the queued tasks, newest first (as `tasks` is).
    static func queuedLine(_ titles: [String]) -> String? {
        guard let next = titles.last else { return nil }
        return titles.count == 1 ? "Next: \(next)" : "Next: \(next), and \(titles.count - 1) more"
    }

    var disclosureText: String {
        Disclosure.firstRun(recipients: shownRecipients, voiceLocal: voiceStaysLocal, memoryOn: companion.memoryEnabled)
    }

    /// The app Private mode shares, nil when none is picked.
    var sharedApp: String? { privateApp.isEmpty ? nil : privateApp }

    var menuBarActivity: MenuBarActivity {
        MenuBarActivity(label: status == .connected ? label : .idle, microphoneOpen: microphoneOpen)
    }

    /// The streaming indicator line, while connected.
    var sendingText: String {
        Disclosure.indicator(capture: captureMode, targetApp: sharedApp, recipients: recipients(includeLive: live),
                             active: menuBarActivity.isActive, voiceLocal: voiceStaysLocal)
    }

    /// Apps Private mode can share: running apps with a Dock icon, not Flick.
    static func shareableApps() -> [String] {
        let own = ProcessInfo.processInfo.processIdentifier
        let names = NSWorkspace.shared.runningApplications
            .filter { $0.activationPolicy == .regular && $0.processIdentifier != own }
            .compactMap(\.localizedName)
        return Array(Set(names)).sorted { $0.localizedCaseInsensitiveCompare($1) == .orderedAscending }
    }

    /// A capture change takes effect on a fresh session.
    func captureChanged(_ changed: Bool) {
        guard changed, session != nil else { return }
        connect()
    }

    func acceptDisclosure() {
        let wanted = needsDisclosure  // something tried to connect before
        let liveWanted = wantsLive
        consent.accept(shownRecipients)
        needsDisclosure = false
        wantsLive = false
        if liveWanted {
            setLive(true)  // connects too when needed
        } else if wanted || !pendingText.isEmpty || demo == .running {
            connect()
        }
    }

    /// Shown under the disclosure when it comes back: the companies added
    /// since the user last agreed (nil on the first run).
    var disclosureNewLine: String? {
        consent.accepted == nil ? nil : Disclosure.newRecipientsLine(consent.unaccepted(shownRecipients))
    }

    var menuBarTitle: String {
        Disclosure.menuBarTitle(capture: captureMode, targetApp: sharedApp, recipients: recipients(includeLive: live),
                                active: menuBarActivity.isActive)
    }

    /// What the session gets: Demo forces dry run whatever the mode switch says.
    var effectiveMode: InputMode {
        BrainLaunch.effectiveMode(requested: forcedMode ?? mode, provider: provider)
    }

    /// Keychain accounts handed to the brain we start, as environment variables
    /// of that process only: the selected provider's, the Live model's, and
    /// OpenAI's (speech-to-text, safety checker). Read only for our own brain.
    var keyAccountsForBrain: [String] {
        BrainLaunch.brainKeyAccounts(provider: provider, liveProvider: LiveProviders.forApp(liveProvider))
            + fastModel.keyAccounts
    }

    /// What to say when the app uses a brain it did not start.
    var externalBrainNote: String {
        let account = BrainLaunch.provider(named: provider).keyAccount
        return BrainLaunch.externalBrainNote(brainURL: brainURL, provider: provider,
                                             keySaved: account.map { KeychainStore.has(account: $0) } ?? false)
    }

    /// Plain-words check before a real run: does the picked provider have a key?
    var missingKey: String? {
        let p = BrainLaunch.provider(named: provider)
        guard let account = p.keyAccount, !KeychainStore.has(account: account) else { return nil }
        return "\(p.name) needs a key. Paste it in Settings > Models."
    }

    var current: TaskRecord? { tasks.first { $0.state == "active" } }
    /// A task the brain is working on, or has waiting.
    var taskRunning: Bool { tasks.contains { $0.state == "active" || $0.state == "queued" } }

    /// Why an update waits before it restarts Flick by itself; nil: nothing
    /// runs, is heard or said. A label the brain never took back ("Thinking"
    /// with no task) counts for `labelAlone` seconds and is cleared then.
    var busy: Updater.Busy? {
        if taskRunning { return .task }
        if microphoneOpen && (hearing || listening) { return .other("the user is speaking") }
        if flickSpeaking() { return .other("Flick is speaking") }
        guard [.thinking, .working, .waiting].contains(label) else { return nil }
        if audioClock() - labelSince < Self.labelAlone { return .other("the brain says \"\(label.word)\"") }
        AppLog.write("cleared the label \"\(label.word)\": no task ran for \(Int(Self.labelAlone)) s")
        forgetBusyLabel()
        return nil
    }
    static let labelAlone: TimeInterval = 60
    private var labelSince: TimeInterval = 0

    /// Nothing says "Thinking", "Working" or "Waiting for you" any more.
    private func forgetBusyLabel() {
        label = .idle
        // A recording kept for the next connection still shows that it waits.
        guard !endWhenConnected, [.thinking, .working, .waiting].contains(overlay.model.state) else { return }
        overlay.model.set(state: .idle)
    }

    /// The session is over, however it ended: its tasks are too, and no brain
    /// is left to take its label back.
    private func sessionEnded() {
        forgetBusyLabel()
        guard taskRunning else { return }
        tasks = TaskBook.endingUnfinished(tasks)
        HistoryStore.save(tasks, session: brainSession)
    }

    /// "Stop task and restart": the task stops as with Esc, which releases
    /// every key and button Flick holds, and its record is closed.
    func stopForRestart() {
        AppLog.write("update: stopping the running task for the restart")
        stop()
        sessionEnded()
    }
    var recent: [TaskRecord] { Array(tasks.filter { $0.state != "active" }.prefix(3)) }

    // MARK: - Session

    private var connectionAttempt = UUID()

    /// Start the local brain if needed (and allowed), then open the session.
    func connect() {
        reconnectWork?.cancel()  // a connect now replaces a scheduled retry
        reconnectWork = nil
        let attempt = UUID()
        connectionAttempt = attempt
        session?.close()
        session = nil
        sessionEnded()
        brainReportsVoiceLocal = nil  // the next brain says for itself
        // Nothing is captured or sent before the user accepted the disclosure.
        guard disclosureAccepted else {
            status = .off
            needsDisclosure = true
            showDisclosure()
            return
        }
        guard let url = BrainLaunch.sessionURL(brainURL) else {
            let why = "Enter a valid ws:// or wss:// address in Settings > Brain."
            status = .unreachable(why)
            brainNote = why
            failPending(why)
            endLiveWithoutSession()
            return
        }
        status = .connecting
        guard autoStartBrain, BrainLaunch.localEndpoint(url.absoluteString) != nil else {
            brainNote = brain.running ? nil : externalBrainNote  // keys are never pushed to a brain we did not start
            openSession(at: url)
            return
        }
        brainNote = brain.running ? nil : "Starting the brain"
        ensureBrain(url.absoluteString) { [weak self] outcome in
            // A newer connect() owns the session now; this completion is stale.
            guard let self, self.connectionAttempt == attempt else { return }
            switch outcome {
            case .started:
                self.brainNote = nil
                self.openSession(at: url)
            case .alreadyRunning where !self.brain.running:
                // Something this app did not start holds the brain's port: it
                // could be another user's process or a sandboxed app, so it
                // gets no session. A brain the user runs
                // on purpose works with "Start the brain automatically" off.
                let why = BrainLaunch.foreignListenerNote(url: url.absoluteString)
                self.brainNote = why
                self.status = .unreachable(why)
                self.failPending(why)
                self.endLiveWithoutSession()
            case .alreadyRunning:
                self.brainNote = nil
                self.openSession(at: url)
            case .failed(let why):
                self.brainNote = why
                self.status = .unreachable(why)
                self.failPending(why)
                self.endLiveWithoutSession()
                if self.reconnectAttempt > 0 { self.recover(after: why) }  // a retry that failed: the next one
            }
        }
    }

    /// Starts the brain we own (or finds one running), then calls `done` on
    /// the main queue; replaced in tests so no real brain starts.
    lazy var ensureBrain: (String, @escaping (BrainProcess.Outcome) -> Void) -> Void = { [unowned self] url, done in
        let accounts = self.keyAccountsForBrain
        let read = self.brainKeys
        self.brain.customCommand = self.provider == "Custom command" ? self.customCommand : nil
        self.brain.ensure(brainURL: url, providerSpec: self.providerSpec, arguments: self.brainArguments,
                          keys: { read(accounts) }, done: done)
    }

    /// No session can open (the brain did not start, for example after a
    /// mode change reconnected Live): Live turns off and closes the mic
    /// instead of showing Listening with audio going nowhere.
    private func endLiveWithoutSession() {
        guard live else { return }
        endLive(notify: false)
        overlay.model.showError("No brain to talk to: Live is off")
    }

    /// A key or the model changed: restart the brain we started so it picks them up.
    func brainSettingsChanged() {
        switch BrainLaunch.settingsChange(brainRunning: brain.running, sessionOpen: session != nil) {
        case .nothing:
            return
        case .reconnect:
            connect()  // re-apply the effective mode (Demo = dry run)
        case .restart:
            DispatchQueue.global().async { [self] in
                brain.stop()
                DispatchQueue.main.async { self.connect() }
            }
        }
    }

    /// Applies a provider or model change; replaced in tests to count calls.
    lazy var applyBrainSettings: () -> Void = { [unowned self] in self.brainSettingsChanged() }

    /// Onboarding's model cards. On Run onboarding again while connected, the
    /// running brain and session switch to the new model at once, so frames
    /// never keep going to the old company while the menu bar names the new
    /// one; on a first run nothing is connected yet and nothing else happens.
    /// ChatGPT plan restarts through `setUseChatGPTPlan`.
    func chooseModel(_ name: String) {
        if name == ChatGPTPlan.providerName { setUseChatGPTPlan(true); return }
        guard provider != name else { return }
        if name == "Demo" {
            useDemoModel()
        } else {
            provider = name
            model = BrainLaunch.provider(named: name).defaultModel
        }
        applyBrainSettings()
    }

    func failPending(_ why: String) {
        pendingText.removeAll()
        if demo == .running {
            demo = .failed(why)
            forcedMode = nil  // the next session uses the mode the user picked
        }
    }

    func openSession(at url: URL) {
        session?.close()
        session = nil
        var cfg = SessionConfig()
        if let own = brain.ownerConnection(for: url) {
            // Only the brain this app started, at the address it bound.
            cfg.brainURL = own.url
            cfg.ownerToken = own.token
        } else if autoStartBrain, BrainLaunch.localEndpoint(url.absoluteString) != nil {
            // Auto-start on and a local address, but no brain of ours to prove
            // itself (it exited, or never started): never fall back to a
            // session without the proof.
            let why = BrainLaunch.ownBrainMissingNote
            brainNote = why
            status = .unreachable(why)
            failPending(why)
            endLiveWithoutSession()
            if reconnectAttempt > 0 { recover(after: why) }
            return
        } else {
            cfg.brainURL = url
        }
        cfg.mode = effectiveMode
        cfg.captureMode = captureMode
        cfg.targetApp = captureMode == .app ? sharedApp : nil  // Private mode: input and capture stay in that app
        cfg.confirmations = confirmRisky
        cfg.confirmCountdown = Double(countdown)
        cfg.captureEnabled = disclosureAccepted
        cfg.pointerTolerance = pointerTolerance
        cfg.ownShortcuts = Set([companion.start, companion.open, companion.stop].compactMap { $0 })
        cfg.capture.includeOwnWindows = letModelSeeFlick
        overlay.setVisibleToCapture(letModelSeeFlick)
        cfg.drawingsVisible = drawingsVisible
        overlay.drawing.setVisibleToModel(drawingsVisible)
        cfg.speakLive = liveVoice
        cfg.speech = speechSettings
        // Read only when the cloud voice is picked; it stays in this process.
        cfg.speechKey = { KeychainStore.read(account: "OPENAI_API_KEY") }
        if quietSessions {
            cfg.captureEnabled = false
            cfg.blankFrames = true
            cfg.inputTap = false
            cfg.flyToTargets = false
            cfg.speakLive = false
            cfg.speech = nil  // silent: no spoken `say`, no Keychain read for a cloud voice
            cfg.speechKey = { nil }
        }
        let s = ClientSession(config: cfg, overlay: overlay)
        wire(s)
        status = .connecting
        session = s
        s.start()
    }

    /// What the app does with a session's events. Separate from opening it,
    /// so tests can drive a session that never connects anywhere.
    func wire(_ s: ClientSession) {
        s.events.connected = { [weak self, weak s] created in
            guard let self, let s, self.session === s else { return }
            self.status = .connected
            self.brainSession = created.session
            self.brainReportsVoiceLocal = created.voice_local
            self.rememberedTaskIDs.removeAll()
            self.sendMemory()  // before any queued request, so its plan gets it
            self.resendRecording()
            self.startRecordedSpeech()
            let queued = self.pendingText
            self.pendingText.removeAll()
            queued.forEach { self.session?.sendText($0.text, replay: $0.replay) }
            if self.reconnectAttempt > 0 {  // back after a drop: say so
                self.reconnectAttempt = 0
                self.notify(.reconnected, state: .done)
            }
            // A reconnect keeps Live on, unless the voice now stays on this Mac.
            if self.live && !self.voiceKeptLocal && !self.voiceStaysLocal {
                s.startLive(provider: LiveProviders.forApp(self.liveProvider))
            } else if self.live {
                self.endLive(notify: false)
            }
        }
        s.events.disconnected = { [weak self, weak s] why in
            // A session we closed on purpose (reconnect, demo) reports late; ignore it.
            guard let self, let s, self.session === s else { return }
            // Only a connection that was up, or a retry, recovers by itself:
            // a session refused before it opened (Drive without Input
            // Monitoring) would only fail again.
            let lost = self.status == .connected || self.reconnectAttempt > 0
            NSLog("Flick: the connection to the brain ended: %@", why)
            self.status = .unreachable(why)
            self.sessionEnded()
            // The lost connection is the news; a recording not sent yet waits for the next one.
            if !self.endWhenConnected { self.stopWaitingForWords() }
            self.failPending(why)
            if self.live { self.endLive(notify: false) }
            if lost { self.recover(after: why) }
        }
        s.events.liveState = { [weak self, weak s] l in
            guard let self, let s, self.session === s else { return }
            self.liveDetail = l.error ?? l.provider.map { "\($0.split(separator: ":").last ?? "") · \(Int((l.fps ?? 1).rounded())) fps" }
            if !l.on && self.live { self.endLive(notify: false) }
        }
        s.events.say = { [weak self] text, ack in
            self?.demoSaid = text
            // "Opening Calculator" says what starts, not how it ended: never the answer.
            if !ack { self?.showAnswer(text) }
            self?.showReply(text, ack: ack)
        }
        s.events.label = { [weak self] l in
            guard let self else { return }
            self.label = FlickState(label: l.label)
            self.labelSince = self.audioClock()
            if let model = l.model { ChatGPTPlanModel.shared.used = model }
        }
        // The companion shows the brain's resting Listening only while the
        // mic is open; the stall stop (`checkMicrophoneAudio`) closes it too.
        s.microphoneOpen = { [weak self] in self?.microphoneOpen ?? false }
        s.events.task = { [weak self] t in
            self?.stopWaitingForWords()
            self?.taskUpdated(t)
        }
        s.events.liveTranscript = { [weak self] t in
            guard t.role == "user" else { return }
            if t.final == true { self?.stopWaitingForWords() } else { self?.heardSoFar(t.text) }
        }
        s.events.commandDone = { [weak self] c, out in
            if c.line.hasPrefix("type ") { self?.insertFinished(ok: out.ok, dryRun: c.mode == InputMode.dryRun.rawValue) }
            self?.commandDone(c, out)
        }
        s.events.error = { [weak self] e in
            self?.stopWaitingForWords()
            if e.code.hasPrefix("audio") { self?.talkLog("the brain on the recording: \(e.message)") }
            if e.code == "insert" || e.code == "bad_event" { self?.insertFinished(ok: false, dryRun: false) }
            // The overlay shows the short line (ClientSession); when that
            // line could not say it all, the card has the whole reason.
            let n = CompanionNotice.error(code: e.code, message: e.message)
            if n.full != n.short { self?.showProblem(n.full) }
        }
        s.events.clock = { [weak self] c in self?.clock(c) }
        s.events.log = { NSLog("Flick: %@", $0) }
    }

    /// `replay`: History's "Replay in Dry-run". The title may have been written
    /// by the model or the Live model, so the brain starts it as a model task
    /// (origin "model") and it never becomes a remembered task or preference.
    func ask(_ text: String, replay: Bool = false) {
        let t = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !t.isEmpty else { return }
        forgetHeardWords()
        if let session, status == .connected, disclosureAccepted {
            session.sendText(t, replay: replay)  // also resumes input after a stop
        } else {
            // Sent once the session is up (the brain may take a few seconds to start).
            pendingText.append(PendingText(text: t, replay: replay))
            if status != .connecting { connect() }
        }
        draft = ""
    }

    // MARK: - First-run dry run

    var demoSaid = ""
    var demoTaskID: String?

    /// Onboarding's "Use the Demo model": the scripted model, no key, no network.
    func useDemoModel() {
        provider = "Demo"
        model = BrainLaunch.provider(named: "Demo").defaultModel
    }

    /// A safe first run: a dry-run session (nothing is posted to any app) with
    /// the picked model, or the scripted Demo model when no key is set.
    func runDemo() {
        if let missing = missingKey {
            demo = .failed(missing + " Or go back and pick the Demo model.")
            return
        }
        demo = .running
        demoInstant = false
        demoSaid = ""
        demoTaskID = nil
        forcedMode = .dryRun
        pendingText = ["Find the most obvious button on screen and say what it does. Dry run: do not change anything."]
        connect()
    }

    /// The first value moment, before any key: an instant command in a dry
    /// run. The brain matches "scroll down" before any model call, so it
    /// works with no model key and makes no network call.
    var demoInstant = false
    static let instantDemoText = "scroll down"

    func runInstantDemo() {
        demo = .running
        demoInstant = true
        demoSaid = ""
        demoTaskID = nil
        forcedMode = .dryRun
        pendingText = [PendingText(text: Self.instantDemoText)]
        connect()
    }

    /// Called from task updates; finishes the demo and returns to the chosen mode.
    func demoProgress(_ t: TaskUpdated) {
        guard demo == .running else { return }
        if demoTaskID == nil { demoTaskID = t.task_id }
        guard t.task_id == demoTaskID, t.state == "done" || t.state == "stopped" else { return }
        let key = TaskBook.run(session: brainSession, task: t.task_id)
        let planned = tasks.first { $0.run == key }?.steps.count ?? 0
        demo = t.state == "done" ? .done(planned: planned, said: demoSaid)
            : .failed(t.notes?.last ?? "The dry run stopped before it finished.")
        forcedMode = nil
        connect()
    }

    func stop() {
        pendingText.removeAll()  // a request still waiting for the brain is dropped too
        session?.userStop()
    }

    // MARK: - Microphone audio arrival

    /// Push to talk, Live or always listening has the microphone open.
    var microphoneOpen: Bool { listening || live || handsFree }

    /// Starts the watchdog for one capture run and wires the mic callbacks to
    /// that run's generation, so a late callback from an earlier run is ignored.
    /// `handsFree`: chunks go through the utterance detector instead of
    /// straight to the brain. `talk`: the talk key or the mic button's
    /// one request (`Recording`).
    private func beginAudioCapture(requiresLive: Bool, handsFree: Bool = false, talk: Bool = false) {
        audioWarningShowing = false
        audioWatchLock.lock()
        audioGeneration &+= 1
        let gen = audioGeneration
        audioWatch.start(now: audioClock())
        audioWatchLock.unlock()
        mic.onLevel = { [weak self] lv in
            DispatchQueue.main.async {
                guard let self, self.audioGeneration == gen else { return }
                self.overlay.model.setMicLevel(lv)
            }
        }
        mic.onChunk = { [weak self] c in
            guard let self else { return }
            self.audioWatchLock.lock()
            let current = self.audioGeneration
            self.audioWatchLock.unlock()
            guard current == gen else { return }
            if requiresLive && !self.live { return }
            self.noteAudio(gen, at: self.audioClock())
            if handsFree {
                self.handsFreeChunk(c, gen: gen)
                return
            }
            if talk {
                self.talkLock.lock()
                self.talkInbox.append(c)
                self.talkLock.unlock()
                self.onMain { self.takeTalkAudio(gen) }
                return
            }
            self.audioSeq &+= 1
            self.session?.sendAudio(c, seq: self.audioSeq)
        }
        stopAudioWatch?()
        stopAudioWatch = startAudioWatch { [weak self] in self?.checkMicrophoneAudio() }
    }

    private func endAudioCapture() {
        stopAudioWatch?()
        stopAudioWatch = nil
        audioWarningShowing = false
        audioWatchLock.lock()
        audioGeneration &+= 1
        audioWatch.stop()
        audioWatchLock.unlock()
    }

    private func noteAudio(_ gen: Int, at t: TimeInterval) {
        audioWatchLock.lock()
        let recovered = gen == audioGeneration ? audioWatch.pcm(now: t) : false
        audioWatchLock.unlock()
        guard recovered else { return }
        if Thread.isMainThread {
            clearAudioWarning()
        } else {
            DispatchQueue.main.async { [weak self] in self?.clearAudioWarning() }
        }
    }

    /// The pill may show the warning, or Idle once the overlay's 4 s error
    /// reset ran, or Listening: in any of these the mic is the news.
    /// Never over a pending confirmation (leaving Waiting answers it no) or
    /// the agent's own Thinking or Working.
    private var pillShowsMicState: Bool {
        let m = overlay.model
        return m.state == .idle || m.state == .listening || (m.state == .error && m.labelText == Self.noAudioWarning)
    }

    private func clearAudioWarning() {
        guard audioWarningShowing else { return }
        audioWarningShowing = false
        if listening || live || hearing, pillShowsMicState {
            overlay.model.set(state: .listening)
        } else if handsFree, overlay.model.state == .error {
            overlay.model.set(state: .idle)  // always listening: the live dot says the mic is on
        }
    }

    /// No PCM for this long (the warning came at `MicrophoneAudioWatch`'s
    /// 2 s, then 10 s more): the capture is stopped, with a clear message.
    static let micStopAfter: TimeInterval = MicrophoneAudioWatch.defaultTimeout + 10
    static let liveMicStopped = "Microphone stopped: Live is off"
    static let talkMicStopped = "Microphone stopped: no sound"

    /// Called while capture is active: warns once no PCM arrived for the
    /// watchdog's timeout, keeps the warning on the pill while the stall goes
    /// on (the overlay clears errors after 4 s), and after `micStopAfter`
    /// without PCM stops: Live ends, push to talk stops listening. Quiet
    /// audio still delivers PCM, so it stays healthy.
    func checkMicrophoneAudio() {
        guard microphoneOpen else { return }
        let now = audioClock()
        audioWatchLock.lock()
        let stalled = audioWatch.check(now: now)
        let stalledFor = audioWatch.stalledFor(now: now)
        audioWatchLock.unlock()
        if let stalledFor, stalledFor >= Self.micStopAfter {
            if live {
                endLive(notify: true)
                overlay.model.showError(Self.liveMicStopped)
            } else if handsFree {
                stopHandsFree()
                overlay.model.showError(Self.talkMicStopped)
            } else {
                if let r = recording, r.heard, r.samples > 0 {
                    stopListening(by: "the microphone stalled")  // what was said still goes
                } else {
                    dropRecording(by: "the microphone stalled")
                    overlay.model.showError(Self.talkMicStopped)
                }
            }
            return
        }
        // The first warning too waits for a free pill: over Waiting it would
        // answer the pending confirmation no. Once the pill is free, the next
        // check shows it (audioWarningShowing is set either way).
        if stalled { audioWarningShowing = true }
        if audioWarningShowing, stalledFor != nil, pillShowsMicState, overlay.model.labelText != Self.noAudioWarning {
            overlay.model.showError(Self.noAudioWarning)
        }
    }

    // MARK: - Live

    /// Live on: the mic streams continuously to the live model, which watches
    /// the screen and acts through the same safety gate and modes.
    func setLive(_ on: Bool) {
        if on == live { return }
        if !on { wantsLive = false; endLive(notify: true); return }
        // Live streams the mic to its model: refused while the voice stays on
        // this Mac (the brain refuses it too), before asking for any consent.
        if voiceKeptLocal || voiceStaysLocal {
            wantsLive = false
            overlay.model.showError("Voice stays on this Mac: Live is off")
            return
        }
        // The Live model's company must be in what the user accepted; if it
        // is new, ask first (accepting turns Live on). No audio or frame before.
        guard consent.covers(recipients(includeLive: true)) else {
            wantsLive = true
            needsDisclosure = true
            showDisclosure()
            return
        }
        if listening { stopListening(by: "Live") }
        stopHandsFree()  // Live streams the microphone to its own model
        mic.deviceID = chosenMicrophone
        mic.echoCancellation = false
        beginAudioCapture(requiresLive: true)
        do { try mic.start() } catch {
            endAudioCapture()
            overlay.model.showError("Microphone unavailable")
            return
        }
        live = true
        liveDetail = "Starting"
        if let session, status == .connected { session.startLive(provider: LiveProviders.forApp(liveProvider)) } else if status != .connecting { connect() }
        overlay.model.set(state: .listening)
    }

    func endLive(notify: Bool) {
        guard live else { return }
        live = false
        liveDetail = nil
        mic.stop()
        endAudioCapture()
        if notify { session?.stopLive() }
        overlay.model.setMicLevel(0)
        overlay.model.set(state: .idle)
    }

    /// Push to talk: hold the talk shortcut (`stopListening` on release), or,
    /// with `oneRequest`, the mic button: Flick finds the end itself. In Live
    /// mode the mic is already open.
    func startListening(oneRequest: Bool = false) {
        session?.stopSpeaking()  // the talk shortcut silences Flick at once
        guard !listening, !live, !handsFree else { return }
        guard disclosureAccepted else { needsDisclosure = true; showDisclosure(); return }
        if session == nil || status != .connected { connect() }
        session?.resumeInput()
        endReply()
        forgetHeardWords()
        stopWaitingForWords()
        mic.deviceID = chosenMicrophone
        mic.echoCancellation = false
        recording = Recording(oneRequest: oneRequest)
        takeInbox()
        beginAudioCapture(requiresLive: false, talk: true)
        do {
            try mic.start()
            listening = true
            session?.userSpeaking(true)
            overlay.model.set(state: .listening)
            talkLog("recording started by the \(oneRequest ? "mic button" : "talk key")")
        } catch {
            recording = nil
            endAudioCapture()
            overlay.model.showError("Microphone unavailable")
            talkLog("recording did not start: microphone unavailable")
        }
    }

    /// The end of a recording, however it came: what was said goes to the
    /// brain, now or as soon as it is connected.
    func stopListening(by why: String = "the talk key") {
        guard listening, !live else { return }
        mic.stop()
        takeTalkAudio(audioGeneration)  // the last samples, still waiting for the main thread
        guard var r = recording else { return }
        closeTalkMicrophone()
        if !r.heard { r.audio = r.unheard }  // a quiet voice, a quick second click: the brain decides
        recording = r
        sendRecording()
        overlay.model.set(state: .thinking)
        waitForWords()
        if status == .connected {
            finishRecording()
        } else {
            endWhenConnected = true  // starting, or reconnecting: sent once it is up
            if status != .connecting, reconnectAttempt == 0 { connect() }
        }
        talkLog(r.summary(by: why, outcome: status == .connected ? "sent" : "kept until the brain is connected"))
    }

    /// Esc on the strip: stop listening and send nothing.
    func cancelListening() {
        guard listening, !live else { return }
        dropRecording(by: "Esc")
        overlay.model.set(state: .idle)
    }

    private func dropRecording(by why: String) {
        guard listening, !live else { return }
        mic.stop()
        takeTalkAudio(audioGeneration)
        talkLog(recording?.summary(by: why, outcome: "not sent") ?? "recording ended by \(why), not sent")
        closeTalkMicrophone()
        // A held key's audio is in the brain already: it must not open the next request.
        if recording?.sent ?? 0 > 0 { session?.dropAudio() }
        recording = nil
    }

    private func closeTalkMicrophone() {
        pressedAt = nil
        endAudioCapture()
        listening = false
        hearing = false
        session?.userSpeaking(false)
        overlay.model.setMicLevel(0)
    }

    // MARK: - One recording: the talk key, or one request from the mic button

    struct Recording {
        /// The mic button: ends by itself. The talk key ends when it is let go.
        let oneRequest: Bool
        var detector = UtteranceDetector(tuning: .oneRequest)
        /// Speech was found (the talk key: assumed). From then on audio goes to the brain.
        var heard: Bool
        /// The mic button's audio before that, kept here only.
        var unheard: [Int16] = []
        /// All that is for the brain, and how much of it this connection has:
        /// after a reconnect it goes again from the start.
        var audio: [Int16] = []
        var sent = 0
        var samples = 0
        var loudest = -120.0
        /// The last words the brain made out so far, and when they last changed (seconds in).
        var lastWords = ""
        var wordsAt: Double?
        var started = Date()

        init(oneRequest: Bool) {
            self.oneRequest = oneRequest
            heard = !oneRequest
        }

        var seconds: Double { Double(samples) / 24_000 }

        /// One line for the app's log. Never the words.
        func summary(by why: String, outcome: String) -> String {
            String(format: "recording ended by %@: %.1f s, loudest %.0f dBFS, %@, %@ (%.1f s of audio)", why, seconds, loudest,
                   oneRequest ? (heard ? "speech found" : "no speech found") : "held key", outcome, Double(audio.count) / 24_000)
        }
    }

    private(set) var recording: Recording?
    /// Microphone chunks on their way from the audio thread to the main one.
    private let talkLock = NSLock()
    private var talkInbox: [Data] = []
    private var endWhenConnected = false

    /// No speech for this long after the click: Flick stops by itself.
    static let nothingHeardAfter: TimeInterval = 8
    /// A room too loud to hear a pause in: the request ends when no new words came for this long.
    static let noNewWordsAfter = 3.5
    /// The brain takes 120 s at a time and drops a longer recording whole: end and send before that.
    static let longestRecording: TimeInterval = 115
    static let nothingHeard = "I didn't hear anything"
    static let notConnected = "Not connected. Your words were not sent"
    static let noWords = "No answer from speech. Try again"
    /// A press this long on the mic button is a hold: letting go sends.
    static let holdAfter: TimeInterval = 0.4

    /// The recording is over: the brain transcribes it and runs it (tests replace it).
    lazy var endRequest: () -> Void = { [weak self] in self?.session?.endAudio() }
    /// Where the recording lines go (tests replace it).
    lazy var talkLog: (String) -> Void = { AppLog.write($0) }

    @discardableResult private func takeInbox() -> [Data] {
        talkLock.lock()
        defer { talkLock.unlock() }
        let all = talkInbox
        talkInbox.removeAll()
        return all
    }

    /// Main thread: the microphone's new chunks, in order.
    private func takeTalkAudio(_ gen: Int) {
        guard audioGeneration == gen, recording != nil else { return }
        for c in takeInbox() { recordingChunk(Self.samples(c)) }
    }

    private func recordingChunk(_ samples: [Int16]) {
        guard var r = recording, !samples.isEmpty else { return }
        r.samples += samples.count
        r.loudest = max(r.loudest, UtteranceDetector.dbfs(samples))
        var over = false
        if r.oneRequest {
            if !r.heard { r.unheard += samples }
            for e in r.detector.push(samples) {
                switch e {
                case .started(let preroll):
                    r.heard = true
                    r.unheard.removeAll()
                    r.audio += preroll
                    hearing = true
                case .audio(let s): r.audio += s
                case .ended: over = true
                }
            }
        } else {
            r.audio += samples
        }
        recording = r
        sendRecording()
        guard listening, !stoppingRecording else { return }
        stoppingRecording = true  // the closing microphone's last samples come through here too
        defer { stoppingRecording = false }
        if pressedAt != nil {
            if !mouseIsDown() { micButtonUp() }
            // Held: a pause is not the end, letting go is.
            if pressedAt != nil, r.seconds < Self.longestRecording { return }
        }
        guard listening else { return }
        if over, r.oneRequest {
            stopListening(by: "end of speech")
        } else if r.seconds >= Self.longestRecording {
            stopListening(by: "its length")
        } else if r.oneRequest, !r.heard, r.seconds >= Self.nothingHeardAfter {
            dropRecording(by: "silence")
            overlay.model.showError(Self.nothingHeard)
        }
    }

    /// The words so far, from the brain while the user speaks; empty: sound
    /// without words. The same words again after a while: the user is done, and
    /// what the microphone still hears is the room.
    private func heardSoFar(_ text: String) {
        guard var r = recording, r.oneRequest, listening, r.heard else { return }
        // Only the end counts: of a long recording the brain sends just the last part.
        let last = text.lowercased().split { !$0.isLetter && !$0.isNumber }.suffix(3).joined(separator: " ")
        guard let at = r.wordsAt, last.isEmpty || last == r.lastWords else {
            r.lastWords = last
            r.wordsAt = r.seconds
            recording = r
            return
        }
        guard pressedAt == nil else { return }  // held: letting go is the end
        if r.seconds - at >= (r.lastWords.isEmpty ? Self.nothingHeardAfter : Self.noNewWordsAfter) {
            stopListening(by: r.lastWords.isEmpty ? "no words" : "no new words")
        }
    }

    private var stoppingRecording = false

    /// What the brain does not have yet, in 40 ms chunks.
    private func sendRecording() {
        guard status == .connected, let r = recording, r.sent < r.audio.count else { return }
        var at = r.sent
        while at < r.audio.count {
            let end = min(at + Self.handsFreeChunkSamples, r.audio.count)
            sendUtteranceAudio(PCMChunker.littleEndian(Array(r.audio[at..<end])))
            at = end
        }
        recording?.sent = at
    }

    private func finishRecording() {
        endRequest()
        recording = nil
    }

    /// A new connection: a recording still running, or waiting for the brain,
    /// goes to it from the start.
    func resendRecording() {
        guard recording != nil else { return }
        recording?.sent = 0
        sendRecording()
        guard endWhenConnected else { return }
        endWhenConnected = false
        talkLog("the recording kept for the brain is sent now")
        finishRecording()
    }

    private(set) var pressedAt: TimeInterval?
    /// The pointer's button is down now. The row with the pressed button
    /// gives way to the listening row, so its release may never be reported.
    var mouseIsDown: () -> Bool = { NSEvent.pressedMouseButtons & 1 == 1 }

    /// The pointer went down on the strip's mic button: the microphone
    /// turns on or off. Nothing is held and no click sends anything.
    func micButtonDown() {
        micButtonTapped()
        pressedAt = nil
    }

    /// ... and up. A click leaves Flick listening until the request is over;
    /// after a hold, letting go sends, like the talk key.
    func micButtonUp() {
        guard let at = pressedAt else { return }
        pressedAt = nil
        if listening, audioClock() - at >= Self.holdAfter { stopListening(by: "letting go of the mic button") }
    }

    /// How to finish, beside the words while Flick listens.
    var finishHint: String {
        handsFree ? "Click to turn off" : ""
    }

    // MARK: - The words heard

    /// Words are due: the request went to the brain and nothing came back yet.
    private(set) var waitingForWords = false
    private var wordsWatch: DispatchWorkItem?
    static let wordsTimeout: TimeInterval = 30

    private func waitForWords() {
        stopWaitingForWords()
        waitingForWords = true
        let work = DispatchWorkItem { [weak self] in self?.wordsOverdue() }
        wordsWatch = work
        DispatchQueue.main.asyncAfter(deadline: .now() + Self.wordsTimeout, execute: work)
    }

    func stopWaitingForWords() {
        wordsWatch?.cancel()
        wordsWatch = nil
        waitingForWords = false
        endWhenConnected = false
    }

    /// No words, no task and no error from the brain: never left thinking.
    func wordsOverdue() {
        guard waitingForWords else { return }
        let kept = endWhenConnected
        stopWaitingForWords()
        recording = nil
        talkLog(kept ? "the recording was never sent: the brain did not connect" : "no answer for the recording in \(Int(Self.wordsTimeout)) s")
        if overlay.model.state == .thinking || kept { overlay.model.showError(kept ? Self.notConnected : Self.noWords) }
    }

    /// The last request's words leave the strip when the next one begins.
    private func forgetHeardWords() {
        if overlay.model.bubble?.style == .transcript { overlay.model.bubble = nil }
    }

    /// Recorded speech (`FLICK_TEST_AUDIO`) started already: once per launch.
    var recordedSpeechStarted = false

    /// With a recorded microphone, the first connection listens to it, the
    /// way `FLICK_TEST_TALK` says (`TestAudio.Talk`). Only the held talk key
    /// is let go when the recording ends; otherwise silence follows and the
    /// app has to find the end itself.
    func startRecordedSpeech(_ talk: TestAudio.Talk = TestAudio.talk()) {
        guard let recording = mic as? RecordedMicrophone, !recordedSpeechStarted else { return }
        recordedSpeechStarted = true
        switch talk {
        case .click: break  // a real click on the mic button starts it
        case .button, .key: _ = recording; micButtonTapped()  // one mode: the microphone turns on
        }
    }

    // MARK: - Always listening

    /// The utterance detector runs on the audio thread; this lock guards it.
    private let detectorLock = NSLock()
    private var detector = UtteranceDetector()
    /// One utterance's PCM16 goes out in 40 ms chunks, like push to talk.
    static let handsFreeChunkSamples = 960

    /// Is Flick's own voice playing now (read on the audio thread).
    lazy var flickSpeaking: () -> Bool = { [weak self] in self?.session?.speaker?.isSpeaking ?? false }
    /// One chunk of an utterance to the brain.
    lazy var sendUtteranceAudio: (Data) -> Void = { [weak self] d in
        guard let self else { return }
        self.audioSeq &+= 1
        self.session?.sendAudio(d, seq: self.audioSeq)
    }
    /// The utterance is over: the brain transcribes it and runs it, or folds
    /// it into the running task.
    lazy var endUtterance: () -> Void = { [weak self] in self?.session?.endAudio(handsFree: true) }
    lazy var dropUtterance: () -> Void = { [weak self] in self?.session?.dropAudio() }

    /// The microphone's one shortcut: on, and off again.
    var listenShortcut: Shortcut { companion.start }

    /// "Press ⌃⌘ to turn the microphone on".
    var listenHint: String {
        "Press \(companion.start.display) to turn the microphone \(handsFree ? "off" : "on")"
    }

    /// The microphone is open for the user's voice (not Live).
    var micActive: Bool { listening || handsFree }

    /// The strip's mic button (and ⌘D): the microphone on or off. On, Flick
    /// listens until it is turned off, through tasks and after them.
    func micButtonTapped() {
        toggleHandsFree()
    }

    /// The start shortcut and the strip's mic button in always listening.
    func toggleHandsFree() {
        micPause.userSwitched()
        handsFree ? stopHandsFree() : startHandsFree()
    }

    /// Held while the Mac is locked or asleep (`MicPause`).
    var micPause = MicPause()

    /// The Mac was locked or goes to sleep: the microphone closes and what
    /// was half heard is dropped, so nothing said to a locked Mac is acted on.
    func micPauseBegan(_ reason: MicPause.Reason) {
        guard micPause.began(reason, micOn: handsFree) else { return }
        AppLog.write("microphone paused: the Mac is \(reason == .locked ? "locked" : "going to sleep")")
        stopHandsFree(dropping: true)
    }

    /// Unlocked or awake again: the microphone is as the user left it, and
    /// the strip says so.
    func micPauseEnded(_ reason: MicPause.Reason) {
        guard micPause.ended(reason) else { return }
        startHandsFree()
        guard handsFree else { return }
        AppLog.write("microphone on again")
        overlay.model.overheard("Microphone on again")
    }

    func startHandsFree() {
        guard !handsFree else { return }
        if live {
            overlay.model.showError("Live is on: it is already listening")
            return
        }
        guard disclosureAccepted else { needsDisclosure = true; showDisclosure(); return }
        if listening { stopListening(by: "always listening") }
        if session == nil || status != .connected { connect() }
        session?.resumeInput()
        detectorLock.lock()
        detector.reset()
        detectorLock.unlock()
        // Made here, on the main thread: the audio thread only calls them.
        _ = (flickSpeaking, sendUtteranceAudio, endUtterance)
        mic.deviceID = chosenMicrophone
        mic.echoCancellation = true
        beginAudioCapture(requiresLive: false, handsFree: true)
        do {
            try mic.start()
            handsFree = true
        } catch {
            endAudioCapture()
            mic.echoCancellation = false
            overlay.model.showError("Microphone unavailable")
        }
    }

    /// `dropping`: what was half heard is forgotten, not sent as a request.
    func stopHandsFree(dropping: Bool = false) {
        guard handsFree else { return }
        handsFree = false
        mic.stop()
        endAudioCapture()
        mic.echoCancellation = false
        detectorLock.lock()
        let midUtterance = detector.inSpeech
        detector.reset()
        detectorLock.unlock()
        // Words already sent are not left in the brain's buffer, where they
        // would be prepended to the next push to talk.
        if midUtterance { dropping ? dropUtterance() : endUtterance() }
        hearing = false
        overlay.model.setMicLevel(0)
        if overlay.model.state == .listening { overlay.model.set(state: .idle) }
    }

    /// Audio thread (the tests' main thread): one microphone chunk.
    func handsFreeChunk(_ chunk: Data, gen: Int) {
        let samples = Self.samples(chunk)
        let speaking = flickSpeaking()
        detectorLock.lock()
        let events = detector.push(samples, speaking: speaking)
        detectorLock.unlock()
        for e in events {
            switch e {
            case .started(let preroll):
                onMain { [weak self] in self?.heardSpeechStart(gen) }
                var rest = preroll[...]
                while !rest.isEmpty {
                    let part = rest.prefix(Self.handsFreeChunkSamples)
                    rest = rest.dropFirst(part.count)
                    sendUtteranceAudio(PCMChunker.littleEndian(Array(part)))
                }
            case .audio(let s):
                sendUtteranceAudio(PCMChunker.littleEndian(s))
            case .ended:
                endUtterance()
                onMain { [weak self] in self?.heardSpeechEnd(gen) }
            }
        }
    }

    /// Barge-in: the user spoke. Flick stops talking at once and listens;
    /// the words go to the brain, which folds them into a running task.
    private func heardSpeechStart(_ gen: Int) {
        guard handsFree, audioGeneration == gen else { return }
        session?.stopSpeaking()
        endReply()  // the user is talking: their words take the island
        forgetHeardWords()
        session?.resumeInput()  // a new instruction after Esc Esc, like typed text
        session?.userSpeaking(true)
        hearing = true
        if pillShowsMicState { overlay.model.set(state: .listening) }
    }

    private func heardSpeechEnd(_ gen: Int) {
        guard audioGeneration == gen else { return }
        hearing = false
        talkLog("always listening: one utterance ended by end of speech, sent")
        session?.userSpeaking(false)
        // The brain's own label (Thinking, Working) follows once it has the words.
        if overlay.model.state == .listening { overlay.model.set(state: .idle) }
    }

    private func onMain(_ f: @escaping () -> Void) {
        if Thread.isMainThread { f() } else { DispatchQueue.main.async(execute: f) }
    }

    /// Little-endian PCM16 back to samples.
    static func samples(_ d: Data) -> [Int16] {
        var out = [Int16](repeating: 0, count: d.count / 2)
        d.withUnsafeBytes { raw in
            for i in 0..<out.count {
                out[i] = Int16(bitPattern: UInt16(raw[2 * i]) | UInt16(raw[2 * i + 1]) << 8)
            }
        }
        return out
    }

    // MARK: - Companion: microphone, answer, memory

    /// The saved microphone when it is connected; nil = system default.
    var chosenMicrophone: UInt32? {
        guard companion.microphoneUID != nil else { return nil }
        return MicrophoneChoice.resolve(uid: companion.microphoneUID, in: microphones.inputDevices())?.id
    }

    /// `ack`: a task's start acknowledgement ("Opening Calculator"). It is
    /// over with its task: once the task it announced has run, it is not
    /// shown after it in place of the result.
    func showReply(_ text: String, ack: Bool = false) {
        let t = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !t.isEmpty, forcedMode == nil else { return }
        reply = t
        replyIsAck = ack
        replySawTask = false
        replySince = replyClock()
        replyLastSpoke = replySince
        replyTimer?.invalidate()
        replyTimer = Timer.scheduledTimer(withTimeInterval: 0.25, repeats: true) { [weak self] _ in self?.checkReply() }
    }

    /// Reading time for a reply nobody hears: about 2.5 words a second, and
    /// with `replyLinger` never under `replyMinimum` in sight (a short "Hi!" too).
    static func replyReadTime(_ text: String) -> TimeInterval {
        max(replyMinimum - replyLinger, Double(text.split(whereSeparator: \.isWhitespace).count) / 2.5)
    }

    /// Ends the reply once it has been spoken (or read) and `replyLinger` has passed.
    func checkReply() {
        guard let r = reply else { return endReply() }
        let now = replyClock()
        let st = overlay.model.state
        if let end = Self.replyStep(isAck: replyIsAck, sawTask: &replySawTask, busy: st.busy && st != .listening) {
            switch end {
            case .hold:
                // Said mid-task: the island shows the step until the task ends,
                // so the reply's time starts once it is in sight.
                replySince = now
                return
            case .drop:
                return endReply()
            }
        }
        if session?.speaker?.isSpeaking == true {
            replyLastSpoke = now
            return
        }
        let shownUntil = max(max(replyLastSpoke, replySince + Self.replyReadTime(r)) + Self.replyLinger,
                             replySince + Self.replyMinimum)
        if now >= shownUntil { endReply() }
    }

    enum ReplyStep: Equatable { case hold, drop }

    /// One look at a reply while a task may run: `hold` while the task runs
    /// (the island shows its step); `drop` for a start acknowledgement whose
    /// task has run and ended (it said what started, not how it ended); nil
    /// to time it as usual.
    static func replyStep(isAck: Bool, sawTask: inout Bool, busy: Bool) -> ReplyStep? {
        if busy {
            sawTask = true
            return .hold
        }
        return isAck && sawTask ? .drop : nil
    }

    func endReply() {
        replyTimer?.invalidate()
        replyTimer = nil
        if reply != nil { reply = nil }
    }

    func showAnswer(_ text: String) {
        let t = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !t.isEmpty, forcedMode == nil else { return }  // the first-run dry run shows its own result
        answer = t
        answerNote = nil
        answerIsProblem = false
    }

    /// What went wrong, in full, in the answer card ("What happened").
    func showProblem(_ text: String) {
        let t = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !t.isEmpty else { return }
        answer = t
        answerNote = nil
        answerIsProblem = true
    }

    /// The companion says it in a few words (40 characters at most), the
    /// bubble next to it and the card say it in full.
    func notify(_ n: CompanionNotice, state: FlickState) {
        overlay.model.set(state: state, text: n.short)
        overlay.model.say(n.full)
        showProblem(n.full)
    }

    /// The connection dropped: say so, and try again by itself on the
    /// policy's schedule. After the last try it says it gave up, and the
    /// next request (or Settings) tries again.
    func recover(after why: String) {
        guard disclosureAccepted else {
            reconnectAttempt = 0
            return
        }
        reconnectAttempt += 1
        guard let delay = reconnectPolicy.delay(before: reconnectAttempt) else {
            reconnectAttempt = 0
            notify(.gaveUp(reason: why, tries: reconnectPolicy.tries), state: .error)
            return
        }
        notify(.reconnecting(reason: why, attempt: reconnectAttempt, of: reconnectPolicy.tries), state: .error)
        let work = DispatchWorkItem { [weak self] in
            guard let self, self.reconnectAttempt > 0 else { return }
            self.connect()
        }
        reconnectWork = work
        scheduleReconnect(delay, work)
    }

    /// Runs a retry after its delay; replaced in tests so it runs at once.
    lazy var scheduleReconnect: (Double, DispatchWorkItem) -> Void = { delay, work in
        DispatchQueue.main.asyncAfter(deadline: .now() + delay, execute: work)
    }

    func copyAnswer() {
        guard let answer else { return }
        answerNote = AnswerActions.copy(answer, to: pasteboard) ? "Copied" : "Could not copy"
    }

    /// Type the answer into the focused field of the app the user was in.
    /// The brain runs it as a `type` command through the safety gate, in the
    /// current mode (Dry run only shows it). The popover closes first so
    /// focus goes back to that app.
    func insertAnswer(after delay: TimeInterval = 0.35) {
        guard let answer else { return }
        guard let session, status == .connected else {
            answerNote = "Not connected to the brain."
            return
        }
        NSApp.deactivate()
        DispatchQueue.main.asyncAfter(deadline: .now() + delay) { [weak self] in
            guard let self, self.session === session else { return }
            self.insertPending = session.insertAnswer(answer)
            self.answerNote = self.insertPending ? "Inserting" : "Nothing to insert"
        }
    }

    /// An Insert waits for its `type` command or for the brain's error.
    var insertPending = false

    func insertFinished(ok: Bool, dryRun: Bool) {
        guard insertPending else { return }
        insertPending = false
        answerNote = !ok ? "Insert did not run" : dryRun ? "Dry run: planned, nothing typed" : "Inserted"
    }

    /// Task ids of this session already in memory (ids restart per brain session).
    var rememberedTaskIDs = Set<String>()

    func remember(task: String) {
        memory.record(task: task)
        sendMemory()
    }

    /// The planner context for the brain: the memory when on, else "".
    var memoryContext: String { companion.memoryEnabled ? memory.context() : "" }

    func sendMemory() {
        guard status == .connected else { return }
        session?.setMemory(memoryContext)
    }

    func clearMemory() {
        try? memory.clear()
        sendMemory()
        objectWillChange.send()
    }

    // MARK: - Task bookkeeping

    func taskUpdated(_ t: TaskUpdated) {
        TaskBook.update(t, session: brainSession, mode: effectiveMode.rawValue, in: &tasks)
        // Task ids restart with each brain session; this set is cleared on connect.
        if MemoryPolicy.remembers(t, memoryOn: companion.memoryEnabled, firstRun: forcedMode != nil),
           rememberedTaskIDs.insert(t.task_id).inserted {
            remember(task: t.title)
        }
        HistoryStore.save(tasks, session: brainSession)
        demoProgress(t)
    }

    func commandDone(_ c: WireCommand, _ out: ExecOutcome) {
        var s = Step(id: c.cmd_id, line: c.line, text: Step.words(for: c.line), status: out.ok ? .done : .failed, ok: out.ok, via: out.via)
        if let w = confirmStarted.removeValue(forKey: c.cmd_id) { s.waitedMs = Date().timeIntervalSince(w) * 1000 }
        TaskBook.record(s, session: brainSession, in: &tasks)
    }

    func clock(_ c: ClockReport) {
        guard let (i, j) = TaskBook.stepIndex(cmd: c.cmd_id, session: brainSession, in: tasks) else { return }
        tasks[i].steps[j].see = c.obs
        tasks[i].steps[j].send = c.net
        tasks[i].steps[j].think = c.inf
        tasks[i].steps[j].act = c.disp
        tasks[i].steps[j].app = c.app
        tasks[i].steps[j].check = c.fb
        HistoryStore.save(tasks, session: brainSession)
    }
}

extension Step {
    /// Plain words for a command line ("click 712 116" -> "Clicked").
    static func words(for line: String) -> String {
        guard let c = CommandParser.parse(line)?.command else { return line }
        switch c {
        case .type(let t): return "Typed \"\(t)\""
        case .click: return "Clicked"
        case .double: return "Double-clicked"
        case .press(let k): return "Pressed \(k.joined(separator: "+"))"
        case .scroll: return "Scrolled"
        case .drag: return "Dragged"
        case .move: return "Moved"
        case .wait(let ms): return "Waited \(ms) ms"
        case .say(let t): return "Said \"\(t)\""
        case .done(let t): return t.isEmpty ? "Done" : t
        case .inspect: return "Looked closer"
        case .pressElement: return "Pressed"
        case .typeElement(_, let t): return "Typed \"\(t)\""
        case .focusElement: return "Focused"
        case .open(let name): return "Opened \(name)"
        case .quit(let name): return "Quit \(name)"
        case .pointAt(_, _, let l), .pointElement(_, let l): return l.isEmpty ? "Pointed" : "Pointed at \"\(l)\""
        case .draw(let d): return DrawWords.done(d)
        case .clearInk: return "Cleared the drawings"
        default: return line
        }
    }
}

enum HistoryStore {
    /// Off for `--self-test`: its dry run never reads or joins the user's history.
    /// Only the app has a history: a test never reads or writes the user's.
    static var enabled = Bundle.main.bundleIdentifier == "dev.flick.desktop"
    /// `FLICK_TEST_HOME` (TestHome) keeps it elsewhere.
    static var folder = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0].appendingPathComponent("Flick")
    static var url: URL {
        let dir = folder
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        return dir.appendingPathComponent("history.json")
    }
    static func load() -> [TaskRecord] {
        guard enabled, let d = try? Data(contentsOf: url) else { return [] }
        return (try? JSONDecoder().decode([TaskRecord].self, from: d)) ?? []
    }
    static func save(_ t: [TaskRecord], session: String?) {
        guard enabled else { return }
        if let d = try? JSONEncoder().encode(TaskBook.retainingHistory(t, session: session)) { try? d.write(to: url, options: .atomic) }
    }
}

/// Permission checks; none of these prompt.
final class PermissionsModel: ObservableObject {
    @Published var screen = CGPreflightScreenCaptureAccess()
    @Published var accessibility = AXIsProcessTrusted()
    // Microphone state lives in MicrophonePermission (FlickClient/Audio.swift).
    private var timer: Timer?

    func poll() {
        stopPolling()
        refresh()
        timer = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] _ in self?.refresh() }
    }
    func stopPolling() {
        timer?.invalidate()
        timer = nil
    }
    func refresh() {
        screen = CGPreflightScreenCaptureAccess()
        accessibility = AXIsProcessTrusted()
    }
    /// Accessibility, Screen Recording and Microphone are all allowed (no prompt).
    static var allGranted: Bool {
        AXIsProcessTrusted() && CGPreflightScreenCaptureAccess()
            && AVCaptureDevice.authorizationStatus(for: .audio) == .authorized
    }
    static func open(_ pane: String) {
        // macOS lists an app under a privacy setting only after the app has asked for it.
        switch pane {
        case "Privacy_Microphone":
            if AVCaptureDevice.authorizationStatus(for: .audio) == .notDetermined {
                AVCaptureDevice.requestAccess(for: .audio) { _ in }
                return
            }
        case "Privacy_ScreenCapture":
            if !CGPreflightScreenCaptureAccess() { _ = CGRequestScreenCaptureAccess() }
        case "Privacy_Accessibility":
            if !AXIsProcessTrusted() {
                _ = AXIsProcessTrustedWithOptions(["AXTrustedCheckOptionPrompt": true] as CFDictionary)
            }
        default: break
        }
        if let u = URL(string: "x-apple.systempreferences:com.apple.preference.security?\(pane)") { NSWorkspace.shared.open(u) }
    }
}

extension String {
    /// "Press ⌃⌘" -> "press ⌃⌘".
    var lowercasedFirst: String { prefix(1).lowercased() + dropFirst() }
}
