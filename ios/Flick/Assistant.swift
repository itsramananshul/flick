import AgentLoop
import StardiveProtocol
import SwiftUI

enum Request: Equatable {
    case stop, time, date, unsupported
    case maps(String), mac(String), phone(String)

    init(_ transcript: String, paired: Bool) {
        let raw = transcript.trimmingCharacters(in: .whitespacesAndNewlines)
        let clean = raw.lowercased().trimmingCharacters(in: .punctuationCharacters)
        let phrase = clean.split { $0.isWhitespace || $0.isPunctuation }.joined(separator: " ")
        if ["stop", "stop flick", "flick stop", "please stop", "stop please", "cancel"].contains(phrase) {
            self = .stop
            return
        }
        let prefix = "on my phone "
        let words = clean.replacingOccurrences(of: "on my phone, ", with: prefix)
        let phone = words.hasPrefix(prefix)
        guard !phrase.isEmpty, phrase != "on my phone" else { self = .unsupported; return }
        let local = phone ? String(words.dropFirst(prefix.count)) : words
        if paired && !phone {
            self = .mac(raw)
        } else if ["what time is it", "tell me the time", "time"].contains(local) {
            self = .time
        } else if ["what day is it", "what's the date", "what’s the date", "date"].contains(local) {
            self = .date
        } else if local == "open maps" {
            self = .maps("")
        } else if local.hasPrefix("find "), local.hasSuffix(" in maps"), local.count > 13 {
            self = .maps(String(local.dropFirst(5).dropLast(8)))
        } else {
            self = .phone(phone ? String(raw.dropFirst(prefix.count)).trimmingCharacters(in: .whitespaces) : raw)
        }
    }
}

@MainActor
final class Assistant: ObservableObject {
    static let shared = Assistant()
    @Published private(set) var running = false
    @Published private(set) var ready = false
    @Published private(set) var working = false
    @Published private(set) var caption = ""
    @Published private(set) var setupNote = ""

    func refreshSetup() {
        setupNote = targetMac ? (paired ? "" : "Computer not paired") : Phone.setup(base: base, model: model)
    }
    @Published private(set) var paired: Bool
    @Published var settings = false
    @AppStorage("speak") var spokenReplies = true

    @AppStorage("targetMac") var targetMac = false
    @AppStorage("access") var access = Access.auto
    @AppStorage("base") var base = Proxy.base
    @AppStorage("model") var model = Proxy.model
    @Published private(set) var seconds: Int?
    private let island = Island()
    private let makeLoop: (String, String, Access) -> AgentLoop?
    private var loop: AgentLoop?
    private var statusTask: Task<Void, Never>?
    private var input: Task<Void, Never>?
    private var heard = ""
    private var speaking = false
    /// The speech being heard has interrupted the running task (see `voice.preview`).
    private var interrupted = false

    private let voice: VoiceSession
    private var remote: Remote?
    private var startup: Task<Void, Never>?
    private var work: Task<Void, Never>?
    private var current: UUID?
    private var stopping: Task<Bool, Never>?
    let link = LinkNode()
    /// A computer's QR code opened Flick: Settings → Link fills it in.
    @Published var pairLink: LinkCodes.PairLink?
    /// The default device's name, when it isn't this iPhone (shown on Home).
    @Published private(set) var linkTarget: String?
    private var linkWatch: NSObjectProtocol?
    private var linkPeers: [String] = []
    private var linkTurn = false
    private var linkAsking = false

    init(remote: Remote? = Pairing.load().map(Mac.init), voice: VoiceSession? = nil,
         makeLoop: @escaping (String, String, Access) -> AgentLoop? = Phone.loop) {
        self.makeLoop = makeLoop
        let voice = voice ?? Voice()
        self.voice = voice
        self.remote = remote
        paired = remote != nil
        if let saved = Proxy.savedBase(edited: UserDefaults.standard.string(forKey: "base"),
                                       key: Vault.proxy.read(Proxy.self)) { base = saved }
        let migrated = Proxy.migratedModel(model, base: base)
        if model != migrated { model = migrated }
        voice.preview = { [weak self] words in
            guard let self, running else { return }
            self.voice.hush()
            // Words that may go on the task running on this iPhone ("plus 3 plus 2 plus
            // one") leave it working; only a command of its own interrupts it at once.
            let mayFold = foldsIntoTurn && !SpokenSentence.isNewInstruction(words)
            if !speaking {
                SessionLog.record("speech partial interrupt=\(phoneTurn && !mayFold)")
                speaking = true
            }
            if !interrupted && mayFold {
                // Still cancels a countdown before a risky action (AgentLoop.handle(partial:)).
                enqueue { await $0.handle(partial: words) }
            } else if !interrupted {
                interrupted = true
                cancelTurn()
                if phoneTurn {
                    phoneTurn = false
                    endLinkTurn("Interrupted on the iPhone.")
                    seconds = nil
                    enqueue { await $0.stop() }
                }
            }
            heard = words
            caption = "Heard: " + words
            island.show(words, "Listening", seconds: nil)
        }
        voice.command = { [weak self] words in self?.handle(words) }
        linkWatch = NotificationCenter.default.addObserver(forName: .linkChanged, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.linkChanged() }
        }
        linkChanged()
        link.onTask = { [weak self] text in self?.runForLink(text) ?? false }
        link.onStop = { [weak self] in self?.stopLinkTurn() }
        link.say = { [weak self] text in self?.answer(text) }
        link.show = { [weak self] text in
            guard let self else { return }
            caption = text
            island.show(heard, text, seconds: nil)
        }
        voice.failure = { [weak self] reason in self?.end(reason) }
    }

    func connect(_ pair: Pairing?) {
        end()
        remote = pair.map(Mac.init)
        paired = remote != nil
        if !paired { targetMac = false }
    }

    func start() {
        guard !running else { return }
        guard !targetMac || paired else { settings = true; return }
        settings = false
        heard = ""
        speaking = false
        interrupted = false
        refreshSetup()
        SessionLog.record("session start target=" + (targetMac ? "computer" : "phone"))
        loop = makeLoop(base, model, access)
        if let loop {
            statusTask = Task { [weak self] in
                for await status in loop.statuses.dropFirst() {
                    guard !Task.isCancelled else { return }
                    self?.apply(status)
                }
            }
        }
        caption = ""
        running = true
        link.start()
        startup = Task {
            await voice.start()
            guard !Task.isCancelled, running else { return }
            ready = true
            SessionLog.record("speech ready")
            if self === Assistant.shared { island.start() }
        }
    }

    func end(_ note: String = "") {
        guard running || current != nil else { return }
        SessionLog.record(note.isEmpty ? "session stop" : "session error " + note)
        startup?.cancel()
        island.end()
        statusTask?.cancel()
        statusTask = nil
        enqueue { await $0.stop() }
        loop = nil
        seconds = nil
        phoneTurn = false
        endLinkTurn(note.isEmpty ? "Flick stopped on the iPhone." : note)
        link.stop()
        voice.end()
        running = false
        ready = false
        caption = note
        cancelTurn()
    }

    private func cancelTurn() {
        work?.cancel()
        working = false
        guard let id = current, let remote else { return }
        current = nil
        stopping = Task {
            do {
                let update = try await remote.send("stop", id: id, text: nil)
                guard update.state == .stopped else { throw URLError(.badServerResponse) }
                return true
            } catch {
                SessionLog.record("computer stop error " + SessionLog.issue(error))
                caption = "Stop unconfirmed. Check your Mac."
                return false
            }
        }
    }

    private var phoneTurn = false

    // Preserve microphone event order across the hop to the loop actor.
    private func enqueue(_ command: @escaping (AgentLoop) async -> Void) {
        guard let loop else { return }
        let previous = input
        input = Task {
            await previous?.value
            await command(loop)
        }
    }

    func cancelAction() async {
        await loop?.cancelPendingConfirmation()
    }

    private func apply(_ status: AgentStatus) {
        guard running, phoneTurn else { return }
        if linkTurn { reportLink(status) }
        seconds = status.countdown.map(Int.init)
        working = [.thinking, .acting, .confirming].contains(status.phase)
        // The task is over even while the user speaks: what they say next starts a new one.
        if status.phase == .listening { phoneTurn = false }
        guard !speaking else { return }
        var line = status.label
        switch status.phase {
        case .confirming: line = status.detail
        case .done:
            SessionLog.record("turn " + status.label)
            if status.label == "Done", !status.detail.isEmpty { line = status.detail }
            if status.label == "Done" { answer(line) }
        case .error:
            line = status.label == "Step Limit" ? "Reached the step limit" : status.detail
            SessionLog.record("turn error " + line)
            answer(line)
            return
        case .listening:
            island.show(heard, "Listening", seconds: nil)
            return
        default: break
        }
        caption = line
        island.show(heard, line, seconds: seconds)
    }

    /// A phone task of the user's own is running here, so more words can join it.
    private var foldsIntoTurn: Bool { phoneTurn && !linkTurn && current == nil }

    func handle(_ text: String) {
        guard running else { return }
        speaking = false
        interrupted = false
        heard = text
        if link.answerVoice(text) { return }
        if Request(text, paired: false) == .stop {
            SessionLog.record("command target=local heard=" + SessionLog.transcript(text))
            link.userStopped()
            end()
            return
        }
        if foldsIntoTurn, Request(text, paired: false) == .phone(text), !link.namesDevice(text),
           !SpokenSentence.isNewInstruction(text) {
            // Said after the task started: the rest of the sentence, or an addition. The loop
            // takes it as a correction, keeping the instruction before it and the steps done.
            guard !SpokenSentence.isFragment(text) else { return }
            SessionLog.record("command target=phone fold heard=" + SessionLog.transcript(text))
            working = true
            enqueue { await $0.handle(utterance: text) }
            return
        }
        cancelTurn()
        if phoneTurn {
            phoneTurn = false
            seconds = nil
            endLinkTurn("Interrupted on the iPhone.")
            enqueue { await $0.stop() }
        }
        guard let routed = link.route(text) else {
            SessionLog.record("command target=link heard=" + SessionLog.transcript(text))
            return
        }
        // "On my iPhone, …" names this phone: it never goes on to the Mac bridge.
        let request = Request(routed, paired: targetMac && paired && routed == text)
        let target: String
        switch request {
        case .phone: target = "phone"
        case .mac: target = "computer"
        default: target = "local"
        }
        SessionLog.record("command target=\(target) heard=" + SessionLog.transcript(text))
        if request == .stop { end(); return }
        switch request {
        case .time: answer(Date.now.formatted(date: .omitted, time: .shortened))
        case .date: answer(Date.now.formatted(date: .complete, time: .omitted))
        case .unsupported: answer("Try asking for the time.")
        case .phone(let task):
            guard loop != nil else {
                SessionLog.record("turn error Phone control not paired")
                return answer("Phone control not paired. Open Settings.")
            }
            working = true
            phoneTurn = true
            enqueue { await $0.handle(utterance: task) }
        case .maps(let query):
            caption = "Opening Maps"
            island.show(text, caption, seconds: nil)
            var link = URLComponents(string: "https://maps.apple.com/")
            link?.queryItems = [URLQueryItem(name: "q", value: query)]
            if let url = link?.url { UIApplication.shared.open(url) }
        case .mac(let task):
            guard let remote else { return }
            island.show(task, "Working on Mac", seconds: nil)
            caption = task
            working = true
            work = Task {
                if let stopping {
                    let confirmed = await stopping.value
                    guard !Task.isCancelled else { return }
                    self.stopping = nil
                    guard confirmed else {
                        working = false
                        return answer("Check your Mac before trying again.")
                    }
                }
                let id = UUID()
                current = id
                do {
                    var update = try await remote.send("run", id: id, text: task)
                    while update.state == .active {
                        try await Task.sleep(for: .milliseconds(600))
                        update = try await remote.send("status", id: id, text: nil)
                    }
                    guard !Task.isCancelled else { return }
                    current = nil
                    working = false
                    answer(update.reply)
                } catch {
                    guard !Task.isCancelled else { return }
                    cancelTurn()
                    SessionLog.record("computer error " + SessionLog.issue(error))
                    answer("Check Flick and the bridge on your Mac.")
                }
            }
        case .stop: break
        }
    }

    // MARK: Flick Link

    /// A task another device sent here: runs as a phone turn, never routed again.
    private func runForLink(_ text: String) -> Bool {
        guard running, loop != nil, !phoneTurn, current == nil else { return false }
        heard = text
        linkTurn = true
        linkAsking = false
        working = true
        phoneTurn = true
        enqueue { await $0.handle(utterance: text) }
        return true
    }

    private func linkChanged() {
        let desktops = LinkStore.desktops
        linkTarget = LinkStore.defaultTarget.flatMap { id in desktops.first { $0.id == id }?.name }
        let peers = desktops.map(\.id)
        guard peers != linkPeers else { return }
        linkPeers = peers
        if running, !linkTurn { link.start() }  // a pairing changed: poll the computers paired now
    }

    func openLink(_ url: URL) {
        guard let pair = LinkCodes.parse(url) else { return }
        end()
        pairLink = pair
        settings = true
    }

    private func stopLinkTurn() {
        guard linkTurn else { return }
        linkTurn = false
        linkAsking = false
        if phoneTurn {
            phoneTurn = false
            seconds = nil
            working = false
            enqueue { await $0.stop() }
        }
        caption = "Stopped from another device."
        island.show(heard, caption, seconds: nil)
    }

    private func endLinkTurn(_ reason: String) {
        guard linkTurn else { return }
        linkTurn = false
        linkAsking = false
        link.ended(reason)
    }

    private func reportLink(_ status: AgentStatus) {
        if status.phase == .confirming {
            if !linkAsking {
                linkAsking = true
                link.confirming(status.detail) { [weak self] in
                    Task { await self?.cancelAction() }
                }
            }
            return
        }
        if linkAsking {
            linkAsking = false
            link.confirmed()
        }
        switch status.phase {
        case .done:
            linkTurn = false
            if status.label == "Done" {
                link.finished(status.detail.isEmpty ? "Done" : status.detail)
            } else {
                link.ended(status.label)
            }
        case .error:
            linkTurn = false
            link.ended(status.label == "Step Limit" ? "Reached the step limit" : status.detail)
        case .listening:
            endLinkTurn("Stopped.")
        default:
            link.progress(status.label)
        }
    }

    private func answer(_ text: String) {
        caption = text
        island.show(heard, text, seconds: nil)
        if spokenReplies && ready { voice.speak(text) }
    }
}
