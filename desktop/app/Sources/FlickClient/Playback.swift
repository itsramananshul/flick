import AppKit
import ApplicationServices
import FlickCore

/// `media pause`, `media play`: never a blind toggle. What is playing is read
/// first, from the control of the player in front (its window, then its menus)
/// and from the processes that have sound going out; afterwards it is read
/// again.
///
/// Answers: `observed["playback"]` is "paused", "playing", "nothing playing",
/// or "sent" when the player does not say; `no_player` when nothing here says
/// whether something plays (a silent video without a named control), `media_failed` when the player did not follow.
extension Executor {
    static let mediaWait = 1.0

    struct Player {
        var says: PlayerControl
        var name: () -> PlayerControl?
        var press: () -> Bool
    }

    func media(play: Bool, any: Bool, mapping: Mapping?) -> ExecOutcome {
        func fail(_ why: String) -> ExecOutcome { ExecOutcome(ok: false, error: why, via: "none") }
        let t = clock.now()
        func done(_ how: String, via: String) -> ExecOutcome { ExecOutcome(ok: true, via: via, postedAt: t, observed: ["playback": how]) }
        if mode == .guide { return fail(Self.guideRefusal) }
        if mode == .dryRun { return done("not checked", via: "dry-run") }
        if !held.isEmpty { return fail("keys_held") }
        let wanted: PlayerControl = play ? .pause : .play  // what the control says once it is done
        let sounding = soundingApps()
        if let player = frontPlayer(mapping) {
            if player.says == wanted {
                // The player in front is there already. Another app may still play.
                if play || sounding.isEmpty || frontSounds(sounding) { return done(play ? "playing" : "nothing playing", via: "noop") }
            } else if player.says == .both, play == frontSounds(sounding) {
                // It sounds already; or it makes no sound, which a silent video does too.
                return play ? done("playing", via: "noop") : fail("no_player")
            } else {
                guard player.press() else { return fail("media_failed") }
                let until = Date().addingTimeInterval(Self.mediaWait)
                while player.says != .both, Date() < until {
                    usleep(50_000)
                    if player.name() == wanted { return done(play ? "playing" : "paused", via: "ax-press") }
                }
                if player.says == .both { return done("sent", via: "ax-press") }
                // The button was replaced by another one: look again.
                guard let now = frontPlayer(mapping), now.says != player.says || now.says == .both else { return fail("media_failed") }
                return done(play ? "playing" : "paused", via: "ax-press")
            }
        }
        // No player in front says anything. The media key goes to the app the
        // system counts as playing, and it is a toggle: to pause only while
        // something sounds, to play only while nothing does.
        if play ? (!sounding.isEmpty || !any) : sounding.isEmpty {
            return sounding.isEmpty ? fail("no_player") : done("playing", via: "noop")
        }
        guard let out = mediaKey(.press(keys: ["playpause"])), out.ok else { return fail("media_failed") }
        let until = Date().addingTimeInterval(Self.mediaWait)
        while !play, Date() < until {
            usleep(50_000)
            let now = soundingApps()
            if now.isEmpty { return done("paused", via: "media-key") }
            if !now.subtracting(sounding).isEmpty {
                // It started another app instead: take it back.
                _ = mediaKey(.press(keys: ["playpause"]))
                return fail("media_failed")
            }
        }
        return done("sent", via: "media-key")
    }

    /// Is the sound the app's in front? Its own process or one of its helpers.
    private func frontSounds(_ sounding: Set<SoundingApp>) -> Bool {
        guard let app = mediaTarget else { return false }
        return sounding.contains { s in
            s.pid == app.processIdentifier || app.bundleIdentifier.map { !s.bundle.isEmpty && (s.bundle == $0 || s.bundle.hasPrefix($0 + ".")) } ?? false
        }
    }

    private var mediaTarget: NSRunningApplication? {
        let app = targetApp.map { Apps.find($0) } ?? Apps.frontmost
        return app?.processIdentifier == ownPID ? nil : app
    }

    private func frontPlayer(_ mapping: Mapping?) -> Player? {
        if let findPlayer { return findPlayer() }
        guard let app = mediaTarget else { return nil }
        let display = mapping.map { CGRect(x: $0.display.x, y: $0.display.y, width: $0.display.widthPt, height: $0.display.heightPt) }
            ?? CGDisplayBounds(CGMainDisplayID())
        func says(_ n: AXNode) -> PlayerControl? {
            [kAXDescriptionAttribute, kAXTitleAttribute, kAXHelpAttribute].lazy.compactMap { n.string($0) }.compactMap { PlayerControl($0) }.first
        }
        let shown = ScreenElementReader().scanApp(pid: app.processIdentifier, display: display).found.compactMap { f -> (PlayerControl, ScanFound<AXNode>)? in
            guard f.attrs.enabled, PlayerControl.roles.contains(f.attrs.role) else { return nil }
            let name = [f.attrs.label, f.attrs.title, f.inner, f.attrs.help].first { !$0.isEmpty } ?? ""
            return PlayerControl(name).map { ($0, f) }
        }
        if let (what, f) = PlayerControl.told(shown) {
            return Player(says: what, name: { says(f.ref) }, press: {
                if f.ref.actions.contains(kAXPressAction), f.ref.perform(kAXPressAction) { return true }
                guard let m = mapping, let p = m.toShot(f.visible.midX, f.visible.midY) else { return false }
                return self.execute(.click(x: p.x, y: p.y, button: .left, count: 1), mapping: m).ok
            })
        }
        func entry() -> (PlayerControl, [String])? {
            PlayerControl.told(MenuReader.entries(of: app).entries.compactMap { e in
                guard e.enabled, let name = e.path.last else { return nil }
                return PlayerControl(name).map { ($0, e.path) }
            })
        }
        guard let (what, path) = entry() else { return nil }
        return Player(says: what, name: { entry()?.0 }, press: { self.chooseMenu(path, app) == .done })
    }
}

/// A process with sound going out, and the app it belongs to as far as the
/// system says.
public struct SoundingApp: Hashable, Sendable {
    public var pid: pid_t
    public var bundle: String
    public init(pid: pid_t, bundle: String) { self.pid = pid; self.bundle = bundle }
}
