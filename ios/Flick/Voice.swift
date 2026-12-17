import AVFoundation
import Speech

/// The input tap runs on the audio thread. Rotate recognition requests without
/// tearing down the voice-processing unit while the assistant is speaking.
private final class Input: @unchecked Sendable {
    private let lock = NSLock()
    private var request: SFSpeechAudioBufferRecognitionRequest?

    func replace(_ next: SFSpeechAudioBufferRecognitionRequest?) {
        lock.withLock {
            request?.endAudio()
            request = next
        }
    }

    func append(_ buffer: AVAudioPCMBuffer) {
        lock.withLock { request?.append(buffer) }
    }
}

@MainActor
protocol VoiceSession: AnyObject {
    var preview: (String) -> Void { get set }
    var command: (String) -> Void { get set }
    var failure: (String) -> Void { get set }
    func start() async
    func end()
    func hush()
    func speak(_ text: String)
}

@MainActor
final class Voice: VoiceSession {
    private let recognizer = SFSpeechRecognizer(locale: Locale(identifier: "en-US"))
    private let engine = AVAudioEngine()
    private let speaker = AVSpeechSynthesizer()
    private let input = Input()
    private var recognition: SFSpeechRecognitionTask?
    private var silence: Task<Void, Never>?
    private var generation = 0
    private var installed = false
    private var failures = 0
    private var draft = ""
    var preview: (String) -> Void = { _ in }
    var command: (String) -> Void = { _ in }
    var failure: (String) -> Void = { _ in }

    func start() async {
        let allowed = await AVAudioApplication.requestRecordPermission()
        guard !Task.isCancelled else { return }
        guard allowed else { return failure("Allow microphone access in Settings.") }
        let speech = await withCheckedContinuation { continuation in
            SFSpeechRecognizer.requestAuthorization { continuation.resume(returning: $0) }
        }
        guard !Task.isCancelled else { return }
        guard speech == .authorized else { return failure("Allow speech recognition in Settings.") }
        guard let recognizer, recognizer.supportsOnDeviceRecognition, recognizer.isAvailable else {
            return failure("On-device English speech recognition is unavailable.")
        }
        do {
            let session = AVAudioSession.sharedInstance()
            try session.setCategory(.playAndRecord, mode: .voiceChat, options: [.defaultToSpeaker])
            try session.setActive(true)
            let node = engine.inputNode
            try node.setVoiceProcessingEnabled(true)
            let format = node.outputFormat(forBus: 0)
            guard format.sampleRate > 0, format.channelCount > 0 else {
                return failure("No microphone available.")
            }
            node.installTap(onBus: 0, bufferSize: 1024, format: format) { [input] buffer, _ in
                input.append(buffer)
            }
            installed = true
            failures = 0
            listen()
            try engine.start()
        } catch {
            SessionLog.record("audio error " + SessionLog.issue(error))
            failure("Couldn’t start audio. Check your microphone.")
        }
    }

    private func listen() {
        generation += 1
        let ticket = generation
        silence?.cancel()
        draft = ""
        recognition?.cancel()
        let request = SFSpeechAudioBufferRecognitionRequest()
        request.requiresOnDeviceRecognition = true
        request.shouldReportPartialResults = true
        request.contextualStrings = ["Flick", "stop", "on my phone"]
        input.replace(request)
        recognition = recognizer?.recognitionTask(with: request) { [weak self] result, error in
            let words = result?.bestTranscription.formattedString ?? ""
            let final = result?.isFinal == true
            Task { @MainActor in
                guard let self, self.generation == ticket else { return }
                if let error {
                    SessionLog.record("speech error code=\((error as NSError).code) draft=\(!self.draft.isEmpty)")
                    if !self.draft.isEmpty {
                        return self.failure("Speech cut off. Tap to try again.")
                    }
                    // A quiet recognition window can expire with "no speech".
                    if (error as NSError).code != 1110 {
                        self.failures += 1
                        if self.failures >= 3 { return self.failure("Speech recognition paused. Try again.") }
                    }
                    self.listen()
                    return
                }
                if !words.isEmpty && words != self.draft {
                    self.failures = 0
                    let phrase = words.lowercased().trimmingCharacters(in: .punctuationCharacters)
                    self.draft = words
                    if ["stop", "cancel", "home", "go home", "scroll down", "scroll up"].contains(phrase) {
                        self.preview(words)
                        guard self.generation == ticket else { return }
                        self.commit(reason: "local")
                        return
                    }
                    self.preview(words)
                    // A pause between partial transcripts need not be a pause in speech.
                    // Give the on-device recognizer time to revise a short prefix.
                    let delay = words.split(whereSeparator: \.isWhitespace).count < 3 ? 1200 : 900
                    self.silence?.cancel()
                    self.silence = Task {
                        try? await Task.sleep(for: .milliseconds(delay))
                        if !Task.isCancelled && self.generation == ticket { self.commit(reason: "quiet") }
                    }
                }
                if final { self.commit(reason: "final") }
            }
        }
    }

    private func commit(reason: String) {
        SessionLog.record("speech commit " + reason)
        let text = draft
        listen()
        if !text.isEmpty { command(text) }
    }

    func speak(_ text: String) {
        guard draft.isEmpty else { return }
        hush()
        let reply = AVSpeechUtterance(string: text)
        reply.voice = AVSpeechSynthesisVoice(language: "en-US")
        speaker.speak(reply)
    }

    func hush() { speaker.stopSpeaking(at: .immediate) }

    func end() {
        generation += 1
        silence?.cancel()
        recognition?.cancel()
        recognition = nil
        hush()
        if installed {
            engine.stop()
            engine.inputNode.removeTap(onBus: 0)
            installed = false
        }
        input.replace(nil)
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
    }
}
