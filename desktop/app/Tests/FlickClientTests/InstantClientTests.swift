import AppKit
import CoreGraphics
import Foundation
import Testing
@testable import FlickClient
@testable import FlickCore

/// Instant commands and pointer tolerance on the client. Offline: nothing is
/// opened, posted or captured (`performOpen` is replaced).
@Suite struct InstantClientTests {
    final class Opens { var calls: [(OpenTarget, Bool)] = [] }

    func executor(_ mode: InputMode, target: String? = nil, opens: Opens, poster: RecordingPoster = RecordingPoster()) -> Executor {
        let e = Executor(mode: mode, targetApp: target, poster: poster)
        e.resolveOpen = { name in
            switch name.lowercased() {
            case "safari": return .app(path: "/Applications/Safari.app")
            case "fixtureapp": return .app(path: "/tmp/FixtureApp.app")
            case "downloads": return .folder(path: "/Homes/me/Downloads")
            default: return nil
            }
        }
        e.performOpen = { t, activate in
            opens.calls.append((t, activate))
            return nil
        }
        e.visibleBrowserPIDs = { [] }
        e.raiseBrowser = { _ in }
        e.addressFieldFocused = { _ in false }
        e.addressFieldWait = 0
        e.browserPIDs = { _ in [] }
        e.sendWebLink = { _, _ in Issue.record("unexpected link"); return false }
        e.activeBrowser = { nil }  // never the browser that happens to be in front where the tests run
        e.runningApp = { _ in nil }  // never raise an app that happens to run where the tests run
        e.runningPID = { _ in nil }
        e.bringForward = { _ in }
        return e
    }

    @Test func webAndDraftUseOnlyTheWorkspace() throws {
        let opens = Opens()
        for (address, kind) in [("https://example.com", "url"), ("http://example.com/a", "url"),
                                ("mailto:a@example.com?subject=Hi%20there", "draft")] {
            let url = try #require(URL(string: address))
            let count = opens.calls.count
            let dry = executor(.dryRun, opens: opens).execute(.open(target: address), mapping: nil)
            #expect(dry.ok && dry.observed["open"] == kind && opens.calls.count == count)
            let guide = executor(.guide, opens: opens).execute(.open(target: address), mapping: nil)
            #expect(!guide.ok && opens.calls.count == count)
            let drive = executor(.drive, opens: opens)
            let result = drive.execute(.open(target: address), mapping: nil)
            #expect(result.ok && opens.calls.count == count + 1 && drive.postedCount == 0)
            #expect(opens.calls.last?.0 == .link(url: url, browser: nil))
            #expect(opens.calls.last?.1 == true)
        }
    }

    /// Live review: a web address or a folder could open in a browser or
    /// Finder window behind the current app. Drive now brings the app that
    /// shows it to the front: the browser the link went to, else the
    /// link's default handler; Finder for a folder.
    @Test func aLinkOrFolderComesToTheFront() throws {
        let opens = Opens()
        let e = executor(.drive, opens: opens)
        var asked: [URL] = []
        var raised = 0
        let me = NSRunningApplication.current
        e.runningApp = { asked.append($0); return me }
        e.bringForward = { _ in raised += 1 }
        let chrome = URL(fileURLWithPath: "/Applications/Other Browser.app")
        let mail = URL(fileURLWithPath: "/System/Applications/Mail.app")
        e.defaultHandler = { $0.scheme == "mailto" ? mail : nil }
        e.activeBrowser = { chrome }
        #expect(e.execute(.open(target: "https://example.com"), mapping: nil).ok)
        #expect(asked.last == chrome, "the browser the link went to")
        #expect(e.execute(.open(target: "mailto:a@example.com"), mapping: nil).ok)
        #expect(asked.last == mail, "a draft: the mail app")
        #expect(e.execute(.open(target: "Downloads"), mapping: nil).ok)
        #expect(asked.last?.lastPathComponent == "Finder.app")
        #expect(raised == (me.isActive ? 0 : 3), "each one raised unless already in front")
        // Dry run opens nothing and raises nothing.
        let dry = executor(.dryRun, opens: opens)
        dry.runningApp = { _ in Issue.record("dry run never looks"); return nil }
        #expect(dry.execute(.open(target: "https://example.com"), mapping: nil).ok)
    }

    @Test func linksOpenInTheBrowserTheUserIsIn() throws {
        let opens = Opens()
        let e = executor(.drive, opens: opens)
        let chrome = URL(fileURLWithPath: "/Applications/Other Browser.app")
        e.activeBrowser = { chrome }
        let url = try #require(URL(string: "https://youtube.com"))
        #expect(e.execute(.open(target: url.absoluteString), mapping: nil).ok)
        #expect(opens.calls.last?.0 == .link(url: url, browser: chrome))
        // A mail draft still goes to the mail app, never the browser.
        #expect(e.execute(.open(target: "mailto:a@example.com"), mapping: nil).ok)
        #expect(opens.calls.last?.0 == .link(url: try #require(URL(string: "mailto:a@example.com")), browser: nil))
        // Not in a browser: the default browser.
        e.activeBrowser = { nil }
        #expect(e.execute(.open(target: url.absoluteString), mapping: nil).ok)
        #expect(opens.calls.last?.0 == .link(url: url, browser: nil))
    }

    @Test func aWebLinkDoesNotRaiseAnotherCopyOfTheFrontBrowser() {
        let opens = Opens()
        let e = executor(.drive, opens: opens)
        let browser = URL(fileURLWithPath: "/Applications/Fixture Browser.app")
        e.activeBrowser = { browser }
        e.browserPIDs = { _ in [17, 42] }
        e.frontmostPID = { 42 }
        e.visibleBrowserPIDs = { [42] }
        var sent: [pid_t] = []
        e.sendWebLink = { url, pid in
            #expect(url.absoluteString == "https://example.org/search?q=test")
            sent.append(pid)
            return true
        }
        e.runningApp = { _ in
            Issue.record("Looking up the first process by bundle path can raise a different browser profile")
            return nil
        }
        #expect(e.execute(.open(target: "https://example.org/search?q=test"), mapping: nil).ok)
        #expect(sent == [42] && opens.calls.isEmpty)
    }

    @Test func anActiveBrowserWithoutAWindowCannotTakeALink() {
        let opens = Opens()
        let e = executor(.drive, opens: opens)
        e.activeBrowser = { URL(fileURLWithPath: "/Applications/Fixture Browser.app") }
        e.browserPIDs = { _ in [17, 42] }
        e.visibleBrowserPIDs = { [99, 42] }
        var front: pid_t = 17
        e.frontmostPID = { front }
        var sent: [pid_t] = []
        e.sendWebLink = { _, pid in sent.append(pid); return true }
        e.raiseBrowser = { front = $0 }
        let link = Command.open(target: "https://example.org")
        #expect(e.execute(link, mapping: nil).ok)
        #expect(sent == [42] && front == 42 && opens.calls.isEmpty)

        // An accepted event alone does not mean the user can see the browser.
        front = 99
        e.frontmostWait = 0
        e.raiseBrowser = { _ in }
        #expect(!e.execute(link, mapping: nil).ok)
        #expect(sent == [42, 42])
    }

    @Test func ambiguousBrowserNeverFallsBackToAnArbitraryProcess() {
        let opens = Opens()
        let e = executor(.drive, opens: opens)
        e.activeBrowser = { URL(fileURLWithPath: "/Applications/Fixture Browser.app") }
        e.browserPIDs = { _ in [17, 42] }
        let command = Command.open(target: "https://example.org")
        e.frontmostPID = { 99 }
        e.sendWebLink = { _, _ in Issue.record("focus left the browser"); return true }
        #expect(!e.execute(command, mapping: nil).ok)
        e.frontmostPID = { 42 }
        e.sendWebLink = { _, _ in false }
        #expect(!e.execute(command, mapping: nil).ok)
        #expect(opens.calls.isEmpty)
    }

    @Test func aLinkFromAnotherAppOpensInTheFrontmostVisibleDefaultBrowser() {
        let opens = Opens()
        let e = executor(.drive, opens: opens)
        let browser = URL(fileURLWithPath: "/Applications/Fixture Browser.app")
        e.defaultHandler = { _ in browser }
        e.browserPIDs = { $0 == browser ? [17, 42, 51] : [] }
        var front: pid_t = 99
        e.frontmostPID = { front }
        e.visibleBrowserPIDs = { [99, 51, 42] }
        var actions: [String] = []
        e.sendWebLink = { _, pid in actions.append("send \(pid)"); return true }
        e.raiseBrowser = { front = $0; actions.append("raise \($0)") }
        #expect(e.execute(.open(target: "https://example.org"), mapping: nil).ok)
        #expect(actions == ["send 51", "raise 51"])
        #expect(opens.calls.isEmpty)
    }

    @Test func refusedAutomationOpensANewTabOnlyInTheChosenProcess() {
        let opens = Opens(), poster = RecordingPoster()
        let e = executor(.drive, opens: opens, poster: poster)
        e.activeBrowser = { URL(fileURLWithPath: "/Applications/Fixture Browser.app") }
        e.browserPIDs = { _ in [17, 42] }
        e.visibleBrowserPIDs = { [42] }
        var front: pid_t = 99
        e.frontmostPID = { front }
        e.raiseBrowser = { front = $0 }
        e.sendWebLink = { _, _ in false }
        e.addressFieldFocused = { $0 == 42 }
        let link = Command.open(target: "https://example.org/path")
        #expect(e.execute(link, mapping: nil).ok)
        #expect(front == 42 && opens.calls.isEmpty)
        #expect(poster.log.contains { $0.0.kind == .unicode })
        #expect(poster.log.allSatisfy { $0.1 == .process(42) })
        poster.clear()
        e.addressFieldFocused = { _ in false }
        #expect(!e.execute(link, mapping: nil).ok)
        #expect(!poster.log.contains { $0.0.kind == .unicode || $0.0.key == "return" })
        poster.clear()
        e.addressFieldFocused = { _ in front = 17; return true }
        #expect(!e.execute(link, mapping: nil).ok)
        #expect(!poster.log.contains { $0.0.kind == .unicode })
    }

    @Test func duplicatePrivateBrowserUsesOnlyTheLiveCaptureBinding() {
        let opens = Opens()
        let e = executor(.drive, target: "Fixture Browser", opens: opens)
        e.targetBrowser = { URL(fileURLWithPath: "/Applications/Fixture Browser.app") }
        e.browserPIDs = { _ in [17, 42] }
        var front: pid_t = 17
        e.frontmostPID = { front }
        e.raiseBrowser = { front = $0 }
        e.visibleBrowserPIDs = { [17, 42] }
        let link = Command.open(target: "https://example.org")
        #expect(!e.execute(link, mapping: nil).ok)
        e.boundTarget = { ProcessIdentity(pid: 42, startSec: 12, startUsec: 34) }
        e.targetAlive = { _ in false }
        #expect(!e.execute(link, mapping: nil).ok)
        e.targetAlive = { _ in true }
        e.sendWebLink = { _, pid in pid == 42 }
        #expect(e.execute(link, mapping: nil).ok)
        #expect(opens.calls.isEmpty)
    }

    @Test func privateLinksRequireTheBoundBrowser() throws {
        let opens = Opens()
        let e = executor(.drive, target: "Test Browser", opens: opens)
        let url = try #require(URL(string: "https://example.com"))
        let command = Command.open(target: url.absoluteString)
        #expect(e.execute(command, mapping: nil).error == "off_target_app")
        let browser = URL(fileURLWithPath: "/Applications/Test Browser.app")
        e.targetBrowser = { browser }
        #expect(e.execute(.open(target: "mailto:a@example.com"), mapping: nil).error == "off_target_app")
        #expect(opens.calls.isEmpty)
        #expect(e.execute(command, mapping: nil).ok)
        #expect(opens.calls.first?.0 == .link(url: url, browser: browser))
    }

    @Test func invalidLinksNeverReachTheWorkspace() {
        let opens = Opens()
        let e = executor(.drive, opens: opens)
        for address in ["file:///tmp/test", "custom:hello", "ftp://example.com"] {
            #expect(e.execute(.open(target: address), mapping: nil).error == "open_scheme_refused")
        }
        for address in ["https:///missing", "http://user@example.com", "mailto:a@example.com?attach=example",
                        "mailto:a@example.com?subject=x%0Aheader", "https://example.com/%00"] {
            #expect(e.execute(.open(target: address), mapping: nil).error == "open_invalid_url")
        }
        #expect(opens.calls.isEmpty)
    }

    /// Release-lead check (#134): only http, https and mailto reach the
    /// workspace. Anything that names another handler, a file or a script is
    /// refused here too, whatever the brain sent, in every acting mode.
    @Test func mustDenySchemesNeverReachTheWorkspace() {
        let opens = Opens()
        let refused = [
            "file:///Applications/Calculator.app", "FILE:///etc/passwd", "javascript:alert(1)",
            "JavaScript:alert(document.cookie)", "data:text/html,hello", "vbscript:msgbox(1)",
            "ssh://user@example.org", "smb://server/share", "afp://server/share", "vnc://example.org",
            "tel:+15555550100", "facetime:someone@example.org",
            "x-apple.systempreferences:com.apple.preference.security", "itms-apps://apps.apple.com/app/id1",
            "vscode://file/tmp/run.sh", "shortcuts://run-shortcut?name=Anything", "terminal:ls",
        ]
        for mode in [InputMode.drive] {
            let e = executor(mode, opens: opens)
            for address in refused {
                #expect(e.execute(.open(target: address), mapping: nil).error == "open_scheme_refused", "\(address)")
            }
            for address in ["mailto:a@example.org?cc=b@example.org", "mailto:a@example.org,b@example.org",
                            "https://example.org/%E2%80%AEfdp.exe", "https://user:secret@example.org"] {
                #expect(e.execute(.open(target: address), mapping: nil).error == "open_invalid_url", "\(address)")
            }
        }
        #expect(opens.calls.isEmpty)
    }

    @Test func openFollowsTheMode() {
        let opens = Opens()
        // Dry-run resolves and reports, opens nothing.
        var out = executor(.dryRun, opens: opens).execute(.open(target: "Safari"), mapping: nil)
        #expect(out.ok && out.via == "dry-run" && out.observed["open"] == "app" && out.planned.isEmpty)
        #expect(opens.calls.isEmpty)
        // Drive opens it and brings it forward.
        out = executor(.drive, opens: opens).execute(.open(target: "Safari"), mapping: nil)
        #expect(out.ok && out.via == "workspace")
        out = executor(.drive, opens: opens).execute(.open(target: "downloads"), mapping: nil)
        #expect(out.ok && out.observed["open"] == "folder")
        #expect(opens.calls.map(\.1) == [true, true])
        // Not found, in every mode, and no event is ever posted (Guide refuses
        // before it even looks the name up).
        for mode in InputMode.allCases {
            let e = executor(mode, opens: opens)
            let miss = e.execute(.open(target: "Nonexistent"), mapping: nil)
            #expect(!miss.ok && miss.error == (mode == .guide ? Executor.guideRefusal : "open_not_found") && e.postedCount == 0)
        }
        #expect(opens.calls.count == 2)
    }

    /// Demo parity: "take a screenshot of just the board, now paste that under
    /// the poem". `copy X Y W H` puts the picture the brain cut from the frame
    /// on the clipboard; nothing else is posted.
    @Test func copyPutsThePictureOnTheClipboardOnlyWhenActing() {
        let png = Data([0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3])
        #expect(CommandParser.parse("copy 10 20 300 200", width: 1280, height: 800)?.command == .copyRegion(x: 10, y: 20, w: 300, h: 200))
        for bad in ["copy 10 20 4 200", "copy 10 20", "copy 5000 20 300 200"] {
            #expect(CommandParser.parse(bad, width: 1280, height: 800)?.command == nil, "\(bad)")
        }
        let cmd = Command.copyRegion(x: 10, y: 20, w: 300, h: 200)
        #expect(cmd.isMutating && !cmd.isGuideSafe && !cmd.isShow && cmd.point == nil)
        for mode in InputMode.allCases {
            let e = Executor(mode: mode, targetApp: nil)
            var written: [Data] = []
            e.writeClipboard = { written.append($0); return true }
            let out = e.copyPicture(png)
            switch mode {
            case .guide:
                #expect(!out.ok && out.error == Executor.guideRefusal && written.isEmpty)
            case .dryRun:
                #expect(out.ok && out.via == "dry-run" && written.isEmpty)
            case .drive:
                #expect(out.ok && out.via == "clipboard" && written == [png])
            }
            #expect(e.postedCount == 0)
            // No picture, or something that is not a PNG, never touches the clipboard.
            if mode != .guide {
                #expect(e.copyPicture(nil).error == "bad_command: copy came without a picture")
                #expect(e.copyPicture(Data("<html>".utf8)).error == "bad_command: copy came without a picture")
                #expect(e.execute(cmd, mapping: nil).ok == false)
            }
            #expect(written.count <= 1)
        }
        let failing = Executor(mode: .drive, targetApp: nil)
        failing.writeClipboard = { _ in false }
        #expect(failing.copyPicture(png).error == "copy_failed")
        // The wire command carries the picture.
        let wire = try? JSONDecoder().decode(WireCommand.self, from: Data(#"{"cmd_id":"c_1","line":"copy 1 2 30 40","image":{"png":"iVBORw0KGgo=","width":30,"height":40}}"#.utf8))
        #expect(wire?.image?.png == "iVBORw0KGgo=" && wire?.image?.width == 30)
    }

    @Test func aTargetAppSessionOpensOnlyItsTarget() {
        let opens = Opens()
        let e = executor(.drive, target: "FixtureApp", opens: opens)
        #expect(e.execute(.open(target: "Safari"), mapping: nil).error == "off_target_app")
        #expect(e.execute(.open(target: "downloads"), mapping: nil).error == "off_target_app")
        #expect(e.execute(.open(target: "FixtureApp"), mapping: nil).ok)
        #expect(opens.calls.count == 1)
    }

    @Test func instantLinesParseOnTheClient() {
        // The lines src/flick/instant.py sends.
        for line in ["scroll 64 48 0 360", "press control+tab", "press control+shift+tab", "press cmd+=", "press cmd+-",
                     "press cmd+t", "click 20 20", "click 20 20 right", "double 20 20", "type \"hi\"", "open \"Safari\""] {
            #expect(CommandParser.parse(line, width: 128, height: 96)?.command != nil, "\(line)")
        }
        // Dry-run plans the scroll as OS events without posting any.
        let e = Executor(mode: .dryRun)
        let m = Mapping(shotW: 128, shotH: 96, display: DisplayGeometry(id: 1, x: 0, y: 0, widthPt: 64, heightPt: 48, scale: 2))
        let t0 = Date()
        let out = e.execute(CommandParser.parse("scroll 64 48 0 360")!.command!, mapping: m)
        #expect(out.ok && out.planned.contains { $0.kind == .scroll && $0.dy == -180 })
        #expect(Date().timeIntervalSince(t0) < 0.05)
    }

    @Test func takeoverUsesTheChosenTolerance() {
        var c = SessionConfig()
        #expect(c.pointerTolerance == .standard && c.takeoverTolerance == .standard)
        c.pointerTolerance = .assistive
        for (mode, want) in [(InputMode.drive, PointerTolerance.assistive), (.dryRun, .assistive)] {
            c.mode = mode
            #expect(c.takeoverTolerance == want)
        }
        let tap = UserInputTap(clock: SessionClock())
        tap.agentBusy = { true }
        tap.tolerance = .assistive
        #expect(tap.arbiter.minTravel == 48 && tap.arbiter.moveWindow == 0.5)
        tap.tolerance = .standard
        #expect(tap.arbiter.minTravel == 6 && tap.arbiter.moveWindow == 0.25 && tap.arbiter.moveThreshold == 3)
    }

    @Test func tapReadsThePointerLocation() {
        // A synthetic CGEvent, never posted.
        let ev = CGEvent(mouseEventSource: nil, mouseType: .mouseMoved, mouseCursorPosition: CGPoint(x: 120, y: 80), mouseButton: .left)!
        let o = UserInputTap.observe(.mouseMoved, ev, time: 1)
        #expect(o?.kind == .mouseMove && o?.x == 120 && o?.y == 80)
        let key = CGEvent(keyboardEventSource: nil, virtualKey: 0, keyDown: true)!
        #expect(UserInputTap.observe(.keyDown, key, time: 1)?.x == nil)
    }
}
