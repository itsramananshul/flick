import AppKit
import FlickCore

/// Hears that the Mac was locked or goes to sleep, and that it is back, so
/// the microphone can close meanwhile.
final class LockWatch {
    /// Where the four notices come from. The system's own by default; a test
    /// gives a centre and names of its own, so that nothing it posts reaches
    /// any other app.
    struct Source {
        var lock: NotificationCenter = DistributedNotificationCenter.default()
        var work: NotificationCenter = NSWorkspace.shared.notificationCenter
        var locked = Notification.Name("com.apple.screenIsLocked")
        var unlocked = Notification.Name("com.apple.screenIsUnlocked")
        var sleep = NSWorkspace.willSleepNotification
        var wake = NSWorkspace.didWakeNotification

        /// `FLICK_TEST_LOCK=PREFIX`, only for a copy with settings of its own
        /// (`FLICK_TEST_HOME`): it listens for PREFIX.locked, PREFIX.unlocked,
        /// PREFIX.sleep and PREFIX.wake and not for the system's notices.
        static func named(_ prefix: String) -> Source {
            let own = DistributedNotificationCenter.default()
            return Source(
                lock: own, work: own,
                locked: .init("\(prefix).locked"), unlocked: .init("\(prefix).unlocked"),
                sleep: .init("\(prefix).sleep"), wake: .init("\(prefix).wake"))
        }
    }

    private var tokens: [(NotificationCenter, NSObjectProtocol)] = []

    init(_ source: Source = Source(), began: @escaping @MainActor (MicPause.Reason) -> Void,
         ended: @escaping @MainActor (MicPause.Reason) -> Void) {
        let watch: [(NotificationCenter, Notification.Name, MicPause.Reason, Bool)] = [
            (source.lock, source.locked, .locked, true),
            (source.lock, source.unlocked, .locked, false),
            (source.work, source.sleep, .asleep, true),
            (source.work, source.wake, .asleep, false),
        ]
        for (center, name, reason, isStart) in watch {
            let token = center.addObserver(forName: name, object: nil, queue: .main) { _ in
                MainActor.assumeIsolated { isStart ? began(reason) : ended(reason) }
            }
            tokens.append((center, token))
        }
    }

    deinit {
        for (center, token) in tokens { center.removeObserver(token) }
    }
}
