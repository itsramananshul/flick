import CoreAudio
import Foundation

/// Is another app playing sound through this Mac? The microphone is on all
/// the time and also hears a video or music, and Flick cannot tell that voice
/// from the user's. While this says yes, and for `holdFor` seconds after, the
/// brain starts something only for words said to Flick by name
/// (client.state `sound_playing`, docs/talk.md).
///
/// The system says which processes have sound going out; no sound is read.
/// Flick's own process does not count, nor anything while Flick's voice
/// speaks (the system speaks for it from another process) and a moment after.
public final class SoundWatch: @unchecked Sendable {
    public static let shared = SoundWatch()

    /// "Right after": a pause in a video, the gap between two songs.
    static let holdFor: TimeInterval = 3
    /// How long after Flick's own voice a reading is still that voice.
    static let ownVoiceTail: TimeInterval = 1
    /// The system is asked at most this often.
    static let readEvery: TimeInterval = 0.4

    private let others: () -> Bool?
    private let now: () -> TimeInterval
    private let lock = NSLock()
    private var readAt = -Double.infinity
    private var heardAt: TimeInterval?
    private var ownVoiceAt = -Double.infinity
    private var known = false

    init(others: @escaping () -> Bool? = SoundWatch.othersPlaying,
         now: @escaping () -> TimeInterval = { ProcessInfo.processInfo.systemUptime }) {
        self.others = others
        self.now = now
    }

    /// nil: the system does not say. `ownVoice`: Flick is speaking now.
    public func playing(ownVoice: Bool = false) -> Bool? {
        lock.lock()
        defer { lock.unlock() }
        let t = now()
        if ownVoice { ownVoiceAt = t }
        if t - readAt >= Self.readEvery {
            readAt = t
            let reading = others()
            known = reading != nil
            if reading == true, t - ownVoiceAt >= Self.ownVoiceTail { heardAt = t }
        }
        guard known else { return nil }
        return heardAt.map { t - $0 < Self.holdFor } ?? false
    }

    /// Any process but this one with sound going out, by the system's list of
    /// audio processes. nil when the list cannot be read.
    static func othersPlaying() -> Bool? {
        let system = AudioObjectID(kAudioObjectSystemObject)
        var list = AudioObjectPropertyAddress(mSelector: kAudioHardwarePropertyProcessObjectList,
                                              mScope: kAudioObjectPropertyScopeGlobal, mElement: kAudioObjectPropertyElementMain)
        var size: UInt32 = 0
        guard AudioObjectGetPropertyDataSize(system, &list, 0, nil, &size) == noErr else { return nil }
        var ids = [AudioObjectID](repeating: 0, count: Int(size) / MemoryLayout<AudioObjectID>.size)
        guard AudioObjectGetPropertyData(system, &list, 0, nil, &size, &ids) == noErr else { return nil }
        let own = getpid()
        for id in ids.prefix(Int(size) / MemoryLayout<AudioObjectID>.size) {
            guard number(id, kAudioProcessPropertyIsRunningOutput) != 0 else { continue }
            if pid_t(truncatingIfNeeded: number(id, kAudioProcessPropertyPID)) != own { return true }
        }
        return false
    }

    private static func number(_ id: AudioObjectID, _ selector: AudioObjectPropertySelector) -> UInt32 {
        var address = AudioObjectPropertyAddress(mSelector: selector, mScope: kAudioObjectPropertyScopeGlobal,
                                                 mElement: kAudioObjectPropertyElementMain)
        var value: UInt32 = 0
        var size = UInt32(MemoryLayout<UInt32>.size)
        return AudioObjectGetPropertyData(id, &address, 0, nil, &size, &value) == noErr ? value : 0
    }
}
