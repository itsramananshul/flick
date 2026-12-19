import Foundation

/// Client <-> brain wire contract (protocol v1).
public enum EventType {
    // client -> brain
    public static let sessionCreate = "session.create"
    public static let inputTextAppend = "input.text.append"
    public static let inputAudioEnd = "input.audio.end"
    public static let commandResults = "computer.command.results"
    public static let inputNack = "computer.input.nack"
    public static let taskActivate = "task.activate"
    public static let taskDismiss = "task.dismiss"
    public static let taskFinish = "task.finish"
    public static let confirmReply = "confirm.reply"
    public static let clientState = "client.state"
    public static let mediaFrameMeta = "media.frame.meta"
    public static let liveStart = "live.start"
    public static let liveStop = "live.stop"
    public static let axResult = "ax.result"
    public static let axElements = "ax.elements"
    public static let openItems = "open.items"
    public static let contextResult = "context.result"
    public static let menusResult = "menus.result"
    public static let videoResult = "video.result"
    /// The user's local memory as short planner context ("" = none).
    public static let memorySet = "memory.set"
    public static let routinesSet = "routines.set"
    /// Type an answer into the focused field (safety gate and mode apply).
    public static let answerInsert = "answer.insert"
    /// The user cleared, dismissed or paused drawings, or one moved (`x-draw` in the protocol).
    public static let drawEvent = "draw.event"
    // brain -> client
    public static let liveState = "live.state"
    public static let liveTranscript = "live.transcript"
    public static let liveActivity = "live.activity"
    public static let axQuery = "ax.query"
    public static let contextQuery = "context.query"
    public static let menusQuery = "menus.query"
    public static let videoQuery = "video.query"
    public static let sessionCreated = "session.created"
    public static let labelUpdated = "computer.label.updated"
    public static let commands = "computer.commands"
    public static let safetyStarted = "computer.safety.started"
    public static let safetyFinished = "computer.safety.finished"
    public static let confirmRequest = "confirm.request"
    public static let inkDraw = "ink.draw"
    public static let say = "say"
    public static let taskUpdated = "task.updated"
    public static let clockReport = "clock.report"
    public static let error = "error"
}

/// `{"type", "id", "session", "ts", "data"}`.
public struct Envelope: Codable, Equatable, Sendable {
    public var type: String
    public var id: String
    public var session: String?
    public var ts: Double
    public var data: JSONValue

    public init(type: String, id: String = Envelope.newID(), session: String? = nil, ts: Double, data: JSONValue = [:]) {
        self.type = type
        self.id = id
        self.session = session
        self.ts = ts
        self.data = data
    }

    public static func newID() -> String {
        "evt_" + UUID().uuidString.replacingOccurrences(of: "-", with: "").prefix(20).lowercased()
    }

    public func encoded() throws -> String {
        let enc = JSONEncoder()
        enc.outputFormatting = [.sortedKeys, .withoutEscapingSlashes]
        return String(decoding: try enc.encode(self), as: UTF8.self)
    }

    public static func decode(_ text: String) throws -> Envelope {
        try JSONDecoder().decode(Envelope.self, from: Data(text.utf8))
    }

    /// Decode `data` into a typed payload.
    public func payload<T: Decodable>(_ type: T.Type) throws -> T { try data.decode(type) }
}

// MARK: - Typed payloads (client -> brain)

public struct DisplayInfo: Codable, Equatable, Sendable {
    public var id: UInt32
    public var width_pt: Double
    public var height_pt: Double
    public var scale: Double
    public var origin: [Double]  // [x, y] in Quartz global points (top-left origin)

    public init(id: UInt32, widthPt: Double, heightPt: Double, scale: Double, originX: Double, originY: Double) {
        self.id = id
        self.width_pt = widthPt
        self.height_pt = heightPt
        self.scale = scale
        self.origin = [originX, originY]
    }
}

public enum InputMode: String, Codable, CaseIterable, Sendable {
    case dryRun = "dry-run"
    case drive
    /// Explain, point and draw; never act. The executor refuses every acting
    /// command in this mode (Command.isGuideSafe) and posts no OS event.
    case guide
}

public struct SessionCreate: Codable, Equatable, Sendable {
    public var client: String
    public var displays: [DisplayInfo]
    public var modes: [String]
    public var mode: String
    public var input_backend: String
    public var target_app: String?
    /// "screen" (whole display) or "app" (Private mode: only target_app's windows).
    public var capture: String?
    /// false: the user turned confirmations off; the brain never asks.
    public var confirmations: Bool?
    /// Optional features this client implements: "ax.query", "live", "voice.out",
    /// "draw" (shapes, ink and the answer card), "draw.visible" (drawings are in the frames).
    public var capabilities: [String]?

    public init(client: String = Flick.clientName, displays: [DisplayInfo], mode: InputMode, inputBackend: String, targetApp: String? = nil,
                capture: CaptureMode = .defaultMode, confirmations: Bool = true,
                capabilities: [String]? = Flick.capabilities) {
        self.client = client
        self.displays = displays
        self.modes = mode == .dryRun ? ["dry-run"] : ["dry-run", mode.rawValue]
        self.mode = mode.rawValue
        self.input_backend = inputBackend
        self.target_app = targetApp
        self.capture = capture.rawValue
        self.confirmations = confirmations ? nil : false
        self.capabilities = capabilities
    }
}

// MARK: - Live mode (README: Live mode)

/// Live backends the app may start. Untested ones (the Qwen Omni stub) and
/// the offline fake stay reachable from `flick-client` for development only.
public enum LiveProviders {
    public static let appDefault = "gemini-live:gemini-4-live"
    public static let appVendors: Set<String> = ["gemini-live", "gemini", "openai-realtime", "realtime", "openai"]

    /// `spec` when the app may use it, else the default.
    public static func forApp(_ spec: String?) -> String {
        guard let s = spec, let vendor = s.split(separator: ":").first.map(String.init),
              appVendors.contains(vendor.lowercased()) else { return appDefault }
        return s
    }
}

/// A speech model the brain can run on this Mac (src/flick/audio/local_speech.py).
public struct LocalSpeechModel: Equatable, Sendable, Identifiable {
    public let id: String  // the brain's --stt spec
    public let name: String
    public let size: String
    public let note: String

    public static let all: [LocalSpeechModel] = [
        .init(id: "parakeet:v3", name: "Parakeet v3", size: "670 MB",
              note: "Recommended. Accurate and quick, 25 European languages."),
        .init(id: "canary:180m-flash", name: "Canary 180M Flash", size: "580 MB",
              note: "Fastest, but misses more words. English, French, German or Spanish. Uses your Mac's language by default."),
        .init(id: "whisper:small", name: "Whisper Small", size: "250 MB",
              note: "Smallest, 99 languages. About 2 s a sentence on an Intel Mac; weak on single words."),
        .init(id: "whisper:turbo", name: "Whisper Turbo", size: "1.1 GB",
              note: "Accurate, 99 languages. Slow without a recent Mac: about 10 s a sentence on Intel. Uses up to 4 GB of memory."),
    ]

    /// The saved choice, or nil (cloud) when it names no model here.
    public static func named(_ id: String?) -> LocalSpeechModel? { all.first { $0.id == id } }

    /// `speech-model status` lines: "<spec> ready" or "<spec> missing".
    public static func status(line: String) -> (id: String, state: SpeechModelState)? {
        let parts = line.split(separator: " ").map(String.init)
        guard parts.count == 2, named(parts[0]) != nil, let s = SpeechModelState(line: parts[1]) else { return nil }
        return (parts[0], s)
    }
}

/// One line of `flick speech-model install` output.
public enum SpeechModelState: Equatable, Sendable {
    case checking, unavailable, missing, ready
    case downloading(Double)
    case failed(String)

    public init?(line: String) {
        let parts = line.split(separator: " ", maxSplits: 1).map(String.init)
        switch parts.first {
        case "unavailable": self = .unavailable
        case "missing": self = .missing
        case "ready": self = .ready
        case "progress":
            guard parts.count == 2, let p = Double(parts[1]) else { return nil }
            self = .downloading(min(1, max(0, p)))
        case "error": self = .failed(parts.count == 2 ? parts[1] : "The speech model could not be installed.")
        default: return nil
        }
    }

    /// Why `flick speech-model remove` failed, or nil when it removed the
    /// model (exit status 0). The tool prints `error <reason>` and exits 1
    /// when files stay behind; without such a line the reason is a general one.
    public static func removalError(succeeded: Bool, output: [String]) -> String? {
        if succeeded { return nil }
        for line in output.reversed() where line.hasPrefix("error ") {
            if case .failed(let why)? = SpeechModelState(line: line), !why.isEmpty { return why }
        }
        return "The speech model could not be removed."
    }
}

public struct LiveStart: Codable, Equatable, Sendable {
    public var provider: String?
    /// Play the live model's voice. Spoken replies are opt-in: the brain sends
    /// no voice unless this is true.
    public var speak: Bool?
    public init(provider: String? = nil, speak: Bool? = nil) {
        self.provider = provider
        self.speak = speak
    }
}

public struct LiveState: Codable, Equatable, Sendable {
    public var on: Bool
    public var provider: String?
    public var fps: Double?
    public var error: String?
}

public struct LiveTranscript: Codable, Equatable, Sendable {
    public var role: String  // user | agent
    public var text: String
    public var final: Bool?
    /// One microphone mode (docs/talk.md): what the brain did with a finished
    /// utterance of the user: start, add, change, later, replace, answer,
    /// stop, ignore, wait. A value this app does not know counts as ignore.
    public var decision: String?
    /// With `ignore`: "name" when the words were a clear request that was
    /// left alone only because the computer plays sound. Said again with
    /// "Flick" in front, it starts.
    public var hint: String?

    /// The brain filtered noise, an acknowledgment, echo or playback.
    public var ignored: Bool {
        guard final == true, let d = decision else { return false }
        return !["start", "add", "change", "later", "replace", "answer", "stop", "wait"].contains(d)
    }

    /// Ignored, and the user should be told that "Flick" first does it.
    public var needsName: Bool { ignored && hint == "name" }
}

public struct LiveActivity: Codable, Equatable, Sendable {
    public var who: String  // user | agent
    public var active: Bool
    public var interrupted: Bool?
}

public struct AXQuery: Codable, Equatable, Sendable {
    public var query_id: String
    public var app: String?
    /// [x, y] in pixels of the newest frame: answer only the element a click there would press (`ax.hit`).
    public var at: [Int]?
}

/// `context.query`: what is selected and at hand, for a request that points at something ("add this picture").
public struct ContextQuery: Codable, Equatable, Sendable {
    public var query_id: String
}

/// `context.result`. Everything the client could not tell is left out.
public struct ContextResult: Codable, Equatable, Sendable {
    public var query_id: String
    public var app: String?
    public var window: String?
    /// The file the window shows, the home folder written as "~".
    public var document: String?
    public var selection: ContextSelection?
    /// Files selected in the app in front or in the file manager.
    public var files: ContextFiles?
    /// What kind of thing is on the clipboard: "picture", "files", "text" or "other". Never its contents.
    public var clipboard: String?

    public init(query_id: String) { self.query_id = query_id }
}

/// The selected text, or the names of the selected entries, of the element with keyboard focus.
public struct ContextSelection: Codable, Equatable, Sendable {
    public var role: String?
    public var text: String?
    public var items: [String]?

    public init(role: String?, text: String? = nil, items: [String]? = nil) {
        self.role = role
        self.text = text
        self.items = items
    }
}

public struct ContextFiles: Codable, Equatable, Sendable {
    public var app: String?
    public var paths: [String]

    public init(app: String?, paths: [String]) {
        self.app = app
        self.paths = paths
    }
}

/// `menus.query`: the commands in the menus of the app in front.
public struct MenusQuery: Codable, Equatable, Sendable {
    public var query_id: String

    public init(query_id: String) { self.query_id = query_id }
}

public struct MenusResult: Codable, Equatable, Sendable {
    public var query_id: String
    public var app: String?
    public var entries: [MenuEntryInfo]
    public var truncated: Bool?
    public var version: String?

    public init(query_id: String, app: String? = nil, entries: [MenuEntryInfo], truncated: Bool? = nil, version: String? = nil) {
        self.version = version
        self.query_id = query_id
        self.app = app
        self.entries = entries
        self.truncated = truncated
    }
}

/// `video.query`: pictures out of a video file this client named before in `context.result`.
public struct VideoQuery: Codable, Equatable, Sendable {
    public var query_id: String
    public var path: String
    /// Seconds; the whole video when left out.
    public var start: Double?
    public var end: Double?
    public var count: Int
    /// Longest edge of a picture in pixels.
    public var edge: Int?
    /// The moments that show the most (the start of every scene), not an even spread.
    public var distinct: Bool?
    /// The sound of start..end instead of pictures, at most `VideoTimes.maxSound` seconds.
    public var sound: Bool?

    public init(query_id: String, path: String, start: Double? = nil, end: Double? = nil, count: Int, edge: Int? = nil,
                distinct: Bool? = nil, sound: Bool? = nil) {
        self.sound = sound
        self.query_id = query_id
        self.path = path
        self.start = start
        self.end = end
        self.count = count
        self.edge = edge
        self.distinct = distinct
    }
}

public struct VideoResult: Codable, Equatable, Sendable {
    public var query_id: String
    /// not_the_users_file, not_a_video or cannot_read.
    public var error: String?
    public var duration: Double?
    public var fps: Double?
    public var frames: [VideoFrame]
    /// PCM16 mono at 16 kHz, base64; "" for a video without sound.
    public var sound: String?

    public init(query_id: String, error: String? = nil) {
        self.query_id = query_id
        self.error = error
        self.frames = []
    }
}

public struct VideoFrame: Codable, Equatable, Sendable {
    /// Seconds from the start of the video.
    public var t: Double
    public var jpeg: String

    public init(t: Double, jpeg: String) {
        self.t = t
        self.jpeg = jpeg
    }
}

/// One menu entry that does something; run with `menu "File > Export…"`.
public struct MenuEntryInfo: Codable, Equatable, Sendable {
    public var path: [String]
    /// false when the app does not offer it now (omitted otherwise).
    public var enabled: Bool?
    public var checked: Bool?
    public var key: String?
    /// true for the user's own things in a menu: a window, a page visited, a recent file (omitted for a command).
    public var data: Bool?
}

/// One actionable element, frame in screenshot pixels of the latest frame.
public struct AXElementInfo: Codable, Equatable, Sendable {
    public var role: String
    public var title: String?
    public var label: String?
    public var placeholder: String?
    public var id: String?
    public var value: String?
    public var x: Int
    public var y: Int
    public var w: Int
    public var h: Int
    /// Element-table id (`ax.elements` only).
    public var n: Int?
    /// false when the element is disabled (`ax.elements` only; omitted when enabled).
    public var enabled: Bool?
    /// AX help text (tooltip): the name of many icon buttons.
    public var help: String?
    /// For an element with no name: its nearest named ancestor (not a window).
    public var ancestor: String?
    /// The title and text of the sheet, dialog or alert it sits in.
    public var dialog: String?
    /// true for a button of the system's own prompt (open a downloaded app, allow access), which belongs to
    /// no app (`ax.query` with `at`, and the element table; omitted otherwise). The brain asks before it is pressed, or in Full
    /// access names it to the user.
    public var system: Bool?
    /// true when that prompt is answered with a password, a fingerprint or a passkey: only the user does.
    public var secret: Bool?
    /// The open menu, popover, sheet or dialog it sits in (`ElementContext.layer`), on top of the app;
    /// in a whole-screen table also `menubar` and `dock` (`ElementLayer`).
    public var layer: String?
    /// true when it has keyboard focus (omitted otherwise).
    public var focused: Bool?
    /// true when it is the selected row, tab or option (omitted otherwise).
    public var selected: Bool?
    public init(role: String, title: String? = nil, label: String? = nil, placeholder: String? = nil, id: String? = nil, value: String? = nil,
                x: Int, y: Int, w: Int, h: Int, n: Int? = nil, enabled: Bool? = nil,
                help: String? = nil, ancestor: String? = nil, dialog: String? = nil, layer: String? = nil,
                focused: Bool? = nil, selected: Bool? = nil) {
        self.n = n
        self.layer = layer
        self.focused = focused
        self.selected = selected
        self.enabled = enabled
        self.help = help
        self.ancestor = ancestor
        self.dialog = dialog
        self.role = role
        self.title = title
        self.label = label
        self.placeholder = placeholder
        self.id = id
        self.value = value
        self.x = x
        self.y = y
        self.w = w
        self.h = h
    }
}

public struct AXResult: Codable, Equatable, Sendable {
    public var query_id: String
    public var app: String?
    public var elements: [AXElementInfo]
    /// The app's window rectangles [x, y, w, h] in frame pixels.
    public var windows: [[Int]]?
    /// [width, height] of the frame these pixel coordinates belong to.
    public var frame: [Int]?
    public init(queryID: String, app: String?, elements: [AXElementInfo], windows: [[Int]]? = nil, frame: [Int]? = nil) {
        query_id = queryID
        self.app = app
        self.elements = elements
        self.windows = windows
        self.frame = frame
    }
}

/// `ax.elements`: the target app's numbered element table, pushed after the
/// frame it was read for. `unchanged: true` (no `elements`) says table
/// `table` still holds for frame `frame_seq`.
public struct AXElements: Codable, Equatable, Sendable {
    public var table: String
    public var frame_seq: UInt32
    public var frame: [Int]  // [w, h] of the frame the rects are in
    public var elements: [AXElementInfo]?
    public var truncated: Bool?
    public var unchanged: Bool?
    public init(table: String, frameSeq: UInt32, frame: [Int], elements: [AXElementInfo]?, truncated: Bool? = nil, unchanged: Bool? = nil) {
        self.table = table
        frame_seq = frameSeq
        self.frame = frame
        self.elements = elements
        self.truncated = truncated
        self.unchanged = unchanged
    }
}

public struct CommandResult: Codable, Equatable, Sendable {
    public var cmd_id: String
    public var ok: Bool
    public var at: Double
    public var error: String?
    public var observed: JSONValue?

    public init(cmdID: String, ok: Bool, at: Double, error: String? = nil, observed: JSONValue? = nil) {
        self.cmd_id = cmdID
        self.ok = ok
        self.at = at
        self.error = error
        self.observed = observed
    }
}

public struct CommandResults: Codable, Equatable, Sendable {
    public var results: [CommandResult]
    public init(results: [CommandResult]) { self.results = results }
}

public enum NackScope: String, Codable, Sendable {
    case userInput = "user-input"
    case escape
    case permission
}

public struct InputNack: Codable, Equatable, Sendable {
    public var scope: NackScope
    public var cmd_ids: [String]
    public var released: [String]
    public init(scope: NackScope, cmdIDs: [String], released: [String]) {
        self.scope = scope
        self.cmd_ids = cmdIDs
        self.released = released
    }
}

/// A typed request. `replay: true` (History's "Replay in Dry-run") starts it
/// as a model task (origin "model"): a replayed title may be model text, so
/// it never becomes a remembered task or preference. Absent = typed by the user.
public struct InputTextAppend: Codable, Equatable, Sendable {
    public var text: String
    public var replay: Bool?
    public var routine_only: Bool? = nil
    public init(text: String, replay: Bool? = nil) {
        self.text = text
        self.replay = replay
    }
}

/// The user (or the client) changed the model's drawings: cleared, dismissed,
/// moved with a window, paused or resumed. One feedback line for the planner.
public struct DrawEvent: Codable, Equatable, Sendable {
    public enum Kind: String, Codable, Sendable { case cleared, dismissed, moved, paused, resumed }
    public var kind: String
    public var ids: [String]?
    public var by: String?
    public init(kind: Kind, ids: [String] = [], byUser: Bool = true) {
        self.kind = kind.rawValue
        self.ids = ids.isEmpty ? nil : Array(ids.prefix(32))
        self.by = byUser ? "user" : "client"
    }
}

public struct ConfirmReply: Codable, Equatable, Sendable {
    public var confirm_id: String
    public var approved: Bool
    public init(confirmID: String, approved: Bool) {
        self.confirm_id = confirmID
        self.approved = approved
    }
}

public struct ClientState: Codable, Equatable, Sendable {
    public struct Point: Codable, Equatable, Sendable {
        public var x: Double
        public var y: Double
        public init(x: Double, y: Double) { self.x = x; self.y = y }
    }
    /// The element with keyboard focus in the target app (the frontmost app
    /// without a target): what Space or Return would press. `context` is the
    /// title and text of the dialog around it. Never a field's value.
    public struct Focus: Codable, Equatable, Sendable {
        public var role: String
        public var title: String
        public var context: String?
        /// cmd_id of the last command the client had run when it read this focus.
        public var after_cmd: String?
    }
    public var held: [String]
    public var frontmost_app: String?
    /// The bundle id of the app `frontmost_app` names, under the same rule.
    public var frontmost_bundle: String? = nil
    /// Keys go to a web browser, by what the system knows (an app registered
    /// for web addresses and pages), under the same rule. nil: unknown.
    public var front_is_browser: Bool? = nil
    /// Another app is playing sound through this Mac, or was in the last few
    /// seconds (`SoundWatch`): the microphone hears that too. nil: unknown.
    public var sound_playing: Bool? = nil
    public var pointer: Point
    public var ax_focus: Focus?
    /// While the app holds every frame (a password field it cannot hide,
    /// or no Accessibility access): the reason, and since when (session clock).
    public var frames_held: String? = nil
    public var frames_held_since: Double? = nil
    /// [x, y, w, h] global points: the front app's front window cut to the
    /// visible screen, under the same rule as `frontmost_app`. nil: unknown.
    public var front_window: [Double]? = nil
    public init(held: [String], frontmostApp: String?, pointerX: Double, pointerY: Double, axFocus: (role: String, title: String)? = nil,
                focusContext: String? = nil, focusAfterCmd: String? = nil) {
        self.held = held
        self.frontmost_app = frontmostApp
        self.pointer = Point(x: pointerX, y: pointerY)
        let context = focusContext.flatMap { $0.trimmingCharacters(in: .whitespaces).isEmpty ? nil : $0 }
        self.ax_focus = axFocus.map { Focus(role: $0.role, title: $0.title, context: context, after_cmd: focusAfterCmd) }
    }
}

public struct FrameMeta: Codable, Equatable, Sendable {
    public var seq: UInt32
    public var width: Int
    public var height: Int
    public var display: UInt32
    public var scale: Double
    public var changed_rect: [Int]?  // [x, y, w, h] in frame pixels; [] = unchanged (heartbeat)
    /// Screen area the frame shows, `[x, y, w, h]` in global points, when it is
    /// a crop (the target app's windows) rather than the whole display.
    public var region: [Double]?
    /// Target-app capture: the number of the app's windows in the frame. A
    /// change (a dialog or sheet opened) always matters, however small.
    public var windows: Int?
    /// When the pixels were captured (session clock, never after the frame's
    /// ts). The brain counts a frame captured after a command's `at` as
    /// showing it, even when the frame arrives before the acknowledgement.
    public var captured: Double?
    public init(seq: UInt32, width: Int, height: Int, display: UInt32, scale: Double, changedRect: [Int]?, region: [Double]? = nil,
                windows: Int? = nil, captured: Double? = nil) {
        self.seq = seq
        self.width = width
        self.height = height
        self.display = display
        self.scale = scale
        self.changed_rect = changedRect
        self.region = region
        self.windows = windows
        self.captured = captured
    }
}

// MARK: - Typed payloads (brain -> client)

public struct SessionCreated: Codable, Equatable, Sendable {
    public var open_items: Bool? = nil
    public var routines: Bool? = nil
    public var session: String
    public var brain: String?
    public var provider: String?
    public var decider: String?
    /// The brain's speech-to-text runs on this Mac (whisper-local). Absent from older brains.
    public var voice_local: Bool?
    /// The brain's half of the owner proof (BrainLaunch.ownerProof), only
    /// to the app that started it. Absent from any other brain.
    public var owner_proof: String? = nil
}

public enum AgentLabel: String, Codable, CaseIterable, Sendable {
    case listening = "Listening"
    case thinking = "Thinking"
    case working = "Working"
    case paused = "Paused"
    case waiting = "Waiting for you"
    case idle = "Idle"
}

public struct LabelUpdated: Codable, Equatable, Sendable {
    public var label: String
    public var detail: String?
    /// The model that plans, when the brain chose or learned it itself.
    public var model: String?
    public init(label: String, detail: String? = nil, model: String? = nil) {
        self.label = label
        self.detail = detail
        self.model = model
    }
    public var known: AgentLabel { AgentLabel(rawValue: label) ?? .working }
}

public struct WireCommand: Codable, Equatable, Sendable {
    public var revision: JSONValue? = nil
    public struct Target: Codable, Equatable, Sendable {
        public var x: Double
        public var y: Double
        public var display: UInt32?
    }
    /// Element commands: the table the id was taken from.
    public struct ElementRef: Codable, Equatable, Sendable {
        public var table: String
        public var n: Int
        public init(table: String, n: Int) {
            self.table = table
            self.n = n
        }
    }
    /// `copy X Y W H`: the picture the brain cut from the frame, as a base64 PNG.
    public struct Picture: Codable, Equatable, Sendable {
        public var png: String
        public var width: Int?
        public var height: Int?
        public init(png: String, width: Int? = nil, height: Int? = nil) {
            self.png = png
            self.width = width
            self.height = height
        }
    }
    public var cmd_id: String
    public var line: String
    public var target: Target?
    public var mode: String?
    public var image: Picture?
    /// Newest frame seq the model had seen when it wrote this line.
    public var frame_seq: UInt32?
    public var element: ElementRef?
    /// The line took the brain's fast safety path: act through AX only, and
    /// refuse with `ax_focus_failed` rather than click or type at the
    /// element's centre when AX focus fails.
    public var ax_only: Bool?
    public init(cmdID: String, line: String, frameSeq: UInt32? = nil, mode: String? = nil, element: ElementRef? = nil,
                axOnly: Bool? = nil) {
        self.cmd_id = cmdID
        self.line = line
        self.frame_seq = frameSeq
        self.mode = mode
        self.element = element
        self.ax_only = axOnly
    }
}

public struct CommandsEvent: Codable, Equatable, Sendable {
    public var cmds: [WireCommand]
    public var turn: String?
    public var frame_seq: UInt32?
    public init(cmds: [WireCommand], turn: String? = nil, frameSeq: UInt32? = nil) {
        self.cmds = cmds
        self.turn = turn
        self.frame_seq = frameSeq
    }
}

public struct SafetyEvent: Codable, Equatable, Sendable {
    public var cmd_id: String
    public var risk: Double?
    public var outcome: String?
    public var reason: String?
    /// `computer.safety.started` for a line that acts at a point: where, in
    /// pixels of frame `frame_seq`. Feedback only (the overlay flies there).
    public var target: WireCommand.Target?
    public var frame_seq: UInt32?
    /// A second `computer.safety.finished` for a line that showed a target
    /// but was not sent after all (stale target, repeat guard, declined).
    public var withdrawn: Bool?
}

public struct ConfirmRequest: Codable, Equatable, Sendable {
    public var confirm_id: String
    public var cmd_id: String?
    public var summary: String
    public var countdown_s: Double
    public init(confirmID: String, cmdID: String?, summary: String, countdown: Double) {
        self.confirm_id = confirmID
        self.cmd_id = cmdID
        self.summary = summary
        self.countdown_s = countdown
    }
}

public struct InkDraw: Codable, Equatable, Sendable {
    public var shape: String  // circle | rect | arrow | line | text | clear
    public var params: JSONValue
    public var color: String?
    public var ttl_ms: Int?
    public init(shape: String, params: JSONValue, color: String? = nil, ttlMs: Int? = nil) {
        self.shape = shape
        self.params = params
        self.color = color
        self.ttl_ms = ttlMs
    }
}

public struct SayEvent: Codable, Equatable, Sendable {
    public var text: String
    /// What a task is starting ("Opening Calculator"), said before the
    /// model's first line: not the task's result, so it is not shown once
    /// that task is over.
    public var ack: Bool?
}

public struct RoutineStep: Codable, Equatable, Sendable {
    public var action: String
    public var role: String?
    public var label: String?
    public var word: Int?
}

public struct RoutinePlan: Codable, Equatable, Sendable {
    public var request: String
    public var target: String
    public var steps: [RoutineStep]
}

public struct NamedRoutine: Codable, Equatable, Sendable {
    public var name: String
    public var plan: RoutinePlan

    public init(name: String, plan: RoutinePlan) {
        self.name = name
        self.plan = plan
    }
}

public struct TaskUpdated: Codable, Equatable, Sendable {
    public var routine: RoutinePlan? = nil
    public var task_id: String
    public var state: String
    public var title: String
    public var notes: [String]?
    /// "user" when the user started it (typed, spoken, re-activated); "model"
    /// for a task the model added. Memory keeps only "user" tasks.
    public var origin: String?
    public init(taskID: String, state: String, title: String, notes: [String]? = nil, origin: String? = nil) {
        self.task_id = taskID
        self.state = state
        self.title = title
        self.notes = notes
        self.origin = origin
    }

    public var startedByUser: Bool { origin == "user" }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        // Task ids may arrive as numbers (the Python task store uses ints).
        if let s = try? c.decode(String.self, forKey: .task_id) {
            task_id = s
        } else {
            task_id = String(try c.decode(Int.self, forKey: .task_id))
        }
        state = try c.decode(String.self, forKey: .state)
        title = (try? c.decode(String.self, forKey: .title)) ?? ""
        if let list = try? c.decode([String].self, forKey: .notes) {
            notes = list
        } else if let one = try? c.decode(String.self, forKey: .notes) {
            notes = [one]
        } else {
            notes = nil
        }
        origin = try? c.decode(String.self, forKey: .origin)
        routine = try? c.decode(RoutinePlan.self, forKey: .routine)
    }
}

public struct ClockReport: Codable, Equatable, Sendable {
    public var cmd_id: String
    public var obs: Double?
    public var net: Double?
    public var inf: Double?
    public var line: Double?
    public var disp: Double?
    public var app: Double?
    public var fb: Double?
}

public struct ErrorEvent: Codable, Equatable, Sendable {
    public var code: String
    public var message: String

    public init(code: String, message: String) {
        self.code = code
        self.message = message
    }
}

public enum Flick {
    /// The app's version (bundle.sh stamps the repository's VERSION into
    /// Info.plist); the fallback is for tests and the headless client.
    public static let version: String = {
        guard Bundle.main.bundleIdentifier == "dev.flick.desktop",
              let v = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String else { return "0.3.4" }
        return v
    }()
    public static let clientName = "Flick.app/0.2"
    /// Value put in kCGEventSourceUserData on every event Flick posts, so the
    /// listen-only tap can tell agent input from user input. Same as the Python core.
    public static let eventTag: Int64 = 0x05C7_D1FE
    public static let defaultBrainURL = "ws://127.0.0.1:8765/v1/session"
    public static let capabilities = ["ax.query", "ax.elements", "ax.hit", "context", "menus", "set", "media", "video", "live", "voice.out", "talk.transcript", "talk.continuous", "talk.hint"]
    /// Instant commands that need no model or key (src/flick/instant.py).
    public static let instantExamples = ["scroll down", "next tab", "zoom in", "open Safari", "again"]
}
