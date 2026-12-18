import Foundation
import Testing
@testable import FlickCore

/// A Flick opened outside the Applications folders moves itself there; an
/// installed copy, a developer's build and FLICK_NO_MOVE=1 stay put.
@Suite struct InstallTests {
    let home = URL(fileURLWithPath: "/Users/someone", isDirectory: true)
    let id = "dev.flick.desktop"
    func app(_ path: String) -> URL { URL(fileURLWithPath: path, isDirectory: true) }
    var system: URL { app("/Applications/Flick.app") }
    var user: URL { app("/Users/someone/Applications/Flick.app") }

    func decide(_ path: String, version: String = "0.2.2", env: [String: String] = [:],
                writable: Set<String> = ["/Applications"],
                installed: [String: Install.Installed] = [:]) -> Install.Decision {
        Install.decide(app: app(path), bundleID: id, version: version, home: home,
                       environment: env, writable: { writable.contains($0.path) },
                       installed: { installed[$0.path] })
    }

    @Test func aCopyInDownloadsMovesToApplications() {
        #expect(decide("/Users/someone/Downloads/Flick.app") == .move(to: system))
        // Wherever it was unzipped, under whatever name.
        #expect(decide("/Users/someone/Desktop/stuff/Flick 2.app") == .move(to: system))
        #expect(decide("/Volumes/Flick/Flick.app") == .move(to: system))
    }

    @Test func withoutAWritableApplicationsFolderItGoesToTheUsersOwn() {
        #expect(decide("/Users/someone/Downloads/Flick.app", writable: ["/Users/someone/Applications"]) == .move(to: user))
        #expect(decide("/Users/someone/Downloads/Flick.app", writable: []) == .stay("no Applications folder can be written"))
    }

    @Test func anInstalledCopyStays() {
        for path in ["/Applications/Flick.app", "/Applications/Utilities/Flick.app", "/Users/someone/Applications/Flick.app"] {
            guard case .stay = decide(path) else { Issue.record("\(path) moved"); continue }
        }
    }

    @Test func developmentBuildsNeverMove() {
        for path in ["/Users/someone/src/flick/desktop/app/build/Flick.app",
                     "/Users/someone/src/flick/desktop/app/build.noindex/Flick.app",
                     "/Users/someone/src/flick/desktop/app/build.noindex/shots-app/Flick.app",
                     "/Users/someone/src/flick/desktop/build/release-mac/Flick.app",
                     "/Users/someone/src/flick/desktop/build.noindex/release-mac/Flick.app",
                     "/Users/someone/src/flick/desktop/app/.build/debug/Flick.app"] {
            #expect(decide(path) == .stay("a development build"), "\(path)")
        }
        // A folder that merely starts with "build" is not a build folder.
        #expect(decide("/Users/someone/builds/Flick.app") == .move(to: system))
    }

    @Test func flickNoMoveKeepsAnyCopyWhereItIs() {
        #expect(decide("/Users/someone/Downloads/Flick.app", env: ["FLICK_NO_MOVE": "1"]) == .stay("FLICK_NO_MOVE=1"))
        #expect(decide("/Users/someone/Downloads/Flick.app", env: ["FLICK_NO_MOVE": "0"]) == .move(to: system))
    }

    @Test func onlyAnAppBundleMoves() {
        #expect(decide("/Users/someone/src/flick/desktop/app/.build/debug") == .stay("not an app bundle"))
    }

    @Test func anOlderFlickInApplicationsIsReplaced() {
        let old = ["/Applications/Flick.app": Install.Installed(bundleID: id, version: "0.2.1")]
        #expect(decide("/Users/someone/Downloads/Flick.app", installed: old) == .move(to: system))
        let unreadable = ["/Applications/Flick.app": Install.Installed(bundleID: id, version: "?")]
        #expect(decide("/Users/someone/Downloads/Flick.app", installed: unreadable) == .move(to: system))
    }

    @Test func theSameOrANewerInstalledFlickIsOpenedInstead() {
        for v in ["0.2.2", "0.3.0"] {
            let there = ["/Applications/Flick.app": Install.Installed(bundleID: id, version: v)]
            #expect(decide("/Users/someone/Downloads/Flick.app", installed: there) == .openInstalled(system), "\(v)")
        }
    }

    @Test func anotherAppNamedFlickIsNeverReplaced() {
        let other = ["/Applications/Flick.app": Install.Installed(bundleID: "com.example.flick", version: "9.0.0")]
        #expect(decide("/Users/someone/Downloads/Flick.app", installed: other)
            == .stay("/Applications/Flick.app is another app (com.example.flick)"))
    }

    @Test func aTestCanPointTheMoveAtItsOwnFolder() {
        let env = ["FLICK_INSTALL_DIR": "/tmp/t/Apps"]
        #expect(decide("/tmp/t/Downloads/Flick.app", env: env, writable: ["/tmp/t/Apps"])
            == .move(to: app("/tmp/t/Apps/Flick.app")))
        guard case .stay = decide("/tmp/t/Apps/Flick.app", env: env, writable: ["/tmp/t/Apps"]) else {
            Issue.record("the copy in FLICK_INSTALL_DIR moved"); return
        }
    }
}
