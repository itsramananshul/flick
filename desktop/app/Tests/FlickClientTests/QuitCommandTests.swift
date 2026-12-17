import AppKit
import CoreGraphics
import Testing
@testable import FlickClient
@testable import FlickCore

/// Quit by name: which instance, and never an input event.
struct QuitCommandTests {
    @Test func quitPicksTheInstanceWithADockIconAndAWindow() {
        let helper = InstanceCandidate(pid: 10, regular: false, hasWindow: false)
        let hidden = InstanceCandidate(pid: 11, regular: true, hasWindow: false, hidden: true)
        let main = InstanceCandidate(pid: 12, regular: true, hasWindow: true)
        #expect(InstancePick.best([helper, hidden, main]) == 2)
        #expect(InstancePick.best([helper, hidden]) == 1)
        #expect(InstancePick.best([]) == nil)
    }

    @Test func quitParsesAndNeverPlansInputEvents() throws {
        let parsed = CommandParser.parse("quit \"Safari\"")
        guard let cmd = parsed?.command, case .quit(let name) = cmd else {
            Issue.record("quit did not parse: \(String(describing: parsed))")
            return
        }
        #expect(name == "Safari")
        var held = HeldState()
        #expect(try EventPlanner.plan(cmd, mapping: nil, held: &held).isEmpty)
        #expect(!cmd.isGuideSafe)
    }

    @Test func quitIsRefusedInGuideAndDoesNothingForAnAppThatIsNotRunning() {
        let guide = Executor(mode: .guide)
        #expect(guide.execute(.quit(target: "Safari"), mapping: nil).error == Executor.guideRefusal)
        let dry = Executor(mode: .dryRun)
        let out = dry.execute(.quit(target: "No Such App 7f3a"), mapping: nil)
        #expect(out.ok && out.observed["quit"] == "not-running")
    }
}
