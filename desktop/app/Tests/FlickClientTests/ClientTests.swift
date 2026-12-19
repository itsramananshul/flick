import ApplicationServices
import AVFoundation
import CoreGraphics
import Foundation
import Security
import Testing
@testable import FlickClient
@testable import FlickCore

/// Everything here is offline: no screen capture, no microphone, no posted events.
@Suite struct ClientTests {
    // MARK: Self-test session switches

    @Test func sessionsCaptureAndTapByDefaultAndBlankFramesHoldNoPixels() throws {
        let cfg = SessionConfig()
        #expect(cfg.captureEnabled && cfg.inputTap && !cfg.blankFrames && cfg.flyToTargets)
        #expect(!cfg.speakLive && cfg.speech == nil)  // spoken replies are opt-in
        #expect(!ClientSession(config: cfg).speakLive)
        let jpeg = try #require(ClientSession.grayJPEG(width: 64, height: 40))
        #expect(jpeg.prefix(2) == Data([0xFF, 0xD8]))
        #expect(ClientSession.grayJPEG(width: 0, height: 40) == nil)
    }

    @Test func frameMetaSaysWhenThePixelsWereCapturedNeverAfterTs() throws {
        let display = DisplayGeometry(id: 1, x: 0, y: 0, widthPt: 64, heightPt: 40, scale: 1)
        func meta(_ captured: Double?) throws -> [String: Any] {
            let f = CapturedFrame(jpeg: Data(), seq: 3, ts: 2.0, width: 64, height: 40, display: display, changedRect: [],
                                  captured: captured)
            return try #require(JSONSerialization.jsonObject(with: JSONEncoder().encode(f.meta)) as? [String: Any])
        }
        #expect(try meta(1.75)["captured"] as? Double == 1.75)
        #expect(try meta(2.5)["captured"] as? Double == 2.0)  // clamped to ts
        #expect(try meta(nil)["captured"] == nil)  // older brains see the same meta as before
    }

    // MARK: Executor, dry-run

    @Test func wireModeCannotUpgradeInput() {
        var config = SessionConfig()
        config.mode = .drive
        config.driveConsent = false  // Drive without its consent never runs, whatever the wire says
        let s = ClientSession(config: config)
        func backend(_ mode: String?) -> InputMode? {
            s.backend(for: WireCommand(cmdID: "c", line: "press a", frameSeq: nil, mode: mode))?.mode
        }
        #expect(backend("dry-run") == .dryRun)
        #expect(backend("drive") == nil)
        #expect(backend(nil) == nil)
        s.userStop()
        #expect(backend("dry-run") == nil)
    }

    @Test func elementCommandsAreRefusedOutsideTheTargetApp() {
        let node = AXNode.application(pid: 1)  // launchd: never acted on, only its pid is read
        let snap = ElementSnapshot(role: "AXButton", name: "Send", frame: [0, 0, 10, 10], enabled: true, pid: 1)
        // No target app and the screen is not shared: no element command runs, in any mode
        // (Guide refuses it before looking).
        for mode in InputMode.allCases {
            let out = Executor(mode: mode).executeElement(.pressElement(n: 1), node: node, expected: snap, mapping: nil)
            #expect(!out.ok && out.error == (mode == .guide ? Executor.guideRefusal : "no_target_app") && out.planned.isEmpty)
        }
        // The element belongs to another process than the target: refused before any AX read or action.
        let finder = Executor(mode: .drive, targetApp: "com.apple.finder")
        if Apps.find("com.apple.finder") != nil {
            let out = finder.executeElement(.pressElement(n: 1), node: node, expected: snap, mapping: nil)
            #expect(!out.ok && out.error == "off_target_element" && finder.postedCount == 0)
        }
        // Element lines never run through the pixel path.
        let out = Executor(mode: .dryRun).execute(.pressElement(n: 1), mapping: nil)
        #expect(!out.ok && out.error?.hasPrefix("bad_command") == true)
    }

    @Test func aTurnsWholeBatchKeepsTheTableItWasWrittenAgainst() {
        // A turn writes up to 20 element lines against one table, and a press
        // that changes the screen (a calculator key) publishes a new table,
        // sometimes two. The first table must still be there for the last line.
        var store = ElementTableStore<Int>(capacity: ClientSession.tablesKept)
        let first = store.add([])
        for _ in 0..<(2 * 20) { _ = store.add([]) }
        #expect(store.order.contains(first))
    }

    @Test func wholeScreenElementCommandsNeverTouchFlickItselfOrAnElementThatIsGone() {
        let own = ProcessInfo.processInfo.processIdentifier
        let e = Executor(mode: .dryRun)
        e.screenElements = true  // the session shares the whole screen
        // An element of this process (Flick's own windows) is never acted on.
        let mine = ElementSnapshot(role: "AXButton", name: "Send", frame: [0, 0, 10, 10], enabled: true, pid: own)
        let flick = e.executeElement(.pressElement(n: 1), node: AXNode.application(pid: own), expected: mine, mapping: nil)
        #expect(!flick.ok && flick.error == "off_target_element")
        // The table listed it from one process and the handle is in another: refused before any AX read.
        let other = ElementSnapshot(role: "AXButton", name: "Send", frame: [0, 0, 10, 10], enabled: true, pid: 1)
        let mixed = e.executeElement(.pressElement(n: 1), node: AXNode.application(pid: own), expected: other, mapping: nil)
        #expect(!mixed.ok && mixed.error == "off_target_element")
        // Gone since the table was read (launchd has nothing to read): stale, and nothing is posted.
        let gone = e.executeElement(.pressElement(n: 1), node: AXNode.application(pid: 1), expected: other, mapping: nil)
        #expect(!gone.ok && gone.error == "stale_target" && e.postedCount == 0)
        // Guide never acts, here either.
        let guide = Executor(mode: .guide)
        guide.screenElements = true
        #expect(guide.executeElement(.pressElement(n: 1), node: AXNode.application(pid: 1), expected: other, mapping: nil).error
            == Executor.guideRefusal)
    }

    @Test func driveTypeIntoElementNeverSendsKeysToAnotherApp() {
        // A field that takes AX focus but rejects AX text (web views, Electron),
        // while another app (pid 999) stays frontmost: no key event may be posted.
        let poster = RecordingPoster()
        let e = Executor(mode: .drive, targetApp: "FixtureApp", poster: poster)
        e.frontmostPID = { 999 }
        e.frontmostWait = 0.05
        e.boundTarget = { ProcessIdentity(pid: 42, startSec: 1, startUsec: 0) }
        e.targetAlive = { _ in true }
        var clicks = 0
        let out = e.typeIntoElement("Jev", pid: 42, mapping: nil, focus: { true }, axInsert: { nil },
                                    clickCenter: { clicks += 1; return ExecOutcome(ok: true, via: "stub-click") })
        #expect(!out.ok && out.error == "off_target_element")
        #expect(clicks == 1)  // it tried to bring the target forward first
        #expect(poster.log.isEmpty && e.postedCount == 0)
        // A refused click (e.g. another window covers the field) also posts no keys.
        let blocked = e.typeIntoElement("Jev", pid: 42, mapping: nil, focus: { false }, axInsert: { nil },
                                        clickCenter: { ExecOutcome(ok: false, error: "off_target_window: blocked", via: "none") })
        #expect(blocked.error == "off_target_window: blocked" && poster.log.isEmpty)
        // Once the target is frontmost the key fallback runs (recorded here, not posted).
        e.frontmostPID = { 42 }
        let typed = e.typeIntoElement("Jev", pid: 42, mapping: nil, focus: { true }, axInsert: { nil },
                                      clickCenter: { Issue.record("no click needed"); return ExecOutcome(ok: true, via: "x") })
        #expect(typed.ok && poster.log.contains { $0.0.kind == .unicode && $0.0.text == "Jev" })
    }

    /// Private Drive: HID keys land on the frontmost app, so a focus change
    /// between key events or typed chunks must stop the typing there.
    func privateDrive(front: @escaping () -> pid_t?, alive: @escaping (ProcessIdentity) -> Bool = { _ in true })
        -> (Executor, RecordingPoster) {
        let poster = RecordingPoster()
        let e = Executor(mode: .drive, targetApp: "FixtureApp", poster: poster)
        e.frontmostPID = front
        e.frontmostWait = 0
        e.boundTarget = { ProcessIdentity(pid: 42, startSec: 1, startUsec: 0) }
        e.targetAlive = alive
        return (e, poster)
    }

    @Test func privateDriveTypesNothingWhenTheSharedAppIsNotInFront() {
        let (e, poster) = privateDrive(front: { 999 })
        for cmd in [Command.type(text: "my secret"), .press(keys: ["cmd", "v"]), .press(keys: ["return"])] {
            let out = e.execute(cmd, mapping: nil)
            #expect(!out.ok && out.error == Executor.keysOffTarget && out.via == "none")
        }
        #expect(poster.log.isEmpty && e.postedCount == 0)
        // A process that took the bound one's place (same pid, restarted) is not the target either.
        let (r, rec) = privateDrive(front: { 42 }, alive: { _ in false })
        #expect(r.execute(.type(text: "x"), mapping: nil).error == Executor.keysOffTarget && rec.log.isEmpty)
    }

    /// cmd+l on a busy page: the page keeps the keyboard for a while, or for good.
    @Test func addressBarShortcutWaitsForTheAddressField() {
        var reads = 0
        func browser(_ focused: @escaping () -> Bool) -> Executor {
            let e = Executor(mode: .drive, poster: RecordingPoster())
            e.activeBrowser = { URL(fileURLWithPath: "/Applications/FixtureBrowser.app") }
            e.frontmostPID = { 42 }
            e.addressFieldFocused = { _ in reads += 1; return focused() }
            e.addressFieldWait = 0.1
            return e
        }
        #expect(browser { reads >= 3 }.execute(.press(keys: ["cmd", "l"]), mapping: nil).ok && reads == 3)
        let out = browser { false }.execute(.press(keys: ["cmd", "l"]), mapping: nil)
        #expect(!out.ok && out.error == Executor.addressBarMissed)
        // Any other key, and cmd+l in an app that is no browser, waits for nothing.
        reads = 0
        #expect(browser { false }.execute(.press(keys: ["cmd", "t"]), mapping: nil).ok)
        let notes = browser { false }
        notes.activeBrowser = { nil }
        #expect(notes.execute(.press(keys: ["cmd", "l"]), mapping: nil).ok && reads == 0)
    }

    @Test func anAddressFieldIsTheBrowsersOwnNotThePages() {
        #expect(Executor.isAddressField(role: "AXTextField", above: ["AXGroup", "AXToolbar", "AXWindow"]))
        #expect(!Executor.isAddressField(role: "AXTextField", above: ["AXGroup", "AXWebArea", "AXGroup", "AXWindow"]))
        #expect(!Executor.isAddressField(role: "AXWebArea", above: ["AXGroup", "AXWindow"]))
        #expect(!Executor.isAddressField(role: "AXTextArea", above: ["AXWindow"]))
    }

    @Test func driveRefusesKeysWhileFlickHasKeyboardFocus() {
        let poster = RecordingPoster()
        let e = Executor(mode: .drive, targetApp: nil, poster: poster)
        e.frontmostPID = { 42 }  // a nonactivating panel can still own the keyboard
        e.ownsKeyboard = { true }
        for command in [Command.press(keys: ["cmd", "a"]), .type(text: "hello")] {
            let result = e.execute(command, mapping: nil)
            #expect(!result.ok && result.error?.hasPrefix("no_target_app:") == true)
            #expect(poster.log.isEmpty && e.held.isEmpty)
        }
        e.ownsKeyboard = { false }
        #expect(e.execute(.press(keys: ["cmd", "a"]), mapping: nil).ok)
        #expect(!poster.log.isEmpty)
    }

    @Test func driveReleasesModifiersWhenFlickTakesFocusDuringAChord() {
        let poster = RecordingPoster()
        let e = Executor(mode: .drive, targetApp: nil, poster: poster)
        e.ownsKeyboard = { !poster.log.isEmpty }
        let result = e.execute(.press(keys: ["cmd", "a"]), mapping: nil)
        #expect(result.error == Executor.keyboardInFlick)
        #expect(poster.log.map { $0.0.kind } == [.keyDown, .keyUp])
        #expect(poster.log.allSatisfy { $0.0.key == "cmd" } && e.held.isEmpty)
    }

    @Test func privateDriveStopsTypingWhenFocusMovesBetweenChunks() {
        // In front for the first two checks, then another app comes forward.
        var checks = 0
        let (e, poster) = privateDrive(front: { checks += 1; return checks <= 2 ? 42 : 999 })
        let long = String(repeating: "abcdefghij", count: 40)  // several unicode chunks
        let out = e.execute(.type(text: long), mapping: nil)
        #expect(!out.ok && out.error == Executor.targetChanged && out.via == "pid-events")
        let typed = poster.log.filter { $0.0.kind == .unicode }.compactMap(\.0.text).joined()
        #expect(!typed.isEmpty && typed.count < long.count && long.hasPrefix(typed))
    }

    @Test func privateDriveReleasesHeldKeysWhenTheTargetLeaves() {
        // cmd goes down while the target is in front; before the next key it is not.
        var checks = 0
        let (e, poster) = privateDrive(front: { checks += 1; return checks <= 2 ? 42 : 999 })
        let out = e.execute(.press(keys: ["cmd", "shift", "t"]), mapping: nil)
        #expect(!out.ok && out.error == Executor.targetChanged)
        let downs = poster.log.filter { $0.0.kind == .keyDown }.compactMap(\.0.key)
        let ups = poster.log.filter { $0.0.kind == .keyUp }.compactMap(\.0.key)
        #expect(downs == ["cmd"])
        #expect(ups.contains("cmd") && e.held.isEmpty)  // released, nothing left down
        #expect(!downs.contains("t"))
    }

    /// A line as the model writes it, through the parser: a chord only counts
    /// if its key names can be written at all.
    func line(_ text: String) -> Command {
        guard case .command(let c)? = CommandParser.parse(text)?.result else {
            Issue.record("did not parse: \(text)")
            return .wait(ms: 0)
        }
        return c
    }

    func executor(_ mode: InputMode) -> (Executor, RecordingPoster) {
        let poster = RecordingPoster()
        let e = Executor(mode: mode, targetApp: "FixtureApp", poster: poster)
        e.frontmostPID = { 42 }
        e.frontmostWait = 0
        e.boundTarget = { ProcessIdentity(pid: 42, startSec: 1, startUsec: 0) }
        e.targetAlive = { _ in true }
        e.restrictClicksToTarget = mode == .drive
        return (e, poster)
    }

    /// Lock, log out and Force Quit chords reach loginwindow even when posted
    /// to one process (control+cmd+q to a single pid locked a Mac): refused
    /// before anything is posted, in every acting mode.
    @Test(arguments: ["press ctrl+cmd+q", "press cmd+option+escape", "press cmd+shift+q", "press cmd+option+shift+q",
                      "press rightcmd+ctrl+q", "press command+control+Q", "press cmd+opt+esc", "press fn+ctrl+cmd+q",
                      "press cmd+option+shift+escape"])
    func sessionChordsAreNeverPosted(text: String) {
        for (mode, appOnly) in [(InputMode.drive, true), (.drive, false)] {
            let (e, poster) = executor(mode)
            e.restrictClicksToTarget = appOnly
            let out = e.execute(line(text), mapping: nil)
            #expect(!out.ok && out.error == Executor.sessionChordRefused, "\(mode) \(text)")
            #expect(poster.log.isEmpty)
        }
    }

    /// Where keys go only to the shared app, system shortcuts are refused
    /// too, without relying on a live check that posting to a process keeps
    /// them from the system. Whole-screen Drive still sends them.
    @Test(arguments: ["press cmd+space", "press cmd+option+space", "press cmd+tab", "press cmd+shift+tab",
                      "press cmd+shift+3", "press cmd+shift+4", "press cmd+shift+5", "press cmd+ctrl+shift+3",
                      "press ctrl+shift+cmd+5", "press cmd+option+d", "press cmd+f5", "press option+cmd+f5",
                      "press ctrl+f2", "press ctrl+f3", "press ctrl+f8", "press fn+ctrl+f2", "press rightcmd+space"])
    func systemShortcutsStayOutOfTheSharedApp(text: String) {
        for mode in [InputMode.drive] {
            let (e, poster) = executor(mode)
            let out = e.execute(line(text), mapping: nil)
            #expect(!out.ok && out.error == Executor.appOnlyChordRefused, "\(mode) \(text)")
            #expect(poster.log.isEmpty)
        }
        let (whole, poster) = executor(.drive)
        whole.restrictClicksToTarget = false  // the whole screen is shared
        #expect(whole.execute(line(text), mapping: nil).ok, "\(text)")
        #expect(poster.log.contains { $0.0.kind == .keyDown })
    }

    @Test func aSessionChordBuiltFromHeldKeysIsStoppedBeforeItsLastKey() {
        let (e, poster) = privateDrive(front: { 42 })
        #expect(e.execute(.hold(key: "control"), mapping: nil).ok)
        #expect(e.execute(.hold(key: "cmd"), mapping: nil).ok)
        let out = e.execute(.press(keys: ["q"]), mapping: nil)
        #expect(!out.ok && out.error == Executor.sessionChordRefused)
        #expect(!poster.log.contains { $0.0.kind == .keyDown && $0.0.key == "q" })
        // Holding the last key instead of pressing it is stopped at posting time.
        let held = e.execute(.hold(key: "q"), mapping: nil)
        #expect(!held.ok && held.error == Executor.sessionChordRefused)
        #expect(!poster.log.contains { $0.0.kind == .keyDown && $0.0.key == "q" })
    }

    /// Text typed while cmd or control is held goes out with their flags, so
    /// `type "q"` after `hold control` and `hold cmd` would lock the Mac.
    @Test func textIsNotTypedWhileCmdOrControlIsHeld() {
        for (mode, appOnly) in [(InputMode.drive, true), (.drive, false)] {
            for mods in [["control", "cmd"], ["cmd"], ["rightcontrol"]] {
                let (e, poster) = executor(mode)
                e.restrictClicksToTarget = appOnly
                for m in mods { #expect(e.execute(.hold(key: m), mapping: nil).ok) }
                let out = e.execute(line("type \"q\""), mapping: nil)
                #expect(!out.ok && out.error == Executor.modifiedTypeRefused, "\(mode) \(mods)")
                #expect(!poster.log.contains { $0.0.kind == .unicode })
            }
        }
        // Shift is only capitals: typing goes on.
        let (e, poster) = privateDrive(front: { 42 })
        #expect(e.execute(.hold(key: "shift"), mapping: nil).ok)
        #expect(e.execute(.type(text: "q"), mapping: nil).ok)
        #expect(poster.log.contains { $0.0.kind == .unicode })
    }

    @Test func aTypedChunkWithShortcutFlagsIsNeverPosted() throws {
        for mode in [InputMode.drive] {
            let (e, poster) = executor(mode)
            for mods in [["control", "cmd"], ["cmd"], ["control"]] {
                #expect(throws: Executor.RefusedKeys.self) {
                    try e.postAll([OSEvent(.unicode, flags: Keys.flags(for: mods), text: "q")], to: .process(42))
                }
            }
            #expect(poster.log.isEmpty)
            try e.postAll([OSEvent(.unicode, flags: Keys.flags(for: ["shift"]), text: "Q")], to: .process(42))
            #expect(poster.log.count == 1)
        }
    }

    @Test func ordinaryChordsStillRun() {
        let (e, _) = privateDrive(front: { 42 })
        for keys in [["cmd", "q"], ["cmd", "w"], ["control", "q"], ["cmd", "shift", "t"], ["escape"], ["cmd", "v"],
                     ["cmd", "shift", "6"], ["control", "space"], ["f5"]] {
            #expect(e.execute(.press(keys: keys), mapping: nil).ok, "\(keys)")
        }
    }

    @Test func privateDriveTypesWhileTheSharedAppStaysInFront() {
        let (e, poster) = privateDrive(front: { 42 })
        let out = e.execute(.type(text: "hello"), mapping: nil)
        #expect(out.ok && out.via == "pid-events")  // keys to the app's process, not HID
        #expect(poster.log.contains { $0.0.kind == .unicode && $0.0.text == "hello" })
        // Keys go to the shared app's process, never the HID stream: a panel
        // that takes keyboard focus (Spotlight, the emoji picker) or a system
        // shortcut (a screenshot) never gets them.
        #expect(poster.log.allSatisfy { $0.1 == .process(42) })
    }

    @Test func privateDriveSendsShortcutsToTheSharedAppOnly() {
        let (e, poster) = privateDrive(front: { 42 })
        for keys in [["cmd", "v"], ["cmd", "shift", "t"], ["control", "a"]] {
            #expect(e.execute(.press(keys: keys), mapping: nil).ok)
        }
        #expect(!poster.log.isEmpty && poster.log.allSatisfy { $0.1 == .process(42) })
    }

    @Test func privateDriveReleasesHeldKeysWhereTheyWentDown() {
        var front: pid_t = 42
        let (e, poster) = privateDrive(front: { front })
        #expect(e.execute(.hold(key: "shift"), mapping: nil).ok)
        #expect(e.held.keys == ["shift"])
        // Another app comes forward before the next key: nothing is typed,
        // and the shift an earlier line held goes up in the shared app.
        front = 999
        let out = e.execute(.type(text: "x"), mapping: nil)
        #expect(!out.ok && out.error == Executor.keysOffTarget)
        #expect(e.held.isEmpty)
        #expect(!poster.log.contains { $0.0.kind == .unicode })
        #expect(poster.log.contains { $0.0.kind == .keyUp && $0.0.key == "shift" && $0.1 == .process(42) })
        #expect(poster.log.allSatisfy { $0.1 == .process(42) })
    }

    @Test func wholeScreenDriveKeepsTypingIntoWhateverIsInFront() {
        let (e, poster) = privateDrive(front: { 999 })
        e.restrictClicksToTarget = false  // the whole screen is shared
        #expect(e.execute(.type(text: "hello"), mapping: nil).ok)
        #expect(poster.log.contains { $0.0.kind == .unicode })
    }

    @Test func fastPathLineNeverFallsBackToAClickAtTheCentre() {
        // `ax_only` (the brain's fast safety path): a field that refuses AX
        // focus is refused, with nothing clicked or typed, in every mode.
        for mode in [InputMode.drive] {
            let poster = RecordingPoster()
            let e = Executor(mode: mode, targetApp: "FixtureApp", poster: poster)
            e.frontmostPID = { 42 }
            let out = e.typeIntoElement("Jev", pid: 42, mapping: nil, focus: { false }, axOnly: true, axInsert: { nil },
                                        clickCenter: { Issue.record("no click on a fast line"); return ExecOutcome(ok: true, via: "x") })
            #expect(!out.ok && out.error == "ax_focus_failed")
            #expect(poster.log.isEmpty && e.postedCount == 0)
        }
        // Drive mode with the target not frontmost would need a click to bring it forward: refused too.
        let poster = RecordingPoster()
        let e = Executor(mode: .drive, targetApp: "FixtureApp", poster: poster)
        e.frontmostPID = { 999 }
        let out = e.typeIntoElement("Jev", pid: 42, mapping: nil, focus: { true }, axOnly: true, axInsert: { nil },
                                    clickCenter: { Issue.record("no click on a fast line"); return ExecOutcome(ok: true, via: "x") })
        #expect(!out.ok && out.error == "ax_focus_failed" && poster.log.isEmpty)
        // Without the flag (the normal path) the click fallback is unchanged.
        var clicks = 0
        let normal = Executor(mode: .drive, targetApp: "FixtureApp", poster: RecordingPoster())
        normal.frontmostPID = { 42 }
        _ = normal.typeIntoElement("Jev", pid: 42, mapping: nil, focus: { false }, axInsert: { nil },
                                   clickCenter: { clicks += 1; return ExecOutcome(ok: false, error: "stub", via: "none") })
        #expect(clicks == 1)
        // The wire field decodes.
        let wire = try? JSONDecoder().decode(WireCommand.self, from: Data(#"{"cmd_id":"c","line":"press #1","ax_only":true}"#.utf8))
        #expect(wire?.ax_only == true)
    }

    @Test func dryRunSessionChecksElementsAgainstItsTarget() {
        var config = SessionConfig()
        config.targetApp = "FixtureApp"
        let s = ClientSession(config: config)
        #expect(s.backend(for: WireCommand(cmdID: "c", line: "press #1", mode: "dry-run"))?.targetApp == "FixtureApp")
    }

    @Test func failedChordReleasesPostedModifier() {
        final class FailingPoster: EventPoster {
            var sent = [OSEvent]()
            func post(_ e: OSEvent, to target: PostTarget) throws {
                if e.key == "a" { throw PostError.noPostAccess }
                sent.append(e)
            }
        }
        let poster = FailingPoster()
        let ex = Executor(mode: .drive, poster: poster)
        #expect(!ex.execute(.press(keys: ["cmd", "a"]), mapping: nil).ok)
        #expect(poster.sent.map(\.kind) == [.keyDown, .keyUp])
        #expect(ex.held.isEmpty)
    }

    /// New defaults: Drive (acting), the whole screen, confirmations on.
    @Test func sessionDefaultsAreDriveScreenAndConfirm() {
        let c = SessionConfig()
        #expect(c.mode == .drive && c.driveConsent && c.captureMode == .screen && c.confirmations)
        #expect(!c.isPrivate && c.interruptsOnInput)  // your own input stops Drive
        var priv = SessionConfig()
        priv.targetApp = "FixtureApp"
        #expect(!priv.isPrivate)  // a target app alone is not Private mode
        priv.captureMode = .app
        #expect(priv.isPrivate)
        #expect(ClientSession(config: c).executor.restrictClicksToTarget == false)
        #expect(ClientSession(config: priv).executor.restrictClicksToTarget == true)
        var screenWithTarget = c
        screenWithTarget.targetApp = "FixtureApp"
        #expect(ClientSession(config: screenWithTarget).executor.restrictClicksToTarget == false)
        var drive = c
        drive.mode = .drive
        #expect(drive.interruptsOnInput)  // Drive and Dry-run still stop when you touch the mouse
        drive.mode = .dryRun
        #expect(drive.interruptsOnInput)
    }

    /// Screen mode: drive clicks are not limited to the target's windows
    /// (the agent may act on any window). Recording poster: nothing is posted.
    @Test func driveOnTheWholeScreenMayClickAnyWindow() {
        let poster = RecordingPoster()
        let ex = Executor(mode: .drive, targetApp: "FixtureApp", poster: poster)
        ex.restrictClicksToTarget = false
        ex.windowStack = { [StackedWindow(x: 120, y: 120, w: 60, h: 40, isTarget: false, owner: "Mail"),
                            StackedWindow(x: 100, y: 100, w: 200, h: 100, isTarget: true)] }
        let m = Mapping(shotW: 1000, shotH: 1000, display: DisplayGeometry(id: 1, x: 0, y: 0, widthPt: 1000, heightPt: 1000, scale: 1))
        let other = ex.execute(.click(x: 150, y: 150, button: .left, count: 1), mapping: m)  // on Mail's window
        #expect(other.ok && other.via == "hid-events")
        let gap = ex.execute(.click(x: 700, y: 700, button: .left, count: 1), mapping: m)  // the desktop
        #expect(gap.ok)
        #expect(poster.log.allSatisfy { $0.1 == .system })
    }

    @Test func privateDragNeedsBothEndpointsToReachTheBoundProcess() {
        let poster = RecordingPoster()
        let ex = Executor(mode: .drive, targetApp: "FixtureApp", poster: poster)
        ex.boundTarget = { ProcessIdentity(pid: 42, startSec: 1, startUsec: 0) }
        ex.targetAlive = { _ in true }
        ex.frontmostPID = { 42 }
        ex.windowStack = { [StackedWindow(x: 0, y: 0, w: 600, h: 600, isTarget: false),
                            StackedWindow(x: 100, y: 100, w: 200, h: 100, isTarget: true)] }
        let m = Mapping(shotW: 600, shotH: 600, display: DisplayGeometry(id: 1, x: 0, y: 0, widthPt: 600, heightPt: 600, scale: 1))
        let drag = Command.drag(x1: 120, y1: 120, x2: 220, y2: 120)
        ex.hitCheck = { _, point in point.x < 200 }
        #expect(!ex.execute(drag, mapping: m).ok)
        ex.hitCheck = { pid, _ in pid == 42 }
        #expect(!ex.execute(.click(x: 350, y: 150, button: .left, count: 1), mapping: m).ok)
        ex.frontmostPID = { 43 }
        #expect(!ex.execute(drag, mapping: m).ok)
        ex.frontmostPID = { 42 }
        ex.targetAlive = { _ in false }
        #expect(!ex.execute(drag, mapping: m).ok)
        #expect(poster.log.isEmpty)
        ex.targetAlive = { _ in true }
        #expect(ex.execute(drag, mapping: m).ok)
        #expect(!poster.log.isEmpty)
    }

    /// Drive mode posts HID events, which land on whatever is under the
    /// point: in Private mode, a press off the target's windows posts nothing
    /// and returns an error line the planner can act on.
    @Test func driveRefusesPressesOffTheTargetWindows() {
        let poster = RecordingPoster()
        let ex = Executor(mode: .drive, targetApp: "FixtureApp", poster: poster)
        ex.windowStack = { [StackedWindow(x: 100, y: 100, w: 200, h: 100, isTarget: true),
                            StackedWindow(x: 400, y: 100, w: 100, h: 100, isTarget: true)] }
        ex.pointerLocation = { (350, 150) }
        ex.glide = false  // the events of the click itself (DriveGlideTests covers the glide)
        let m = Mapping(shotW: 1000, shotH: 1000, display: DisplayGeometry(id: 1, x: 0, y: 0, widthPt: 1000, heightPt: 1000, scale: 1))

        let gap = ex.execute(.click(x: 350, y: 150, button: .left, count: 1), mapping: m)
        #expect(!gap.ok && gap.error?.hasPrefix("off_target_window: ") == true && gap.error!.contains("FixtureApp"))
        #expect(!ex.execute(.click(x: 96, y: 150, button: .left, count: 1), mapping: m).ok)  // padding
        #expect(!ex.execute(.holdMouse(button: .left), mapping: m).ok)  // at the pointer, in the gap
        #expect(poster.log.isEmpty && ex.held.isEmpty)

        let hit = ex.execute(.click(x: 150, y: 150, button: .left, count: 1), mapping: m)
        #expect(hit.ok && hit.via == "hid-events")
        #expect(poster.log.map(\.0.kind) == [.mouseMove, .mouseDown, .mouseUp])
        // Typing has no point: no window check, only that the target is in front.
        ex.boundTarget = { ProcessIdentity(pid: 42, startSec: 1, startUsec: 0) }
        ex.targetAlive = { _ in true }
        ex.frontmostPID = { 42 }
        #expect(ex.execute(.press(keys: ["a"]), mapping: m).ok)

        // Another app's window on top of the target's: the visible part
        // posts, the covered part posts nothing.
        ex.windowStack = { [StackedWindow(x: 120, y: 120, w: 60, h: 40, isTarget: false),
                            StackedWindow(x: 100, y: 100, w: 200, h: 100, isTarget: true)] }
        poster.clear()
        let covered = ex.execute(.click(x: 150, y: 150, button: .left, count: 1), mapping: m)
        #expect(!covered.ok && covered.error == "off_target_window: blocked by another app's window")
        #expect(poster.log.isEmpty)
        #expect(ex.execute(.click(x: 250, y: 150, button: .left, count: 1), mapping: m).ok)

        // Target app gone: nothing is pressed.
        ex.windowStack = { nil }
        #expect(ex.execute(.click(x: 150, y: 150, button: .left, count: 1), mapping: m).error == "no_target_app")
        // Without a target app (whole display) there is nothing to check.
        let free = Executor(mode: .drive, poster: RecordingPoster())
        free.windowStack = { [] }
        #expect(free.execute(.click(x: 350, y: 150, button: .left, count: 1), mapping: m).ok)
    }

    /// One CGWindowListCopyWindowInfo row.
    func row(_ pid: Int32, layer: Int, _ x: CGFloat, _ y: CGFloat, _ w: CGFloat, _ h: CGFloat,
             alpha: Double = 1, number: Int = 0, name: String? = nil) -> [String: Any] {
        var r: [String: Any] = [kCGWindowOwnerPID as String: NSNumber(value: pid), kCGWindowLayer as String: NSNumber(value: layer),
         kCGWindowAlpha as String: NSNumber(value: alpha), kCGWindowNumber as String: NSNumber(value: number),
         kCGWindowBounds as String: ["X": x, "Y": y, "Width": w, "Height": h] as [String: CGFloat]]
        if let name { r[kCGWindowOwnerName as String] = name }
        return r
    }

    /// Live, macOS 27: the Dock owns a window as large as the display, clear
    /// outside the Dock, and every Private Drive click was refused as "Blocked
    /// by Dock". The Dock blocks only where it is.
    @Test func theDockBlocksOnlyWhereItIs() {
        let target: Int32 = 500, dockPID: Int32 = 90
        // A 1470 x 956 display, the Dock 75 pt tall along the bottom (AppKit frames).
        let screens = [(frame: CGRect(x: 0, y: 0, width: 1470, height: 956),
                        visible: CGRect(x: 0, y: 75, width: 1470, height: 848))]
        let dock = Executor.dockArea(screens: screens, primaryHeight: 956)
        #expect(dock == [CGRect(x: 0, y: 881, width: 1470, height: 75)])
        let info = [row(dockPID, layer: 20, 0, 0, 1470, 956, name: "Dock"), row(target, layer: 0, 80, 60, 1280, 820)]
        let stack = Executor.clickStack(info, target: target, own: 700, ownClickThrough: [], dock: dock)
        func refused(_ x: Double, _ y: Double) -> Bool {
            CaptureSource.offWindow([OSEvent(.mouseDown, x: x, y: y)], stack: stack, pointer: (0, 0)) != nil
        }
        #expect(!refused(861, 569))  // a video link in the middle of the page
        #expect(refused(400, 900))  // on the Dock itself
        // Without the Dock's real area (older callers) the row counts whole, as before.
        let whole = Executor.clickStack(info, target: target, own: 700, ownClickThrough: [])
        #expect(CaptureSource.offWindow([OSEvent(.mouseDown, x: 861, y: 569)], stack: whole, pointer: (0, 0)) != nil)
        // An auto-hidden Dock: a strip of a few points where it pops up.
        let hidden = Executor.dockArea(screens: [(frame: CGRect(x: 0, y: 0, width: 1470, height: 956),
                                                  visible: CGRect(x: 0, y: 4, width: 1470, height: 919))], primaryHeight: 956)
        #expect(hidden == [CGRect(x: 0, y: 952, width: 1470, height: 4)])
    }

    /// Review: "keep scrolling" scrolled wherever the pointer had been left
    /// (the Dock, the menu bar, another window). The client now reports the
    /// front app's front window, cut to the visible screen, so the brain
    /// scrolls at the pointer only inside it.
    @Test func theFrontWindowIsReportedCutToTheVisibleScreen() {
        let chrome: Int32 = 500, other: Int32 = 600, own: Int32 = 700
        // Visible area of a 1470 x 956 display: below the 33 pt menu bar, above a 75 pt Dock.
        let visible = [CGRect(x: 0, y: 33, width: 1470, height: 848)]
        let info = [row(own, layer: 25, 435, 0, 600, 740),  // Flick's own panel
                    row(chrome, layer: 3, 100, 100, 300, 200),  // a floating palette: not the window
                    row(chrome, layer: 0, 80, 20, 20, 20),  // a sliver
                    row(chrome, layer: 0, 80, 10, 1280, 940),  // under the menu bar and over the Dock
                    row(other, layer: 0, 0, 0, 1470, 956)]
        func front(_ pid: Int32?, target: Bool = false, targetPID: Int32? = nil) -> [Double]? {
            ClientSession.frontWindow(info, pid: pid, own: own, hasTarget: target, targetPID: targetPID, visible: visible)
        }
        #expect(front(chrome) == [80, 33, 1280, 848])
        #expect(front(own) == nil, "never Flick's own window")
        #expect(front(nil) == nil)
        #expect(front(other, target: true, targetPID: chrome) == nil, "Private mode: only the shared app's")
        #expect(front(chrome, target: true, targetPID: chrome) == [80, 33, 1280, 848])
        #expect(front(800) == nil, "no window on screen")
    }

    /// Live: "keep scrolling" scrolled once, then the next scroll at the same
    /// point was refused as "Blocked by Window Server": the pointer, which the
    /// first scroll had left there, is a Window Server window named "Cursor".
    @Test func thePointerNeverBlocksItsOwnNextAction() {
        let target: Int32 = 500, server: Int32 = 614
        var cursor = row(server, layer: 2_147_483_630, 715, 465, 28, 40, name: "Window Server")
        cursor[kCGWindowName as String] = "Cursor"
        let info = [cursor, row(target, layer: 0, 80, 60, 1280, 820)]
        let stack = Executor.clickStack(info, target: target, own: 700, ownClickThrough: [])
        #expect(CaptureSource.offWindow([OSEvent(.mouseDown, x: 720, y: 473)], stack: stack, pointer: (0, 0)) == nil)
        // Other Window Server windows, such as the menu bar, still block.
        var bar = row(server, layer: 24, 0, 0, 1470, 33, name: "Window Server")
        bar[kCGWindowName as String] = "Menubar"
        let barStack = Executor.clickStack([bar, row(target, layer: 0, 0, 0, 1470, 900)], target: target, own: 700,
                                           ownClickThrough: [])
        #expect(CaptureSource.offWindow([OSEvent(.mouseDown, x: 300, y: 10)], stack: barStack, pointer: (0, 0)) != nil)
    }

    /// Every layer counts: a floating panel, banner, Dock or menu from
    /// another app over the target takes the click, so the point is refused.
    @Test func clickStackCountsWindowsOnEveryLayer() {
        let target: Int32 = 500, other: Int32 = 600, own: Int32 = 700
        func refused(_ info: [[String: Any]], _ x: Double, _ y: Double,
                     clickThrough: Set<Int> = []) -> Bool {
            let stack = Executor.clickStack(info, target: target, own: own, ownClickThrough: clickThrough)
            return CaptureSource.offWindow([OSEvent(.mouseDown, x: x, y: y)], stack: stack, pointer: (0, 0)) != nil
        }
        let base = row(target, layer: 0, 100, 100, 400, 300)

        // Floating panel (layer 3) from another pid over the target.
        let panel = [row(other, layer: 3, 150, 150, 100, 80), base]
        #expect(refused(panel, 200, 200))
        #expect(!refused(panel, 400, 300))
        // Notification banner (layer 23), Dock (layer 20), another app's menu (layer 101).
        #expect(refused([row(other, layer: 23, 300, 100, 200, 60), base], 350, 120))
        #expect(refused([row(other, layer: 20, 0, 350, 800, 80), base], 200, 380))
        #expect(refused([row(other, layer: 101, 120, 120, 150, 200), base], 130, 130))
        // A transparent (alpha 0) window from another app does not block.
        #expect(!refused([row(other, layer: 3, 150, 150, 100, 80, alpha: 0), base], 200, 200))

        // The target's own menu or popover above its window passes, and so
        // does the part of it that hangs off the window.
        let menu = [row(target, layer: 101, 450, 150, 150, 200), base]
        #expect(!refused(menu, 470, 200))
        #expect(!refused(menu, 550, 300))
        // Below the target's menu, another app's window still refuses outside it.
        #expect(refused([row(target, layer: 101, 450, 150, 150, 200), row(other, layer: 0, 0, 0, 800, 600), base], 300, 300))

        // Flick's own windows: skipped only when they ignore mouse events.
        let overlay = [row(own, layer: 1000, 0, 0, 800, 600, number: 42), base]
        #expect(!refused(overlay, 200, 200, clickThrough: [42]))
        #expect(refused(overlay, 200, 200))
        #expect(refused(overlay, 200, 200, clickThrough: [41]))
        // A window number in the click-through set but owned by another app still blocks.
        #expect(refused([row(other, layer: 3, 150, 150, 100, 80, number: 42), base], 200, 200, clickThrough: [42]))
        // Nothing under the point (desktop): refused.
        #expect(refused([base], 50, 50))
    }

    /// Flick's own pill is never a cover and never the click's target: the
    /// stack ignores it, it lets Flick's input through while Flick posts,
    /// and the click waits for the frame that switches it.
    @Test func flicksOwnPillNeverTakesFlicksClick() {
        let base = row(500, layer: 0, 100, 100, 400, 300)
        let overlay = row(700, layer: 25, 0, 0, 800, 600, number: 42)
        let stack = Executor.clickStack([overlay, base], target: 500, own: 700, ownClickThrough: [42])
        #expect(CaptureSource.offWindow([OSEvent(.mouseDown, x: 200, y: 200)], stack: stack, pointer: (0, 0)) == nil)

        // The pill takes the mouse only under the real pointer, never while Flick posts.
        let pill = CGRect(x: 180, y: 180, width: 60, height: 40)
        #expect(StripPanel.takesMouse(pointer: CGPoint(x: 200, y: 200), hitRect: pill, flickPosting: false))
        #expect(!StripPanel.takesMouse(pointer: CGPoint(x: 200, y: 200), hitRect: pill, flickPosting: true))
        #expect(!StripPanel.takesMouse(pointer: CGPoint(x: 400, y: 400), hitRect: pill, flickPosting: false))

        // Live and under the point: the click waits for it.
        let source = "test-pill-\(UUID().uuidString)"
        OwnWindows.setTakingClicks([pill], source: source)
        OwnWindows.setLive(source, true)
        #expect(OwnWindows.takesClick(at: CGPoint(x: 200, y: 200)))
        #expect(!OwnWindows.takesClick(at: CGPoint(x: 300, y: 300)))
        #expect(!OwnWindows.waitClear(at: CGPoint(x: 200, y: 200), timeout: 0.02))
        OwnWindows.setLive(source, false)
        #expect(!OwnWindows.takesClick(at: CGPoint(x: 200, y: 200)) && OwnWindows.waitClear(at: CGPoint(x: 200, y: 200), timeout: 0))
        OwnWindows.setTakingClicks([], source: source)
        // The wait polls until the pill turns click-through.
        var polls = 0
        #expect(OwnWindows.waitClear(at: .zero, timeout: 1, takes: { _ in polls += 1; return polls < 3 }))
        #expect(polls == 3)

        // Through the executor: the mouse goes down only once the point is
        // clear; a pill that never clears refuses the click and posts no button.
        let poster = RecordingPoster()
        let ex = Executor(mode: .drive, targetApp: nil, poster: poster)
        ex.glide = false
        let m = Mapping(shotW: 1000, shotH: 1000, display: DisplayGeometry(id: 1, x: 0, y: 0, widthPt: 1000, heightPt: 1000, scale: 1))
        var asked: [CGPoint] = []
        ex.ownWindowClear = { asked.append($0); return true }
        #expect(ex.execute(.click(x: 200, y: 200, button: .left, count: 1), mapping: m).ok)
        let g = m.toGlobal(200, 200)  // frame pixels to global points (the pixel's centre)
        #expect(asked == [CGPoint(x: g.x, y: g.y)] && poster.log.contains { $0.0.kind == .mouseDown })
        poster.clear()
        ex.ownWindowClear = { _ in false }
        let refused = ex.execute(.click(x: 200, y: 200, button: .left, count: 1), mapping: m)
        #expect(!refused.ok && refused.error == Executor.ownWindowInTheWay)
        #expect(!poster.log.contains { $0.0.kind == .mouseDown || $0.0.kind == .mouseUp } && ex.held.isEmpty)
    }

    /// End to end through the executor: a floating panel from another pid
    /// on layer 3 over the target posts nothing.
    @Test func driveRefusesClicksUnderAnotherAppsFloatingPanel() {
        let poster = RecordingPoster()
        let ex = Executor(mode: .drive, targetApp: "FixtureApp", poster: poster)
        let info = [row(600, layer: 3, 150, 150, 100, 80, name: "Slack"), row(0, layer: 24, 0, 0, 1000, 24, name: "Window Server"),
                    row(500, layer: 0, 100, 100, 400, 300, name: "FixtureApp")]
        ex.windowStack = { Executor.clickStack(info, target: 500, own: 700, ownClickThrough: []) }
        let m = Mapping(shotW: 1000, shotH: 1000, display: DisplayGeometry(id: 1, x: 0, y: 0, widthPt: 1000, heightPt: 1000, scale: 1))

        // The brain gets a fixed line; only the local note names the app on top.
        let covered = ex.execute(.click(x: 200, y: 200, button: .left, count: 1), mapping: m)
        #expect(!covered.ok && covered.error == "off_target_window: blocked by another app's window")
        #expect(covered.localNote == "Blocked by Slack")
        #expect(!"\(covered.observedJSON)".contains("Slack"))
        // The menu bar belongs to the Window Server, not the target.
        let menuBar = ex.execute(.click(x: 40, y: 10, button: .left, count: 1), mapping: m)
        #expect(menuBar.error == "off_target_window: blocked by another app's window")
        #expect(menuBar.localNote == "Blocked by Window Server")
        // A gap (no window under the point) has no blocker and no note.
        let gap = ex.execute(.click(x: 700, y: 500, button: .left, count: 1), mapping: m)
        #expect(gap.error?.hasPrefix("off_target_window: ") == true && !gap.error!.contains("blocked by"))
        #expect(gap.localNote == nil)
        #expect(poster.log.isEmpty && ex.held.isEmpty)
        #expect(ex.execute(.click(x: 400, y: 300, button: .left, count: 1), mapping: m).ok)
    }

    /// The blocker is the first window under the point, and a window
    /// without an owner name still reads.
    @Test func offTargetNamesTheFirstWindowUnderThePoint() {
        let info = [row(600, layer: 3, 150, 150, 100, 80, name: "Slack"), row(601, layer: 0, 120, 120, 300, 200, name: "Mail"),
                    row(602, layer: 0, 400, 380, 50, 50), row(500, layer: 0, 100, 100, 400, 300, name: "FixtureApp")]
        func blocker(_ x: Double, _ y: Double) -> String? {
            let stack = Executor.clickStack(info, target: 500, own: 700, ownClickThrough: [])
            return CaptureSource.offTarget([OSEvent(.mouseDown, x: x, y: y)], stack: stack, pointer: (0, 0))?.blocker?.owner
        }
        #expect(blocker(200, 200) == "Slack")  // Slack's panel is above Mail
        #expect(blocker(300, 300) == "Mail")
        #expect(blocker(410, 390) == nil)  // a window with no owner name
        for owner in [nil, ""] as [String?] {
            let msg = Executor.offTarget(app: "FixtureApp", blocker: StackedWindow(x: 0, y: 0, w: 1, h: 1, isTarget: false, owner: owner))
            #expect(msg.error == "off_target_window: blocked by another app's window")
            #expect(msg.localNote == "Blocked by another window")
        }
    }

    /// The session logs the local note and never puts it in the result it
    /// sends: the result carries only `error` and `observed`.
    @MainActor @Test func localNoteIsLoggedNotSent() {
        let s = ClientSession(config: SessionConfig())
        var logged = [String]()
        s.events.log = { logged.append($0) }
        let cmd = WireCommand(cmdID: "c1", line: "click 1 1", frameSeq: nil, mode: "drive")
        var out = ExecOutcome(ok: false, error: "off_target_window: blocked by another app's window", via: "none")
        out.localNote = "Blocked by Slack"
        let wire = String(decoding: try! JSONEncoder().encode(s.commandResult(cmd, out)), as: UTF8.self)
        #expect(wire.contains("blocked by another app") && !wire.contains("Slack"))
        s.inFlight = cmd
        s.finish(cmd, out)
        #expect(logged.contains("cmd c1: Blocked by Slack"))
    }

    @Test func keychainInsertOnlyWhenMissing() {
        var inserts = 0
        func insert() -> OSStatus { inserts += 1; return errSecSuccess }
        #expect(!KeychainWrite.save(update: { errSecAuthFailed }, insert: insert))
        #expect(KeychainWrite.save(update: { errSecSuccess }, insert: insert))
        #expect(inserts == 0)
        #expect(KeychainWrite.save(update: { errSecItemNotFound }, insert: insert))
        #expect(inserts == 1)
    }

    @MainActor @Test func stopCancelsWaitAndQueue() async throws {
        let s = ClientSession(config: SessionConfig())
        var results = [String]()
        s.events.commandDone = { cmd, _ in results.append(cmd.cmd_id) }
        s.queue = [
            WireCommand(cmdID: "before", line: "wait 10", frameSeq: nil, mode: "dry-run"),
            WireCommand(cmdID: "after", line: "press a", frameSeq: nil, mode: "dry-run")
        ]
        s.pump()
        #expect(s.busy)
        s.userStop()
        try await Task.sleep(nanoseconds: 30_000_000)
        #expect(results.isEmpty)
        #expect(!s.busy && s.queue.isEmpty && s.inFlight == nil)
    }

    @Test func dryRunPlansButPostsNothing() {
        let rec = RecordingPoster()
        let ex = Executor(mode: .dryRun, poster: rec)
        let m = Mapping(shotW: 1280, shotH: 831, display: DisplayGeometry(id: 1, x: 0, y: 0, widthPt: 1512, heightPt: 982, scale: 2))
        let out = ex.execute(.click(x: 640, y: 415, button: .left, count: 1), mapping: m)
        #expect(out.ok)
        #expect(out.via == "dry-run")
        #expect(out.planned.map(\.kind) == [.mouseMove, .mouseDown, .mouseUp])
        #expect(ex.postedCount == 0)
        #expect(out.cursor != nil)
        // the recorder saw the plan, nothing went to the OS
        #expect(rec.log.count == 3)
    }

    @Test func dryRunTracksAndReleasesHeldInput() {
        let ex = Executor(mode: .dryRun, poster: RecordingPoster())
        _ = ex.execute(.hold(key: "shift"), mapping: nil)
        _ = ex.execute(.holdMouse(button: .left), mapping: nil)
        #expect(ex.held.names == ["shift", "mouse_left"])
        let released = ex.releaseAll()
        #expect(released == ["shift", "mouse_left"])
        #expect(ex.held.isEmpty)
        #expect(ex.releaseAll().isEmpty)
    }

    @Test func aStopLetsGoWhereTheButtonWentDown() {
        // Esc twice, a takeover or a closed connection mid-drag: letting go
        // over whatever the pointer was dragged onto would fire it.
        let rec = RecordingPoster()
        let ex = Executor(mode: .drive, poster: rec)
        let m = Mapping(shotW: 100, shotH: 100, display: DisplayGeometry(id: 1, x: 0, y: 0, widthPt: 100, heightPt: 100, scale: 1))
        #expect(ex.execute(.move(x: 10, y: 72), mapping: m).ok)
        let down = rec.log.last!.0  // where the pointer was when the button went down
        #expect(ex.execute(.holdMouse(button: .left), mapping: m).ok)
        #expect(ex.execute(.move(x: 70, y: 74), mapping: m).ok)
        #expect(rec.log.last!.0.x != down.x)  // dragged away from it
        #expect(ex.releaseAll() == ["mouse_left"])
        let tail = rec.log.suffix(2).map(\.0)
        #expect(tail.map(\.kind) == [.mouseDrag, .mouseUp])
        #expect(tail.allSatisfy { $0.x == down.x && $0.y == down.y })
        #expect(ex.held.isEmpty && ex.pressedAt == nil)
    }

    @Test func aReleaseLineStillLetsGoWhereThePointerIs() {
        // `release mouse` and `release all` from the brain end a drag where
        // it was taken: only a stop goes back.
        let rec = RecordingPoster()
        let ex = Executor(mode: .drive, poster: rec)
        let m = Mapping(shotW: 100, shotH: 100, display: DisplayGeometry(id: 1, x: 0, y: 0, widthPt: 100, heightPt: 100, scale: 1))
        _ = ex.execute(.move(x: 10, y: 72), mapping: m)
        _ = ex.execute(.holdMouse(button: .left), mapping: m)
        _ = ex.execute(.move(x: 70, y: 74), mapping: m)
        #expect(ex.execute(.release(key: "all"), mapping: m).ok)
        let last = rec.log.last?.0
        #expect(last?.kind == .mouseUp && last?.x == nil)
        #expect(ex.held.isEmpty && ex.pressedAt == nil)
        #expect(ex.releaseAll().isEmpty)
    }

    @Test func pointerCommandWithoutFrameFails() {
        let ex = Executor(mode: .dryRun, poster: RecordingPoster())
        let out = ex.execute(.click(x: 1, y: 1, button: .left, count: 1), mapping: nil)
        #expect(!out.ok)
        #expect(out.error == "no_frame_mapping")
    }

    @Test func nonInputCommandsAreAcknowledgedAsNoop() {
        let ex = Executor(mode: .dryRun, poster: RecordingPoster())
        #expect(ex.execute(.say(text: "hi"), mapping: nil).via == "noop")
        #expect(ex.execute(.note(text: "x"), mapping: nil).ok)
    }

    // MARK: Input tap with synthetic events

    func event(_ type: CGEventType, key: UInt16? = nil, tag: Int64 = 0) -> CGEvent {
        let ev: CGEvent
        if let key {
            ev = CGEvent(keyboardEventSource: nil, virtualKey: key, keyDown: type == .keyDown)!
        } else {
            ev = CGEvent(mouseEventSource: nil, mouseType: type, mouseCursorPosition: CGPoint(x: 10, y: 10), mouseButton: .left)!
        }
        ev.setIntegerValueField(.eventSourceUserData, value: tag)
        return ev
    }

    @Test func tapReducesSyntheticEvents() {
        let k = UserInputTap.observe(.keyDown, event(.keyDown, key: 53), time: 1)
        #expect(k?.kind == .keyDown)
        #expect(k?.keyCode == 53)
        let m = UserInputTap.observe(.leftMouseDown, event(.leftMouseDown), time: 2)
        #expect(m?.kind == .mouseDown)
        #expect(m?.isOurs == false)
        let ours = UserInputTap.observe(.leftMouseDown, event(.leftMouseDown, tag: Flick.eventTag), time: 3)
        #expect(ours?.isOurs == true)
        #expect(UserInputTap.observe(.tapDisabledByTimeout, event(.leftMouseDown), time: 4) == nil)
    }

    @Test func tapInterruptsWhileBusyAndEscTwiceKills() {
        let tap = UserInputTap(clock: SessionClock())
        var busy = true
        tap.agentBusy = { busy }
        var seen: [InputArbiter.Decision] = []
        tap.onDecision = { d, _ in seen.append(d) }
        // our own click: ignored
        tap.handle(UserInputTap.observe(.leftMouseDown, event(.leftMouseDown, tag: Flick.eventTag), time: 1)!)
        // user's click while busy: interrupt
        tap.handle(UserInputTap.observe(.leftMouseDown, event(.leftMouseDown), time: 1.1)!)
        busy = false
        // Esc twice within 1 s while idle: kill
        tap.handle(UserInputTap.observe(.keyDown, event(.keyDown, key: 53), time: 2.0)!)
        tap.handle(UserInputTap.observe(.keyDown, event(.keyDown, key: 53), time: 2.5)!)
        #expect(seen == [.interrupt, .killAll])
    }

    func flagsEvent(_ flags: CGEventFlags) -> CGEvent {
        let ev = CGEvent(keyboardEventSource: nil, virtualKey: 56, keyDown: true)!
        ev.type = .flagsChanged
        ev.flags = flags
        return ev
    }

    @Test func tapNeverTakesOverOnModifiersAlone() {
        let tap = UserInputTap(clock: SessionClock())
        tap.agentBusy = { true }
        var seen: [InputArbiter.Decision] = []
        tap.onDecision = { d, _ in seen.append(d) }
        // Karabiner-style sync with nothing held (#371), side and
        // non-coalesced bits set: not a change.
        let noise = flagsEvent(CGEventFlags(rawValue: CGEventFlags.maskNonCoalesced.rawValue | 0x2))
        #expect(UserInputTap.observe(.flagsChanged, noise, time: 1)?.flags == 0)
        tap.handle(UserInputTap.observe(.flagsChanged, noise, time: 1)!)
        #expect(seen.isEmpty)
        // The user presses shift, or lets go of the talk keys, during the
        // run: modifiers alone are not a takeover.
        tap.handle(UserInputTap.observe(.flagsChanged, flagsEvent(.maskShift), time: 2)!)
        #expect(seen.isEmpty)
    }

    @Test @MainActor func firstMicrophoneClickRequestsAccessAndUpdatesStatus() async {
        for answer in [AVAuthorizationStatus.authorized, .denied] {
            var current = AVAuthorizationStatus.notDetermined
            var prompts = 0
            let mic = MicrophonePermission(readStatus: { current }, request: {
                prompts += 1
                current = answer
                return answer == .authorized
            })
            #expect(prompts == 0)
            await mic.resolve { Issue.record("Settings opened before the first request") }
            #expect(prompts == 1)
            #expect(mic.status == answer)
            #expect(!mic.requesting)
        }
    }

    @Test @MainActor func existingMicrophoneDecisionOpensSettingsAndRefreshes() async {
        for initial in [AVAuthorizationStatus.denied, .restricted, .authorized] {
            var current = initial
            var opened = false
            let mic = MicrophonePermission(readStatus: { current }, request: {
                Issue.record("macOS already has a microphone decision")
                return false
            })
            await mic.resolve { opened = true }
            #expect(opened)
            current = .authorized
            mic.refresh()
            #expect(mic.status == .authorized)
        }
    }

    // MARK: Audio with generated buffers

    func sine(_ freq: Double, rate: Double, seconds: Double, amp: Float) -> AVAudioPCMBuffer {
        let fmt = AVAudioFormat(standardFormatWithSampleRate: rate, channels: 2)!
        let n = AVAudioFrameCount(rate * seconds)
        let b = AVAudioPCMBuffer(pcmFormat: fmt, frameCapacity: n)!
        b.frameLength = n
        for ch in 0..<2 {
            let p = b.floatChannelData![ch]
            for i in 0..<Int(n) { p[i] = amp * Float(sin(2 * .pi * freq * Double(i) / rate)) }
        }
        return b
    }

    @Test func convertsTo24kMonoPCM16() {
        let buf = sine(440, rate: 48_000, seconds: 0.5, amp: 0.5)
        let conv = PCMConverter(from: buf.format)!
        let out = conv.convert(buf)
        // 0.5 s at 24 kHz; the resampler keeps a short tail (< 80 ms) for the next buffer
        #expect(out.count > 12_000 - 1_920 && out.count <= 12_000)
        let next = conv.convert(buf)
        #expect(abs(out.count + next.count - 24_000) < 1_920)
        let peak = out.map { abs(Int($0)) }.max() ?? 0
        #expect(peak > 14_000 && peak < 18_000)  // 0.5 full scale ~ 16384
    }

    @Test func chunksAre40msLittleEndian() {
        var c = PCMChunker(chunkMs: 40)
        #expect(c.samplesPerChunk == 960)
        let chunks = c.push([Int16](repeating: 0x0102, count: 2000))
        #expect(chunks.count == 2)
        #expect(chunks[0].count == 1920)
        #expect(chunks[0][0] == 0x02 && chunks[0][1] == 0x01)
        #expect(c.flush()?.count == 160)
        #expect(c.flush() == nil)
    }

    @Test func levelFollowsLoudness() {
        #expect(AudioLevel.level([Int16](repeating: 0, count: 100)) == 0)
        let loud = (0..<480).map { Int16(16000 * sin(Double($0) / 3)) }
        let quiet = loud.map { $0 / 100 }
        #expect(AudioLevel.level(loud) > 0.8)
        #expect(AudioLevel.level(quiet) < AudioLevel.level(loud))
    }

    @Test func micStreamerHandlesGeneratedBuffersWithoutTheMic() {
        let mic = MicStreamer()
        var chunks = 0
        var level = 0.0
        mic.onChunk = { _ in chunks += 1 }
        mic.onLevel = { level = $0 }
        mic.handle(sine(220, rate: 44_100, seconds: 0.2, amp: 0.3))
        #expect(chunks == 4 || chunks == 5)  // 200 ms / 40 ms
        #expect(level > 0.5)
        #expect(!mic.running)
    }

    @Test func micStreamerEmitsSilentBuffersAsAudio() {
        let fmt = AVAudioFormat(standardFormatWithSampleRate: 48_000, channels: 2)!
        let n = AVAudioFrameCount(48_000 * 0.2)
        let buf = AVAudioPCMBuffer(pcmFormat: fmt, frameCapacity: n)!
        buf.frameLength = n
        for ch in 0..<2 { for i in 0..<Int(n) { buf.floatChannelData![ch][i] = 0 } }
        let mic = MicStreamer()
        var chunks = 0
        var level = -1.0
        mic.onChunk = { _ in chunks += 1 }
        mic.onLevel = { level = $0 }
        mic.handle(buf)
        // Silence still arrives as PCM: only missing callbacks mean a dead mic.
        #expect(chunks == 4 || chunks == 5)
        #expect(level == 0)
    }

    // MARK: Frame gate

    @Test func frameGateFindsChangedRegion() {
        var gate = FrameGate()
        let w = 64, h = 40
        var pixels = [UInt8](repeating: 128, count: w * h * 4)
        func grid() -> [UInt8] { pixels.withUnsafeBytes { FrameGate.grid(bytes: $0.baseAddress!, width: w, height: h, bytesPerRow: w * 4) } }
        #expect(gate.feed(grid(), width: 1280, height: 800) == [0, 0, 1280, 800])  // first frame: all
        #expect(gate.feed(grid(), width: 1280, height: 800) == nil)  // unchanged
        // paint the bottom-right quarter white
        for y in 20..<40 { for x in 32..<64 { let o = (y * w + x) * 4; pixels[o] = 255; pixels[o + 1] = 255; pixels[o + 2] = 255 } }
        let r = gate.feed(grid(), width: 1280, height: 800)
        #expect(r != nil)
        #expect(r![0] >= 600 && r![1] >= 380)
    }

    @Test func frameGateSeesAFewTypedCharacters() {
        // An 872 x 576 crop; three dark 2 px strokes (about one typed word in
        // a field) must register, and only near where they were drawn.
        let w = 872, h = 576
        var gate = FrameGate()
        var pixels = [UInt8](repeating: 240, count: w * h * 4)
        func grid() -> [UInt8] { pixels.withUnsafeBytes { FrameGate.grid(bytes: $0.baseAddress!, width: w, height: h, bytesPerRow: w * 4) } }
        _ = gate.feed(grid(), width: w, height: h)
        #expect(gate.feed(grid(), width: w, height: h) == nil)
        for stroke in 0..<3 {
            for y in 130..<150 { for x in (60 + stroke * 8)..<(62 + stroke * 8) { let o = (y * w + x) * 4; pixels[o] = 20; pixels[o + 1] = 20; pixels[o + 2] = 20 } }
        }
        let r = gate.feed(grid(), width: w, height: h)
        #expect(r != nil)
        // Overlaps the strokes (some 2 px strokes fall between sample points) and stays small.
        if let r { #expect(r[0] <= 78 && r[0] + r[2] >= 60 && r[1] <= 150 && r[1] + r[3] >= 130 && r[2] < 60 && r[3] < 40) }
    }

    @Test func cropRegionMapsCommandsBackToTheScreen() {
        // A frame cropped to an app window at (1044, 662) pt, 436 x 288 pt, 2x.
        let region = DisplayGeometry(id: 1, x: 1044, y: 662, widthPt: 436, heightPt: 288, scale: 2)
        let m = Mapping(shotW: 872, shotH: 576, display: region)
        let g = m.toGlobal(361, 220)
        #expect(abs(g.x - 1224.75) < 0.2 && abs(g.y - 772.25) < 0.2)
        let s = m.toShot(1224.75, 772.25)
        #expect(s?.x == 361 && s?.y == 220)
        #expect(m.toShot(10, 10) == nil)  // outside the crop
    }

    // MARK: Overlay math

    @Test func flightBowsGentlyAndLandsOnTarget() {
        let s = CGPoint(x: 100, y: 500), t = CGPoint(x: 700, y: 500)
        let f = Flight.plan(from: s, to: t, at: 0)
        #expect(f.control.y < 500)  // over, never under
        #expect(f.duration >= 0.45 && f.duration <= 1.1)
        let end = f.pose(at: f.duration)
        #expect(abs(end.point.x - 700) < 0.01 && abs(end.point.y - 500) < 0.01)
        let mid = f.pose(at: f.duration / 2)
        #expect(abs(mid.point.x - 400) < 0.01 && abs(mid.point.y - 465) < 0.01)
        #expect(abs(end.scale - 1) < 0.01)
        let still = Flight.plan(from: s, to: s, at: 0).pose(at: 0.3)
        #expect(still.scale == 1 && still.point == s)
        #expect(abs(mid.scale - 1.10) < 0.01)
        // also bows up when flying right-to-left
        #expect(Flight.plan(from: t, to: s, at: 0).control.y < 500)
        // a straight drop from the Strip bows sideways, not along its own line
        let drop = Flight.plan(from: CGPoint(x: 500, y: 20), to: CGPoint(x: 500, y: 620), at: 0)
        #expect(drop.control.x > 500 + 30)
    }

    @Test func labelsMapToFlickStates() {
        #expect(FlickState(label: "Listening") == .listening)
        #expect(FlickState(label: "Waiting for you") == .waiting)
        #expect(FlickState(label: "Paused") == .paused)
        #expect(FlickState(label: "whatever") == .idle)
    }

    @Test func confirmationCountsDownPausesOnHoverAndTimesOutToNo() {
        let m = FlickModel()
        var answer: Bool?
        m.onConfirm = { _, ok in answer = ok }
        m.requestConfirm(id: "c1", summary: "Press Search", countdown: 3)
        let start = m.confirm!.start
        #expect(abs(m.confirm!.remaining(at: start + 1) - 2) < 0.01)
        var c = m.confirm!
        c.hoverStart = start + 1
        #expect(abs(c.remaining(at: start + 2.5) - 2) < 0.01)  // paused while hovered
        m.advance(pointer: .zero, now: start + 3.5)
        #expect(answer == false)  // time-out means no
        #expect(m.confirm == nil)
    }

    @Test func confirmWaitUsesTheShorterOfBrainAndSettings() {
        #expect(ClientSession.confirmWait(requested: 60, limit: 3) == 3)
        #expect(ClientSession.confirmWait(requested: 60, limit: 10) == 10)
        #expect(ClientSession.confirmWait(requested: 5, limit: 10) == 5)
        #expect(ClientSession.confirmWait(requested: .nan, limit: 3) == 3)
        #expect(ClientSession.confirmWait(requested: 60, limit: 0) == 10)
        var cfg = SessionConfig()
        cfg.confirmCountdown = 3
        #expect(ClientSession(config: cfg).confirmCountdown == 3)
    }

    @Test func leavingTheWaitingStateAnswersNoOnce() {
        let m = FlickModel()
        var t = 100.0
        m.clock = { t }
        m.injectedReason = { nil }  // no input from Flick in this test
        var answers: [(String, Bool)] = []
        m.onConfirm = { id, ok in answers.append((id, ok)) }
        m.requestConfirm(id: "c1", summary: "Press Send", countdown: 10)
        m.showError("Brain disconnected")
        #expect(m.confirm == nil)
        #expect(answers.count == 1 && answers[0].0 == "c1" && answers[0].1 == false)
        // A user answer is sent once, not followed by a second "no".
        m.requestConfirm(id: "c2", summary: "Press Send", countdown: 10)
        t += 1  // past the first half second
        m.answerConfirm(true, source: .click)
        #expect(answers.count == 2 && answers[1].0 == "c2" && answers[1].1 == true)
    }

    @Test func bubbleTypesOnThenFades() {
        let b = FlickModel.Utterance(text: "Found Jev. One result.", style: .say, start: 10)
        #expect(b.visible(at: 0) == 0)
        #expect(b.visible(at: 9.98) == 0)
        #expect(b.visible(at: 10.1) < b.text.count)
        #expect(b.visible(at: 11.0) == b.text.count)
        #expect(b.opacity(at: 11.0) == 1)
        #expect(b.expired(at: 20))
    }

    @Test func keyboardLayoutResolvesNamedKeysToFixedCodes() {
        #expect(KeyboardLayout.shared.resolve("return") == 36)
        #expect(KeyboardLayout.shared.resolve("escape") == 53)
        // character keys resolve through the live layout to some code that types them
        if let a = KeyboardLayout.shared.resolve("a") { #expect(a < 128) }
    }

    @Test func keyboardLayoutResolvesShiftedAndOptionPunctuationOverKeypad() async {
        let shiftMod = UInt32((0x0200 >> 8) & 0xff)
        let optionMod = UInt32((0x0800 >> 8) & 0xff)
        let shiftFlag = Keys.modifierFlags["shift"]!
        let optionFlag = Keys.modifierFlags["option"]!
        let table = KeyboardLayout.buildTable { code, ucMod in
            switch (code, ucMod) {
            case (0, 0): return "a"
            case (10, 0): return "\\"
            case (29, 0): return "0"
            case (30, 0): return "+"
            case (26, shiftMod): return "/"
            case (29, shiftMod): return "="
            case (43, shiftMod): return ";"
            case (10, optionMod): return "`"
            case (30, optionMod): return "]"
            case (33, optionMod): return "["
            case (75, 0): return "/"
            case (81, 0): return "="
            default: return nil
            }
        }
        #expect(table["\\"] == KeyStroke(code: 10, flags: 0))
        #expect(table["+"] == KeyStroke(code: 30, flags: 0))
        #expect(table["="] == KeyStroke(code: 29, flags: shiftFlag))
        #expect(table["/"] == KeyStroke(code: 26, flags: shiftFlag))
        #expect(table[";"] == KeyStroke(code: 43, flags: shiftFlag))
        #expect(table["["] == KeyStroke(code: 33, flags: optionFlag))
        #expect(table["]"] == KeyStroke(code: 30, flags: optionFlag))
        #expect(table["`"] == KeyStroke(code: 10, flags: optionFlag))

        // The live table is built on the main thread (TIS asserts that).
        await MainActor.run { KeyboardLayout.shared.warmUp() }
        for ch in ["=", "+", "-", "[", "]", ";", "\\", "/", "`", "'", ",", "."] {
            let stroke = KeyboardLayout.shared.resolveStroke(ch)
            #expect(stroke != nil)
            if let stroke { #expect(stroke.code <= 50) }
        }
    }

    @Test func keyboardLayoutResolvesFromBackgroundQueueWithoutCrash() async {
        await MainActor.run { KeyboardLayout.shared.warmUp() }
        let code: UInt16? = await withCheckedContinuation { c in
            DispatchQueue(label: "test.flick.exec").async {
                c.resume(returning: KeyboardLayout.shared.resolve("a"))
            }
        }
        #expect(code != nil && code! < 128)
    }

    // MARK: Regression tests for axType duplicate insertion

    @Test func axTypeWaitsForAsyncChromiumSelectedTextInsteadOfDuplicating() {
        // Electron/Chromium `contenteditable` starts with `"\n"` and applies
        // `kAXSelectedTextAttribute` asynchronously across renderer IPC.
        // Without settling, `axType` saw stale `"\n"`, called `kAXValueAttribute`,
        // returned nil, and fell back to `pid-events`, inserting the text twice.
        let ex = Executor(mode: .drive, poster: RecordingPoster())
        ex.axTypeSettleTimeout = 0.05
        var sleeps = 0
        ex.axTypeSleep = { _ in sleeps += 1 }

        var readsAfterSet = 0
        var setCalls: [(String, String)] = []
        let phrase = "Push-to-talk is working now."
        let field = Executor.AXTextField(
            readValue: {
                if setCalls.isEmpty { return "\n" }
                readsAfterSet += 1
                // Stale for the first 2 reads, then updated by renderer IPC.
                return readsAfterSet >= 3 ? "\(phrase)\n" : "\n"
            },
            isSettable: { $0 == kAXSelectedTextAttribute || $0 == kAXValueAttribute },
            set: { attr, value in
                setCalls.append((attr, value))
                return true
            }
        )

        let out = ex.axType(phrase, field: field, planned: [])
        #expect(out?.ok == true)
        #expect(out?.via == "ax-insert")
        #expect(setCalls.count == 1 && setCalls[0].0 == kAXSelectedTextAttribute)
        #expect(sleeps == 2)
    }

    @Test func axTypeAcceptsNormalizedContentEditableAXValue() {
        // When `AXSelectedText` is unsupported and `before` is the empty-block
        // sentinel `"\n"`, drop the sentinel instead of writing `"\n" + text`,
        // and accept normalized `text + "\n"` after settling instead of falling
        // through to `pid-events` and duplicating the text.
        let ex = Executor(mode: .drive, poster: RecordingPoster())
        ex.axTypeSettleTimeout = 0.05
        ex.axTypeSleep = { _ in }

        var readsAfterSet = 0
        var setCalls: [(String, String)] = []
        let phrase = "Hello from dictation."
        let field = Executor.AXTextField(
            readValue: {
                if setCalls.isEmpty { return "\n" }
                readsAfterSet += 1
                return readsAfterSet >= 2 ? "\(phrase)\n" : "\n"
            },
            isSettable: { $0 == kAXValueAttribute },
            set: { attr, value in
                setCalls.append((attr, value))
                return true
            }
        )

        let out = ex.axType(phrase, field: field, planned: [])
        #expect(out?.ok == true)
        #expect(out?.via == "ax-value")
        #expect(setCalls.count == 1 && setCalls[0].0 == kAXValueAttribute)
        #expect(setCalls[0].1 == phrase)

        // Preserve real multi-line prefixes (non-empty draft ending in newline).
        var multiWritten: String?
        let multiField = Executor.AXTextField(
            readValue: { multiWritten ?? "line 1\n" },
            isSettable: { $0 == kAXValueAttribute },
            set: { _, value in multiWritten = value; return true }
        )
        let multiOut = ex.axType("line 2", field: multiField, planned: [])
        #expect(multiOut?.ok == true && multiOut?.via == "ax-value")
        #expect(multiWritten == "line 1\nline 2")
    }

    @Test func axTypeAcceptsNBSPNormalizationAndSecureFieldsWithoutFallback() {
        let ex = Executor(mode: .drive, poster: RecordingPoster())
        ex.axTypeSettleTimeout = 0.03
        ex.axTypeSleep = { _ in }

        // Contenteditable normalizing spaces to NBSP (U+00A0).
        var wrote = false
        let nbspField = Executor.AXTextField(
            readValue: { wrote ? "hello\u{00A0}world\n" : "\n" },
            isSettable: { $0 == kAXSelectedTextAttribute },
            set: { _, _ in wrote = true; return true }
        )
        let nbspOut = ex.axType("hello world", field: nbspField, planned: [])
        #expect(nbspOut?.ok == true && nbspOut?.via == "ax-insert")

        // Secure field never returns plaintext in AXValue; must not fall back and double-type.
        var secureSets = 0
        let secureField = Executor.AXTextField(
            isSecure: true,
            readValue: { "" },
            isSettable: { $0 == kAXSelectedTextAttribute || $0 == kAXValueAttribute },
            set: { _, _ in secureSets += 1; return true }
        )
        let secureOut = ex.axType("secret", field: secureField, planned: [])
        #expect(secureOut?.ok == true && secureOut?.via == "ax-insert")
        #expect(secureOut?.observed["value"] == nil)
        #expect(secureSets == 1)

        // Genuine AX no-op still returns nil so pid-events fallback remains available.
        var noopSets = 0
        let noopField = Executor.AXTextField(
            readValue: { "" },
            isSettable: { $0 == kAXSelectedTextAttribute || $0 == kAXValueAttribute },
            set: { _, _ in noopSets += 1; return true }
        )
        #expect(ex.axType("hello", field: noopField, planned: []) == nil)
        #expect(noopSets == 2)
    }

    @Test func axTypeRequiresCountIncreaseWhenAppendingDuplicateTextViaAXValue() {
        let ex = Executor(mode: .drive, poster: RecordingPoster())
        ex.axTypeSettleTimeout = 0.02
        ex.axTypeSleep = { _ in }

        // Field already contains "hello"; if AXValue stays "hello!" without adding a second "hello", do not falsely accept.
        var changed = false
        let field = Executor.AXTextField(
            readValue: { changed ? "hello!" : "hello" },
            isSettable: { $0 == kAXValueAttribute },
            set: { _, _ in changed = true; return true }
        )
        #expect(ex.axType("hello", field: field, planned: []) == nil)

        // When it truly appends a second "hello", accept it.
        var appended = false
        let okField = Executor.AXTextField(
            readValue: { appended ? "hellohello" : "hello" },
            isSettable: { $0 == kAXValueAttribute },
            set: { _, _ in appended = true; return true }
        )
        let out = ex.axType("hello", field: okField, planned: [])
        #expect(out?.ok == true && out?.via == "ax-value")
    }
}
