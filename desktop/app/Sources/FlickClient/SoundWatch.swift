import AudioToolbox
import CoreAudio
import Foundation

/// Is another app playing sound that the microphone can hear? The microphone
/// is on all the time and also hears a video or music, and Flick cannot tell
/// that voice from the user's. While this says yes, and for a moment after,
/// the brain starts something only for words said to Flick by name
/// (client.state `sound_playing`, docs/talk.md).
///
/// The system says which processes have sound going out and to which output.
/// While the microphone is on and the screen is shared, the loudness of that
/// sound is measured too (SoundLevel.swift), so an app that holds its output
/// open in silence does not count. Flick's own process does not count, nor anything while
/// Flick's voice speaks (the system speaks for it from another process) and a
/// moment after. An output that cannot be heard in the room does not count
/// either: muted, turned down to nothing, or the headphone jack.
public final class SoundWatch: @unchecked Sendable {
    public static let shared = SoundWatch()

    /// "Right after": a pause in a video, the gap between two songs. Sound
    /// that was shorter than this is held only for as long as it lasted (an
    /// alert, a page that opens its output for a moment), and never for less
    /// than `shortestHold`. The brain also counts sound at any time while the
    /// words were said, so a short hold lets no line of a video through.
    static let holdFor: TimeInterval = 3
    static let shortestHold: TimeInterval = 1
    /// How long after Flick's own voice a reading is still that voice.
    static let ownVoiceTail: TimeInterval = 1
    /// The system is asked at most this often.
    static let readEvery: TimeInterval = 0.4

    private let others: () -> Bool?
    private let level: (Bool, TimeInterval) -> SoundLevel.Reading
    private let now: () -> TimeInterval
    /// The microphone is on (always listening). Set by the app.
    public var micOn: Bool {
        get { lock.lock(); defer { lock.unlock() }; return _micOn }
        set {
            lock.lock()
            _micOn = newValue
            lock.unlock()
            if !newValue { rest() }
        }
    }

    /// Nothing is measured from now until the next reading asks again: the
    /// microphone went off, or the session that read this ended.
    public func rest() { _ = level(false, now()) }
    private var _micOn = false
    /// An output is open and its loudness is not known yet: it counts as
    /// playing at this reading, and is held for nothing afterwards.
    private var starting = false
    private let lock = NSLock()
    private var readAt = -Double.infinity
    private var heardAt: TimeInterval?
    /// When the sound that `heardAt` belongs to began.
    private var since: TimeInterval = 0
    private var ownVoiceAt = -Double.infinity
    private var known = false

    init(others: @escaping () -> Bool? = SoundWatch.othersPlaying,
         level: @escaping (Bool, TimeInterval) -> SoundLevel.Reading = { SoundLevel.shared.reading(measure: $0, since: $1) },
         now: @escaping () -> TimeInterval = { ProcessInfo.processInfo.systemUptime }) {
        self.others = others
        self.level = level
        self.now = now
    }

    /// nil: the system does not say. `ownVoice`: Flick is speaking now.
    /// `sharing`: the screen is being shared with the brain, so the loudness
    /// may be measured under the same permission.
    public func playing(ownVoice: Bool = false, sharing: Bool = false) -> Bool? {
        lock.lock()
        defer { lock.unlock() }
        let t = now()
        if ownVoice { ownVoiceAt = t }
        if t - readAt >= Self.readEvery {
            let before = readAt
            readAt = t
            var reading = others()
            known = reading != nil
            // Only while the microphone is on and an output is open; told at
            // every reading, so it stops with the first that says otherwise.
            starting = false
            switch level(reading == true && _micOn && sharing, before) {
            case .loud, .unavailable: break
            case .silent: if reading == true { reading = false }
            case .starting: if reading == true { reading = false; starting = true }
            }
            if reading == true, t - ownVoiceAt >= Self.ownVoiceTail {
                // Sound again inside the hold is the same sound going on: a
                // video that opens its output anew for every clip.
                if !held(at: t) { since = t }
                heardAt = t
            }
        }
        guard known else { return nil }
        return held(at: t) || starting
    }

    private func held(at t: TimeInterval) -> Bool {
        guard let heardAt else { return false }
        return t - heardAt < Self.hold(after: heardAt - since)
    }

    /// How long sound that lasted `lasted` seconds still counts as playing.
    static func hold(after lasted: TimeInterval) -> TimeInterval {
        min(holdFor, max(shortestHold, lasted))
    }

    /// Any process but this one with sound going out to an output that can
    /// be heard, by the system's list of audio processes. nil when the list
    /// cannot be read.
    static func othersPlaying() -> Bool? {
        guard let ids: [AudioObjectID] = list(AudioObjectID(kAudioObjectSystemObject), kAudioHardwarePropertyProcessObjectList) else { return nil }
        let own = getpid()
        var outputs: [AudioObjectID: Bool] = [:]
        for id in ids {
            guard number(id, kAudioProcessPropertyIsRunningOutput) != 0 else { continue }
            guard pid_t(truncatingIfNeeded: number(id, kAudioProcessPropertyPID)) != own else { continue }
            // The outputs this process really plays to, which need not be the
            // one chosen in System Settings. Not told: it may be heard.
            guard let devices: [AudioObjectID] = list(id, kAudioProcessPropertyDevices, kAudioObjectPropertyScopeOutput),
                  !devices.isEmpty else { return true }
            for device in devices {
                if outputs[device] == nil { outputs[device] = heard(device) }
                if outputs[device] == true { return true }
            }
        }
        return false
    }

    /// Every process with sound going out, heard in the room or not (a muted
    /// video plays too). Not this one, and not one that also listens: that is
    /// a call, not a player.
    public static func sounding() -> Set<SoundingApp> {
        guard let ids: [AudioObjectID] = list(AudioObjectID(kAudioObjectSystemObject), kAudioHardwarePropertyProcessObjectList) else { return [] }
        return Set(ids.compactMap { id in
            guard number(id, kAudioProcessPropertyIsRunningOutput) != 0, number(id, kAudioProcessPropertyIsRunningInput) == 0 else { return nil }
            let pid = pid_t(truncatingIfNeeded: number(id, kAudioProcessPropertyPID))
            return pid == getpid() ? nil : SoundingApp(pid: pid, bundle: text(id, kAudioProcessPropertyBundleID))
        })
    }

    private static func text(_ id: AudioObjectID, _ selector: AudioObjectPropertySelector) -> String {
        var address = AudioObjectPropertyAddress(mSelector: selector, mScope: kAudioObjectPropertyScopeGlobal,
                                                 mElement: kAudioObjectPropertyElementMain)
        var value: Unmanaged<CFString>?
        var size = UInt32(MemoryLayout<CFString?>.size)
        guard AudioObjectGetPropertyData(id, &address, 0, nil, &size, &value) == noErr else { return "" }
        return value.map { $0.takeRetainedValue() as String } ?? ""
    }

    /// Can the room, and so the microphone, hear this output? Read anew every
    /// time, so plugging headphones in or out and the volume keys count at
    /// the next reading.
    static func heard(_ device: AudioObjectID) -> Bool {
        if everyOutputHeard { return true }
        let out = kAudioObjectPropertyScopeOutput
        let muted: UInt32? = value(device, kAudioDevicePropertyMute, out)
        let volume: Float32? = value(device, kAudioHardwareServiceDeviceProperty_VirtualMainVolume, out)
        let transport: UInt32? = value(device, kAudioDevicePropertyTransportType)
        let source: UInt32? = value(device, kAudioDevicePropertyDataSource, out)
        return heard(muted: muted.map { $0 != 0 }, volume: volume.map(Double.init),
                     builtIn: transport == kAudioDeviceTransportTypeBuiltIn, source: source)
    }

    /// Tests only (FLICK_TEST_SOUND=heard on a copy with settings of its own):
    /// every output counts as heard, so the guard can be tried on a muted Mac
    /// without unmuting it.
    nonisolated(unsafe) public static var everyOutputHeard = false

    /// The headphone jack of the Mac itself ('hdpn'). Bluetooth and USB
    /// outputs do not say whether they are headphones or a loudspeaker, so
    /// they count as heard.
    static let headphoneJack: UInt32 = 0x6864_706E

    /// nil: the output does not say. What is not said counts as heard.
    static func heard(muted: Bool?, volume: Double?, builtIn: Bool, source: UInt32?) -> Bool {
        if muted == true { return false }
        if let volume, volume <= 0 { return false }
        if builtIn, source == headphoneJack { return false }
        return true
    }

    private static func list(_ id: AudioObjectID, _ selector: AudioObjectPropertySelector,
                             _ scope: AudioObjectPropertyScope = kAudioObjectPropertyScopeGlobal) -> [AudioObjectID]? {
        var address = AudioObjectPropertyAddress(mSelector: selector, mScope: scope, mElement: kAudioObjectPropertyElementMain)
        var size: UInt32 = 0
        guard AudioObjectGetPropertyDataSize(id, &address, 0, nil, &size) == noErr else { return nil }
        var ids = [AudioObjectID](repeating: 0, count: Int(size) / MemoryLayout<AudioObjectID>.size)
        guard !ids.isEmpty else { return [] }
        guard AudioObjectGetPropertyData(id, &address, 0, nil, &size, &ids) == noErr else { return nil }
        return Array(ids.prefix(Int(size) / MemoryLayout<AudioObjectID>.size))
    }

    private static func value<T>(_ id: AudioObjectID, _ selector: AudioObjectPropertySelector,
                                 _ scope: AudioObjectPropertyScope = kAudioObjectPropertyScopeGlobal) -> T? where T: Numeric {
        var address = AudioObjectPropertyAddress(mSelector: selector, mScope: scope, mElement: kAudioObjectPropertyElementMain)
        guard AudioObjectHasProperty(id, &address) else { return nil }
        var value: T = 0
        var size = UInt32(MemoryLayout<T>.size)
        return AudioObjectGetPropertyData(id, &address, 0, nil, &size, &value) == noErr ? value : nil
    }

    private static func number(_ id: AudioObjectID, _ selector: AudioObjectPropertySelector) -> UInt32 {
        var address = AudioObjectPropertyAddress(mSelector: selector, mScope: kAudioObjectPropertyScopeGlobal,
                                                 mElement: kAudioObjectPropertyElementMain)
        var value: UInt32 = 0
        var size = UInt32(MemoryLayout<UInt32>.size)
        return AudioObjectGetPropertyData(id, &address, 0, nil, &size, &value) == noErr ? value : 0
    }
}
