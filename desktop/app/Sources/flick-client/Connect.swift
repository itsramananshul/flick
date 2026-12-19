import AppKit
import AVFoundation
import FlickClient
import FlickCore

/// `flick-client connect`: the full client stack without the menu-bar UI.
enum Connect {
    static var session: ClientSession?
    static var overlay: OverlayController?

    static func run(_ args: Args) {
        let app = NSApplication.shared
        app.setActivationPolicy(.accessory)
        var cfg = SessionConfig()
        if let b = args.options["brain"] {
            let s = b.contains("/v1/") ? b : b.trimmingCharacters(in: CharacterSet(charactersIn: "/")) + "/v1/session"
            guard let u = URL(string: s) else { fail("bad --brain URL") }
            cfg.brainURL = u
        }
        cfg.mode = args.mode(default: .drive)
        cfg.targetApp = args.app
        guard let capture = CaptureMode.resolve(args.options["capture"], targetApp: args.app) else {
            fail("unknown capture '\(args.options["capture"] ?? "")' (screen|app)")
        }
        if capture == .app && args.app == nil { fail("--capture app needs --target-app NAME") }
        cfg.captureMode = capture
        if let c = args.options["confirmations"] { cfg.confirmations = (c != "off") }
        cfg.capture.maxFPS = Double(args.options["fps"] ?? "4") ?? 4
        cfg.capture.cropToTarget = !args.flags.contains("full-display")
        cfg.captureEnabled = !args.flags.contains("no-capture")
        if let c = args.options["confirm"] { cfg.autoConfirm = (c == "yes") }
        cfg.flyToTargets = args.flags.contains("overlay")
        // --screen-elements off: a whole-screen session sends no element table (screenshot only), to compare.
        if let e = args.options["screen-elements"] { cfg.screenElements = (e != "off") }
        if let i = args.options["interrupt-on-input"] { cfg.interruptOnUserInput = (i == "yes") }
        if let t = args.options["pointer-tolerance"] {
            guard let tol = PointerTolerance(rawValue: t) else { fail("--pointer-tolerance takes sensitive, standard or assistive") }
            cfg.pointerTolerance = tol
        }
        cfg.speakLive = args.flags.contains("speak")
        cfg.sendsMicrophone = false  // this client never opens the microphone (public #1182)
        // --tts system|openai|off: speak `say` lines (off by default here).
        switch args.options["tts"] {
        case nil, "off": break
        case "system": cfg.speech = SpeechSettings(enabled: true, engine: .system)
        case "spoken": cfg.speech = SpeechSettings(enabled: false, spokenRequests: true)  // the app's default: replies to speech only
        case "openai":
            cfg.speech = SpeechSettings(enabled: true, engine: .openai)
            cfg.speechKey = { ProcessInfo.processInfo.environment["OPENAI_API_KEY"] }
        case let t?: fail("unknown --tts '\(t)' (system|spoken|openai|off)")
        }
        if args.flags.contains("overlay") {
            let o = OverlayController()
            o.show()
            overlay = o
        }
        let s = ClientSession(config: cfg, overlay: overlay)
        let t0 = Date()
        func log(_ m: String) { print(String(format: "[%6.2f] ", Date().timeIntervalSince(t0)) + m); fflush(stdout) }
        var frames = 0
        // One conversation: "task || next task" says the next one as each ends.
        // A part that names a .wav file is spoken from that recording.
        var texts = (args.options["text"] ?? "").components(separatedBy: " || ").filter { !$0.isEmpty }
        var ended: Set<String> = []
        var sayNext: () -> Void = {}
        s.events.log = log
        if cfg.captureEnabled {
            log(capture == .screen
                ? "capture: the whole screen (every window) goes to the brain and its models; --capture app --target-app NAME sends one app only"
                : "capture: Private mode, only \(args.app ?? "?")'s windows")
        }
        s.events.connected = { c in
            log("session.created \(c.session) brain=\(c.brain ?? "?") provider=\(c.provider ?? "?") decider=\(c.decider ?? "?")")
            if let script = args.options["utterances"] {
                // Always listening, from recordings: each line "DELAY_S file.wav"
                // (24 kHz mono 16-bit) is sent as microphone audio DELAY_S after
                // the previous one, then ended like the app's detector does.
                Utterances.play(script: script, session: s, log: log)
            }
            if args.flags.contains("memory") { s.setMemory("", on: true) }
            sayNext = {
                guard !texts.isEmpty else { return }
                let text = texts.removeFirst()
                // Give capture a moment so the brain has a frame to plan on.
                DispatchQueue.main.asyncAfter(deadline: .now() + 1.5) {
                    if text.hasSuffix(".wav") { return Utterances.say(text, session: s, log: log) }
                    log("input.text.append \"\(text)\"")
                    s.sendText(text)
                }
            }
            sayNext()
            if args.flags.contains("live") || args.options["live-provider"] != nil {
                log("live.start \(args.options["live-provider"] ?? "(brain default)")")
                log("live: this client sends no microphone audio, so Live sees the screen but does not hear you")
                s.startLive(provider: args.options["live-provider"])
            }
        }
        s.events.liveState = { l in log("live \(l.on ? "on" : "off") \(l.provider ?? "")\(l.fps.map { " fps=\($0)" } ?? "")\(l.error.map { " error=\($0)" } ?? "")") }
        s.events.liveTranscript = { t in if t.final == true { log("\(t.role): \"\(t.text)\"") } }
        s.events.axQuery = { _, n, ms in log(String(format: "ax.query -> %d elements in %.0f ms", n, ms)) }
        s.events.axElements = { id, n, ms in log(String(format: "ax.elements %@: %d elements in %.0f ms", id, n, ms)) }
        s.events.disconnected = { why in log("disconnected: \(why)"); exit(why.contains("1000") ? 0 : 3) }
        s.events.label = { l in log("label \(l.label)\(l.detail.map { " (\($0))" } ?? "")") }
        s.events.say = { text, ack in
            log("say \"\(text)\"\(ack ? " (ack)" : "")")
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.3) { log("speaking=\(s.speaker?.isSpeaking ?? false)") }
        }
        s.events.guide = { m in
            func f(_ v: CGFloat) -> String { String(format: "%.1f", Double(v)) }
            var line = "guide \(m.kind)"
            if let p = m.point { line += " at \(f(p.x)),\(f(p.y))" }
            if let r = m.rect { line += " rect \(f(r.minX)),\(f(r.minY)),\(f(r.width)),\(f(r.height))" }
            if let l = m.label { line += " label \"\(l)\"" }
            log(line)
            // With the overlay: where the companion is once the flight lands.
            if m.kind == "point", let o = overlay {
                DispatchQueue.main.asyncAfter(deadline: .now() + 1.6) {
                    let tip = o.model.pose.tip
                    let labels = o.model.ink.filter { $0.shape == "label" }.compactMap(\.text)
                    log("overlay landed at \(f(tip.x)),\(f(tip.y)) labels \(labels)")
                }
            }
        }
        s.events.task = { t in
            log("task \(t.task_id) \(t.state) \"\(t.title)\"")
            if ["done", "stopped", "failed", "cancelled"].contains(t.state), ended.insert("\(t.task_id)").inserted {
                log("ended \(t.task_id); \(texts.count) to go")
                sayNext()
            }
        }
        s.events.error = { e in log("error \(e.code): \(e.message)") }
        s.events.clock = { c in
            log("clock \(c.cmd_id) obs=\(fmt(c.obs)) net=\(fmt(c.net)) inf=\(fmt(c.inf)) disp=\(fmt(c.disp)) app=\(fmt(c.app)) fb=\(fmt(c.fb))")
        }
        s.events.safety = { e, done in if done { log("safety \(e.cmd_id) \(e.outcome ?? "?")\(e.reason.map { ": \($0)" } ?? "")") } }
        s.events.frame = { f in
            frames += 1
            if frames == 1 || frames % 20 == 0 { log("frame seq=\(f.seq) \(f.width)x\(f.height) \(f.jpeg.count / 1024) KB") }
        }
        s.events.commandDone = { c, out in
            let obs = out.observed.sorted { $0.key < $1.key }.map { "\($0.key)=\($0.value)" }.joined(separator: " ")
            log("cmd \(c.cmd_id) \(out.ok ? "ok" : "FAIL") \(c.line)  via=\(out.via)\(out.error.map { " error=\($0)" } ?? "") \(obs)")
        }
        session = s
        s.start()
        if let once = args.options["once"].flatMap(Double.init) {
            DispatchQueue.main.asyncAfter(deadline: .now() + once) {
                log("done after \(once) s; frames sent \(s.connection.sentFrames), events sent \(s.connection.sentEvents)")
                s.close()
                exit(0)
            }
        }
        app.run()
    }

    static func fmt(_ v: Double?) -> String { v.map { String(format: "%.0f", $0) } ?? "-" }
}

/// `flick-client doctor`: permissions, displays, keyboard layout. Prompts for nothing.
enum Doctor {
    static func run() {
        func line(_ k: String, _ ok: Bool, _ note: String = "") { print("\(ok ? "ok  " : "MISS") \(k)\(note.isEmpty ? "" : "  (\(note))")") }
        line("Screen Recording", CGPreflightScreenCaptureAccess())
        line("Accessibility", AXPermission.trusted)
        line("Post events", CGPreflightPostEventAccess())
        line("Listen to input", CGPreflightListenEventAccess(), "needed to stop when you touch the mouse or keyboard")
        let mic = AVCaptureDevice.authorizationStatus(for: .audio)
        line("Microphone", mic == .authorized, mic == .notDetermined ? "not asked yet" : "")
        for d in Displays.all() {
            let m = Displays.mapping(for: d)
            print("     display \(d.id): \(Int(d.widthPt))x\(Int(d.heightPt)) pt @\(d.scale)x origin \(Int(d.x)),\(Int(d.y)) -> frames \(m.shotW)x\(m.shotH)")
        }
        print("     keyboard layout: \(KeyboardLayout.shared.currentLayoutID)  'a' -> key \(KeyboardLayout.shared.keyCode(for: "a").map(String.init) ?? "?")")
    }
}

/// `connect --utterances FILE`: hands-free speech from WAV files, through the
/// same input.audio.end path as the app's always-listening microphone.
enum Utterances {
    static func pcm(_ path: String) -> Data? {
        guard let d = FileManager.default.contents(atPath: path), d.count > 12 else { return nil }
        var i = 12
        while i + 8 <= d.count {
            let id = String(decoding: d[i..<i + 4], as: UTF8.self)
            let n = Int(d[i + 4]) | Int(d[i + 5]) << 8 | Int(d[i + 6]) << 16 | Int(d[i + 7]) << 24
            if id == "data" { return d.subdata(in: i + 8..<min(d.count, i + 8 + n)) }
            i += 8 + n + (n & 1)
        }
        return nil
    }

    nonisolated(unsafe) static var seq: UInt32 = 0

    static func say(_ path: String, session s: ClientSession, log: (String) -> Void) {
        guard let audio = pcm(path) else { log("utterance: no audio in \(path)"); return }
        log("utterance \(URL(fileURLWithPath: path).lastPathComponent) (\(audio.count / 48000) s)")
        let chunk = 1920  // 40 ms at 24 kHz, 16-bit
        var o = 0
        while o < audio.count {
            seq += 1
            s.sendAudio(audio.subdata(in: o..<min(audio.count, o + chunk)), seq: seq)
            o += chunk
        }
        s.endAudio(handsFree: true)
    }

    static func play(script: String, session s: ClientSession, log: @escaping (String) -> Void) {
        guard let text = try? String(contentsOfFile: script, encoding: .utf8) else { fail("cannot read \(script)") }
        let lines = text.split(separator: "\n").map { $0.split(separator: " ", maxSplits: 1).map(String.init) }.filter { $0.count == 2 }
        var at = 0.0
        for parts in lines {
            at += Double(parts[0]) ?? 0
            let path = parts[1]
            DispatchQueue.main.asyncAfter(deadline: .now() + at) { say(path, session: s, log: log) }
        }
    }
}
