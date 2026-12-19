import Accelerate
import CoreMedia
import Foundation
import ScreenCaptureKit

/// How loud is the sound the Mac's other apps are putting out? An app can
/// hold its output open without a sound in it (a paused video, a page that
/// has finished playing), and the list of processes alone cannot tell that
/// from a video that is talking (SoundWatch.swift).
///
/// Measured only while `SoundWatch` asks for it: the microphone is on, the
/// screen is being shared with the brain, and another app has an output open
/// that the room can hear. It stops as soon as one of those ends. The sound
/// comes from the system under the Screen Recording permission Flick already
/// has. One number per buffer, its loudness, leaves the callback below: no
/// sample is kept, written, transcribed or sent, and nothing of it leaves
/// the Mac. Flick's own process is left out.
public final class SoundLevel: NSObject, SCStreamOutput, SCStreamDelegate, @unchecked Sendable {
    public static let shared = SoundLevel()

    public enum Reading: Equatable, Sendable {
        /// Sound since the last reading.
        case loud
        /// Measured, and nothing to hear.
        case silent
        /// Asked for and not yet known: the measuring has just begun.
        case starting
        /// It cannot be measured: go by the open output alone.
        case unavailable
    }

    /// What is known from the buffers, apart from the stream, so it is tested
    /// without one.
    struct Meter {
        /// Loudness (root mean square of the samples, full scale 1) from
        /// which a buffer counts as sound: about -60 dB. A silent output is
        /// exactly nothing; speech in a video is a hundred times this.
        static let loudFrom: Float = 0.001
        /// Measuring for this long before silence is believed.
        static let settle: TimeInterval = 0.5

        /// When the stream began to deliver.
        var began: TimeInterval?
        var loudAt: TimeInterval?

        mutating func heard(_ level: Float, at t: TimeInterval) {
            if level >= Self.loudFrom { loudAt = t }
        }

        /// `since`: the reading before this one.
        func reading(since: TimeInterval, now: TimeInterval) -> Reading {
            guard let began else { return .starting }
            if let loudAt, loudAt >= since { return .loud }
            return now - began < Self.settle ? .starting : .silent
        }
    }

    /// Not tried again sooner than this after the system refused.
    static let retryAfter: TimeInterval = 30
    /// A start that takes longer than this counts as "cannot be measured"
    /// until it is through.
    static let startWithin: TimeInterval = 4

    /// State changes only, never levels.
    public var onLog: ((String) -> Void)?

    private let lock = NSLock()
    private var wanted = false
    private var meter = Meter()
    private var stream: SCStream?
    private var busy = false  // starting or stopping
    private var askedAt: TimeInterval?  // when the start now under way began
    /// What is measured, kept from one time to the next: finding it is most
    /// of the wait before the first reading. Nothing is captured through it
    /// until a stream is started.
    private var filter: SCContentFilter?
    private var failedAt: TimeInterval?
    private let queue = DispatchQueue(label: "flick.soundlevel", qos: .utility)
    private let now: () -> TimeInterval = { ProcessInfo.processInfo.systemUptime }

    /// Measure from now on (`on`) or stop, and what is known. Called at every
    /// reading of `SoundWatch`; `since` is the reading before.
    public func reading(measure on: Bool, since: TimeInterval) -> Reading {
        let t = now()
        lock.lock()
        wanted = on
        let failed = failedAt.map { t - $0 < Self.retryAfter } ?? false
        let running = stream != nil
        let r = meter.reading(since: since, now: t)
        let idle = !busy
        let act = idle && on != running && !(on && failed)
        if act {
            busy = true
            askedAt = on ? t : nil
        }
        let slow = askedAt.map { t - $0 > Self.startWithin } ?? false
        lock.unlock()
        if act { on ? start() : stop() }
        guard on, !failed else { return .unavailable }
        if running { return r }
        return slow ? .unavailable : .starting
    }

    private func locked<T>(_ body: () -> T) -> T {
        lock.lock()
        defer { lock.unlock() }
        return body()
    }

    private func start() {
        Task.detached(priority: .utility) { [self] in
            do {
                let began = now()
                var filter = locked { self.filter }
                if filter == nil {
                    let content = try await SCShareableContent.excludingDesktopWindows(true, onScreenWindowsOnly: true)
                    guard let display = content.displays.first else { throw CocoaError(.featureUnsupported) }
                    filter = SCContentFilter(display: display, excludingWindows: [])
                }
                guard let filter else { throw CocoaError(.featureUnsupported) }
                let cfg = SCStreamConfiguration()
                cfg.capturesAudio = true
                cfg.excludesCurrentProcessAudio = true
                cfg.sampleRate = 16000
                cfg.channelCount = 1
                // The picture is not wanted: as small and as rare as the system allows.
                cfg.width = 2
                cfg.height = 2
                cfg.minimumFrameInterval = CMTime(value: 60, timescale: 1)
                cfg.showsCursor = false
                let s = SCStream(filter: filter, configuration: cfg, delegate: self)
                try s.addStreamOutput(self, type: .audio, sampleHandlerQueue: queue)
                // Taken and dropped: without it the system logs every picture as lost.
                try s.addStreamOutput(self, type: .screen, sampleHandlerQueue: queue)
                try await s.startCapture()
                let still = locked { () -> Bool in
                    stream = s
                    self.filter = filter
                    meter = Meter(began: now())
                    busy = false
                    askedAt = nil
                    return wanted
                }
                onLog?(String(format: "sound level: measuring (ready after %.1f s)", now() - began))
                if !still { _ = reading(measure: false, since: now()) }
            } catch {
                locked {
                    failedAt = now()
                    busy = false
                    askedAt = nil
                    self.filter = nil  // the display may have changed: found anew next time
                }
                onLog?("sound level: cannot measure (\(error.localizedDescription)); going by the open output")
            }
        }
    }

    private func stop() {
        lock.lock()
        let s = stream
        stream = nil
        meter = Meter()
        lock.unlock()
        Task.detached(priority: .utility) { [self] in
            try? await s?.stopCapture()
            locked { busy = false }
            onLog?("sound level: stopped")
        }
    }

    public func stream(_ stream: SCStream, didStopWithError error: Error) {
        lock.lock()
        if self.stream === stream {
            self.stream = nil
            meter = Meter()
            failedAt = now()
        }
        lock.unlock()
        onLog?("sound level: stopped by the system (\(error.localizedDescription))")
    }

    public func stream(_ stream: SCStream, didOutputSampleBuffer sb: CMSampleBuffer, of type: SCStreamOutputType) {
        guard type == .audio, sb.isValid, let level = Self.loudness(sb) else { return }
        // Only this number goes on from here.
        let t = now()
        lock.lock()
        if self.stream === stream { meter.heard(level, at: t) }
        lock.unlock()
    }

    /// The root mean square of a buffer's samples (32-bit floats, as the
    /// system delivers them). The samples are read in place and not copied.
    static func loudness(_ sb: CMSampleBuffer) -> Float? {
        try? sb.withAudioBufferList { list, _ -> Float? in
            var sum: Float = 0
            var n = 0
            for buffer in list {
                guard let data = buffer.mData else { continue }
                let count = Int(buffer.mDataByteSize) / MemoryLayout<Float32>.size
                guard count > 0 else { continue }
                var s: Float = 0
                vDSP_svesq(data.assumingMemoryBound(to: Float32.self), 1, &s, vDSP_Length(count))
                sum += s
                n += count
            }
            return n > 0 ? (sum / Float(n)).squareRoot() : nil
        }
    }
}
