import Foundation

/// What Flick tells people about the data it sends, and to whom. Pure, so
/// the wording is tested and the same in onboarding, the popover and the
/// menu bar.
public enum Disclosure {
    /// The company that receives data for a brain vendor prefix; nil when
    /// nothing leaves the Mac (a local model, the scripted Demo).
    public static func company(vendor: String) -> String? {
        switch vendor.lowercased() {
        case "openrouter": return "OpenRouter"
        case "openai", "openai-realtime", "realtime": return "OpenAI"
        case "claude-code": return "Anthropic"
        // Agent CLIs: the CLI sends the request to whichever model it is set up with.
        case "opencode": return "OpenCode's model provider"
        case "pi": return "Pi's model provider"
        case "gemini-cli": return "Google"
        case "qwen-code": return "Qwen Code's model provider"
        case "cursor-agent": return "Cursor"
        case "custom-cli": return "your custom command"
        case "chatgpt", "codex": return "OpenAI"  // ChatGPT plan: screenshots go to OpenAI through the Codex CLI
        case "anthropic": return "Anthropic"
        case "gemini", "gemini-live", "gemini-computer-use": return "Google"
        case "deepseek": return "DeepSeek"
        case "dashscope", "qwen", "qwen-omni": return "Alibaba Cloud"
        default: return nil
        }
    }

    /// The company behind a routed model id (`google/gemini-3.1-flash-lite`
    /// on OpenRouter -> Google); nil when the prefix is unknown.
    public static func modelCompany(_ model: String) -> String? {
        guard let prefix = model.split(separator: "/").first, model.contains("/") else { return nil }
        switch prefix.lowercased() {
        case "google": return "Google"
        case "openai": return "OpenAI"
        case "anthropic": return "Anthropic"
        case "meta-llama", "meta": return "Meta"
        case "mistralai", "mistral": return "Mistral"
        case "qwen": return "Alibaba Cloud"
        case "x-ai", "xai": return "xAI"
        case "deepseek": return "DeepSeek"
        case "moonshotai": return "Moonshot AI"
        case "z-ai": return "Zhipu AI"
        case "amazon": return "Amazon"
        case "microsoft": return "Microsoft"
        case "cohere": return "Cohere"
        default: return nil
        }
    }

    /// The planner's recipient as people read it: "OpenAI", or for a router
    /// that passes the request on, "OpenRouter (Google model)".
    public static func plannerName(provider: String, model: String?) -> String? {
        guard let company = company(vendor: BrainLaunch.provider(named: provider).vendor) else { return nil }
        guard let model, let routed = modelCompany(model), routed != company else { return company }
        return "\(company) (\(routed) model)"
    }

    /// Who receives data while Flick runs: the planner's company (with the
    /// model's company when a router forwards it), the Live model's (pass it
    /// only while Live is on), and OpenAI when its key is saved
    /// (push-to-talk speech-to-text and the safety check).
    /// `localBaseURL`: where the Local (Ollama) model runs. Only a loopback
    /// address keeps frames on this Mac; any other host is named.
    /// `voiceLocal`: the connected brain reported that speech-to-text runs on
    /// this Mac (`session.created.voice_local`). It refuses Live, so no voice
    /// goes to the Live model's company and it is not named. OpenAI stays
    /// named with its key saved: the safety check still uses it.
    public static func recipients(provider: String, model: String? = nil, liveProvider: String?, openAIKey: Bool,
                                  localBaseURL: String? = nil, voiceLocal: Bool = false) -> [String] {
        var out: [String] = []
        func add(_ name: String?) { if let name, !out.contains(name) { out.append(name) } }
        add(plannerName(provider: provider, model: model))
        if BrainLaunch.provider(named: provider).vendor == "ollama" { add(localServer(baseURL: localBaseURL)) }
        if !voiceLocal, let live = liveProvider, let vendor = live.split(separator: ":").first {
            add(company(vendor: String(vendor)))
        }
        if openAIKey { add("OpenAI") }
        return out
    }

    /// True for localhost and loopback addresses (127.0.0.0/8, ::1), the same
    /// rule the brain uses; any other name may resolve off this Mac.
    public static func isLoopback(host: String) -> Bool {
        let h = host.lowercased().trimmingCharacters(in: CharacterSet(charactersIn: "[]"))
        if h == "localhost" || h == "::1" || h == "0:0:0:0:0:0:0:1" { return true }
        let parts = h.split(separator: ".", omittingEmptySubsequences: false)
        return parts.count == 4 && parts[0] == "127" && parts.allSatisfy { UInt8($0) != nil }
    }

    /// The Local model's server when it is not on this Mac ("the Ollama
    /// server at gpu-box.lan"); nil for the default or a loopback address.
    public static func localServer(baseURL: String?) -> String? {
        guard let raw = baseURL?.trimmingCharacters(in: .whitespacesAndNewlines), !raw.isEmpty else { return nil }
        guard let host = URL(string: raw)?.host, !host.isEmpty else { return "the Ollama server at \(raw)" }
        return isLoopback(host: host) ? nil : "the Ollama server at \(host)"
    }

    /// The Ollama base URL the brain the app starts will use: the
    /// FLICK_OLLAMA_BASE_URL variable, else `ollama` under
    /// `[base_urls]` (or `base_urls.ollama`) in the brain's config file.
    public static func ollamaBaseURL(env: [String: String], configText: String?) -> String? {
        baseURL(vendor: "ollama", env: env, configText: configText)
    }

    /// A vendor's base URL as the brain the app starts will read it
    /// (`Config.base_url_unchecked`): FLICK_<VENDOR>_BASE_URL, else
    /// `<vendor>` under `[base_urls]` (or `base_urls.<vendor>`) in the config
    /// file. nil when neither is set (the brain's default).
    public static func baseURL(vendor: String, env: [String: String], configText: String?) -> String? {
        let name = "FLICK_\(vendor.uppercased().replacingOccurrences(of: "-", with: "_"))_BASE_URL"
        if let v = env[name], !v.isEmpty { return v }
        guard let text = configText else { return nil }
        var section = ""
        for raw in text.split(separator: "\n", omittingEmptySubsequences: false) {
            let line = raw.split(separator: "#", maxSplits: 1, omittingEmptySubsequences: false).first.map(String.init) ?? ""
            let t = line.trimmingCharacters(in: .whitespaces)
            if t.hasPrefix("[") { section = t.trimmingCharacters(in: CharacterSet(charactersIn: "[] ")); continue }
            guard let eq = t.firstIndex(of: "=") else { continue }
            let key = t[..<eq].trimmingCharacters(in: .whitespaces).replacingOccurrences(of: "\"", with: "")
            let value = t[t.index(after: eq)...].trimmingCharacters(in: .whitespaces)
                .trimmingCharacters(in: CharacterSet(charactersIn: "\"'"))
            if (section == "base_urls" && key == vendor) || (section.isEmpty && key == "base_urls.\(vendor)") {
                return value.isEmpty ? nil : value
            }
        }
        return nil
    }

    /// "OpenAI", "OpenAI and Google", "OpenRouter, Google and OpenAI".
    public static func list(_ names: [String]) -> String {
        switch names.count {
        case 0: return ""
        case 1: return names[0]
        default: return names.dropLast().joined(separator: ", ") + " and " + names[names.count - 1]
        }
    }

    /// The first-run screen, shown once before any frame is sent. With
    /// `voiceLocal`, speech becomes text on this Mac and the voice is not sent.
    /// With memory on (the default) it also says what memory sends.
    public static func firstRun(recipients: [String], voiceLocal: Bool = false, memoryOn: Bool = false) -> String {
        guard !recipients.isEmpty else {
            let base = "Flick reads your screen, your voice and the text of the app you are using on this Mac only, while it is running."
            return memoryOn ? base + " " + memoryLocal : base
        }
        let base = voiceLocal
            ? "Flick sends your screen and the text of the app you are using to \(list(recipients)), while it is running. Your voice stays on this Mac."
            : "Flick sends your screen, your voice and the text of the app you are using to \(list(recipients)), while it is running."
        return memoryOn ? base + " " + memorySent : base
    }

    static let voiceStays = "; your voice stays on this Mac"

    /// Where speech goes while the microphone is on. `voiceLocal`: the brain
    /// turns it into text on this Mac. Otherwise it goes to `service`, by
    /// name; with none (no speech model here and no key for a service),
    /// nothing said is sent anywhere, and the microphone hears nothing.
    public static func speech(voiceLocal: Bool, service: String?) -> String {
        if voiceLocal {
            return "While the microphone is on, what you say is turned into text on this Mac. The sound never leaves it. " + otherSound
        }
        guard let service else {
            return "The microphone needs the speech model on this Mac: download it in Settings > Voice. Until then nothing you say is sent anywhere."
        }
        return "While the microphone is on, the sound of what you say is sent to \(service), which turns it into text. "
            + "To keep it on this Mac, download the speech model in Settings > Voice. " + otherSound
    }

    /// The loudness of other apps' sound, measured while the microphone is
    /// on (SoundLevel.swift). Said wherever the microphone is described.
    public static let otherSound = "While the microphone is on and another app plays sound, Flick measures how loud that sound is, "
        + "so it does not take a video's voice for yours. Only the loudness is used: the sound is not recorded and does not leave this Mac."

    /// Who receives per-app notes: the planner only (they go into its prompt),
    /// named as in `recipients`; for the Local model, its server when that is
    /// not on this Mac. nil: they stay on this Mac.
    public static func notesRecipient(provider: String, model: String?, localBaseURL: String?) -> String? {
        if BrainLaunch.provider(named: provider).vendor == "ollama" { return localServer(baseURL: localBaseURL) }
        return plannerName(provider: provider, model: model)
    }

    /// Per-app notes (Settings > Privacy), in "What leaves your Mac" and the notes section.
    public static func appNotesLine(recipient: String?) -> String {
        guard let recipient else {
            return "Notes for one app stay on this Mac: the model you picked runs here."
        }
        return "Notes for one app go to \(recipient) with requests while that app is the one Flick works in or the one in front."
    }

    /// Memory (Settings > Privacy), when the model is remote.
    public static let memorySent = "Memory is on: your requests also carry a short list of your recent tasks and stated preferences, kept only on this Mac in ~/.flick."
    /// Memory with a model on this Mac: nothing leaves it.
    public static let memoryLocal = "Memory is on: your recent tasks and stated preferences stay on this Mac in ~/.flick."

    /// Earlier tasks go along with the next one, with Memory on or off.
    public static func followUps(remote: Bool) -> String {
        (remote ? "Each request also carries your last few tasks and the steps Flick took, for up to 30 minutes"
                : "Flick keeps your last few tasks and the steps it took for up to 30 minutes")
            + ", so you can say \u{201C}undo that\u{201D} or \u{201C}make it bigger\u{201D}. This list is not saved to disk."
    }

    /// What "this" means and the menus of the app in use (`context.query`, `menus.query`).
    public static func atHand(remote: Bool) -> String {
        (remote ? "When a request points at something (\u{201C}add this picture\u{201D}), it also carries"
                : "When a request points at something (\u{201C}add this picture\u{201D}), Flick looks up")
            + " the text you have selected, the names and folders of the files selected in Finder, and what kind of thing is on the "
            + "clipboard, not what it says. "
            + (remote ? "The names of commands in the app\u{2019}s menus go along" : "It reads the names of commands in the app\u{2019}s menus")
            + " when a task may need one; your bookmarks, history, recent files and windows there are left out unless you name one."
    }

    /// Looking for a moment in a video (`find`, src/flick/server/seek.py).
    public static func inVideos(remote: Bool) -> String {
        "When you ask for a moment in a video, Flick reads that one file on this Mac, and no other. "
            + (remote ? "A few dozen small pictures of it and one or two large ones go to the model. " : "The pictures it looks at stay on this Mac. ")
            + "What is said in it is turned into text on this Mac" + (remote ? "; the text goes along only when your words alone do not find the place." : ".")
    }

    /// The web lookup (`howto`, src/flick/server/howto.py): only with a provider that can search.
    public static func webLookUp(provider: String) -> String? {
        guard BrainLaunch.provider(named: provider).vendor == "chatgpt" else { return nil }
        return "When neither an app nor its menus show how to do something, Flick asks the web through your ChatGPT plan: the app\u{2019}s name, "
            + "its version and a general question such as \u{201C}how do I remove the background of a picture\u{201D}. No picture, and no names or text from your documents."
    }

    /// The first-run screen for the current setup. The Live model's company
    /// is named only while Live is on: with Live off nothing goes to it, so
    /// the Demo model with Live off and no OpenAI key stays on this Mac.
    /// Turning Live on later asks again with it named (`Consent`).
    public static func firstRun(provider: String, model: String?, liveProvider: String, liveOn: Bool,
                                openAIKey: Bool, localBaseURL: String? = nil, voiceLocal: Bool = false,
                                memoryOn: Bool = false) -> String {
        firstRun(recipients: recipients(provider: provider, model: model, liveProvider: liveOn ? liveProvider : nil,
                                        openAIKey: openAIKey, localBaseURL: localBaseURL, voiceLocal: voiceLocal),
                 voiceLocal: voiceLocal, memoryOn: memoryOn)
    }

    /// What the user agreed to: the set of companies named in the disclosure
    /// they accepted (nil before the first acceptance). Turning Live on or
    /// switching the model can add a company; nothing goes to it until the
    /// user accepts a disclosure that names it.
    public struct Consent: Equatable, Sendable {
        public private(set) var accepted: Set<String>?

        public init(accepted: Set<String>? = nil) { self.accepted = accepted }

        /// Companies in `recipients` not accepted yet (all of them before the
        /// first acceptance), in the order given.
        public func unaccepted(_ recipients: [String]) -> [String] {
            recipients.filter { !(accepted ?? []).contains($0) }
        }

        /// True when the disclosure was accepted once and covers everyone in
        /// `recipients`. An empty list (everything stays on this Mac) still
        /// needs the first acceptance.
        public func covers(_ recipients: [String]) -> Bool {
            accepted != nil && unaccepted(recipients).isEmpty
        }

        /// "I understand": the accepted set grows to include `recipients`.
        public mutating func accept(_ recipients: [String]) {
            accepted = (accepted ?? []).union(recipients)
        }

        /// The stored form (sorted names), nil before the first acceptance.
        public var stored: [String]? { accepted.map { $0.sorted() } }

        /// From UserDefaults. `legacyAccepted` is the old plain flag: an
        /// install that accepted before the set existed agreed to what that
        /// screen named, `legacyRecipients`.
        public static func load(stored: [String]?, legacyAccepted: Bool, legacyRecipients: () -> [String]) -> Consent {
            if let stored { return Consent(accepted: Set(stored)) }
            return legacyAccepted ? Consent(accepted: Set(legacyRecipients())) : Consent()
        }
    }

    /// The extra line when the disclosure is shown again: who is new.
    public static func newRecipientsLine(_ new: [String]) -> String? {
        new.isEmpty ? nil : "New since you last agreed: \(list(new))."
    }

    /// The line under it, next to the Private mode link.
    public static let privateModeHint = "Private mode sends only the windows of one app you pick."

    /// The menu-bar line. While Flick works on something (a task, push to
    /// talk, Live): "Screen → OpenAI", "Safari → OpenAI, Google". While idle
    /// frames stay with the brain on this Mac until you ask: "Shared with
    /// OpenAI when you ask".
    public static func menuBarTitle(capture: CaptureMode, targetApp: String?, recipients: [String], active: Bool = true) -> String {
        let app = targetApp.flatMap { $0.isEmpty ? nil : $0 }
        if capture == .app && app == nil { return "Private: no app picked" }
        if recipients.isEmpty { return "Stays on this Mac" }
        guard active else { return "Shared with \(list(recipients)) when you ask" }
        return "\(capture == .screen ? "Screen" : app ?? "") → \(recipients.joined(separator: ", "))"
    }

    /// The indicator sentence (tooltip, popover, Settings): what is sent, and
    /// to whom; while idle, that it is shared only when you ask.
    public static func indicator(capture: CaptureMode, targetApp: String?, recipients: [String], active: Bool = true,
                                 voiceLocal: Bool = false) -> String {
        let stays = voiceLocal ? voiceStays : ""
        switch capture {
        case .screen:
            if recipients.isEmpty { return "Your screen, voice and app text stay on this Mac" }
            if voiceLocal {
                return active ? "Sending your screen and app text to \(list(recipients))\(stays)"
                    : "Shared with \(list(recipients)) when you ask: your screen and app text\(stays)"
            }
            return active ? "Sending your screen, voice and app text to \(list(recipients))"
                : "Shared with \(list(recipients)) when you ask: your screen, voice and app text"
        case .app:
            guard let app = targetApp, !app.isEmpty else { return "Private mode: pick an app to share in Settings" }
            if recipients.isEmpty { return "Private: only \(app), and it stays on this Mac" }
            return active ? "Private: sending only \(app) to \(list(recipients))\(stays)"
                : "Private: \(app) only, shared with \(list(recipients)) when you ask\(stays)"
        }
    }
}
