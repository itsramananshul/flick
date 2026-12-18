import AVFoundation
import Foundation

/// `FLICK_TEST_AUDIO`: a sound file heard in place of the microphone, for
/// timing tests with recorded speech. Unset in use: the app opens the real
/// microphone and nothing here runs.
public enum TestAudio {
    public static let variable = "FLICK_TEST_AUDIO"

    /// How the recording is spoken to the app (`FLICK_TEST_TALK`).
    public enum Talk: String, Sendable {
        /// The app taps its own mic button when the brain connects. Silence
        /// follows the recording and the app must find the end (the default).
        case button
        /// Nothing starts until the mic button is really clicked; every click plays it.
        case click
        /// The talk key, held until the recording ends.
        case key
    }

    public static func talk(env: [String: String] = ProcessInfo.processInfo.environment) -> Talk {
        env["FLICK_TEST_TALK"].flatMap(Talk.init(rawValue:)) ?? .button
    }

    /// The file to hear, when the variable names one.
    public static func file(env: [String: String] = ProcessInfo.processInfo.environment) -> URL? {
        guard let p = env[variable], !p.isEmpty else { return nil }
        return URL(fileURLWithPath: (p as NSString).expandingTildeInPath)
    }

    /// The recorded microphone when the variable is set, else nil.
    public static func microphone(env: [String: String] = ProcessInfo.processInfo.environment) -> RecordedMicrophone? {
        file(env: env).map { RecordedMicrophone(file: $0) }
    }
}

/// Recorded speech in place of the microphone: the file's audio (WAV, AIFF,
/// any rate and channel count) as 24 kHz mono PCM16 in 40 ms chunks, at the
/// pace a microphone delivers them, then silence until `stop()`. Everything
/// after the chunks (speech-to-text, the task) is the app's real path.
public final class RecordedMicrophone: MicrophoneStreaming {
    public let file: URL
    public var onChunk: ((Data) -> Void)?
    public var onLevel: ((Double) -> Void)?
    /// Called once per `start()`, on the feeding thread, after the last
    /// chunk of the recording: where a person would let go of the talk key.
    public var onFinished: (() -> Void)?
    public var deviceID: UInt32?
    public var echoCancellation = false
    /// Silence after the recording before `onFinished`.
    public var tail: TimeInterval = 0.3
    /// Seconds between chunks; 0 feeds as fast as the receiver takes them (tests).
    public var pace: TimeInterval = 0.04
    private let lock = NSLock()
    private var stopFlag: StopFlag?

    public init(file: URL) { self.file = file }

    private final class StopFlag: @unchecked Sendable {
        private let lock = NSLock()
        private var stopped = false
        var isStopped: Bool { lock.withLock { stopped } }
        func stop() { lock.withLock { stopped = true } }
    }

    /// The whole file as 24 kHz mono PCM16.
    public static func samples(of url: URL) throws -> [Int16] {
        let f = try AVAudioFile(forReading: url, commonFormat: .pcmFormatFloat32, interleaved: false)
        guard let conv = PCMConverter(from: f.processingFormat) else { throw Failure.format(url.lastPathComponent) }
        // In microphone-sized buffers, as the real tap delivers them: the
        // converter keeps its state from one to the next.
        var out: [Int16] = []
        while f.framePosition < f.length {
            guard let buf = AVAudioPCMBuffer(pcmFormat: f.processingFormat, frameCapacity: 1024) else { break }
            try f.read(into: buf, frameCount: 1024)
            if buf.frameLength == 0 { break }
            out += conv.convert(buf)
        }
        guard !out.isEmpty else { throw Failure.empty(url.lastPathComponent) }
        return out
    }

    public enum Failure: Error, CustomStringConvertible {
        case empty(String), format(String)
        public var description: String {
            switch self {
            case .empty(let n): "test audio \(n): no samples"
            case .format(let n): "test audio \(n): cannot convert to 24 kHz mono"
            }
        }
    }

    public func start() throws {
        let samples = try Self.samples(of: file)
        let flag = StopFlag()
        lock.withLock {
            stopFlag?.stop()
            stopFlag = flag
        }
        let (chunk, level, finished, pace, tail) = (onChunk, onLevel, onFinished, pace, tail)
        let per = PCMChunker().samplesPerChunk
        let silence = [Int16](repeating: 0, count: per)
        let tailChunks = pace > 0 ? Int((tail / pace).rounded()) : 0
        let thread = Thread {
            NSLog("Flick: test audio: playing %@ (%.2f s)", self.file.lastPathComponent, Double(samples.count) / 24_000)
            let start = Date()
            var n = 0
            var sent = 0
            var told = false
            while !flag.isStopped {
                var c = sent < samples.count ? Array(samples[sent..<min(sent + per, samples.count)]) : silence
                sent += per
                if c.count < per { c += [Int16](repeating: 0, count: per - c.count) }
                level?(AudioLevel.level(c))
                chunk?(PCMChunker.littleEndian(c))
                n += 1
                if !told, sent >= samples.count + tailChunks * per {
                    told = true
                    NSLog("Flick: test audio: ended")
                    finished?()
                }
                if pace > 0 {
                    let wait = start.addingTimeInterval(pace * Double(n)).timeIntervalSinceNow
                    if wait > 0 { Thread.sleep(forTimeInterval: wait) }
                } else if told {
                    return  // tests: nothing more to hear
                }
            }
        }
        thread.name = "flick-test-audio"
        thread.start()
    }

    public func stop() {
        lock.withLock {
            stopFlag?.stop()
            stopFlag = nil
        }
    }
}
