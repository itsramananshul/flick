import Foundation
import Testing
@testable import FlickCore

/// Mac updates from GitHub Releases: which release is offered, which file is
/// downloaded, what a bad download does, and the helper's swap.
@Suite struct UpdatesTests {
    func v(_ s: String) -> ReleaseVersion { ReleaseVersion(s)! }

    @Test func versionsCompareAsNumbersNotText() {
        #expect(v("0.2.0") < v("0.2.1"))
        #expect(v("0.2.9") < v("0.2.10"))
        #expect(v("0.9.0") < v("0.10.0"))
        #expect(v("1.0.0") > v("0.99.99"))
        #expect(v("v0.2.1") == v("0.2.1"))
        #expect(v("0.2.1+build.7") == v("0.2.1"))
        #expect(v("0.3.0-beta.2") < v("0.3.0"))
        #expect(v("0.3.0-beta.2") < v("0.3.0-beta.10"))
        #expect(v("0.3.0-alpha") < v("0.3.0-beta"))
        #expect(v("0.3.0-1") < v("0.3.0-alpha"))
        for bad in ["", "0.2", "0.2.x", "1.2.3.4", "-1.0.0", "0.2.0-", "latest"] {
            #expect(ReleaseVersion(bad) == nil, "\(bad)")
        }
    }

    let base = URL(string: "https://github.com/itsramananshul/flick/releases/download/v0.2.1/")!
    func asset(_ name: String) -> GitHubRelease.Asset { .init(name: name, url: base.appendingPathComponent(name), size: 1000) }
    var fullRelease: GitHubRelease {
        GitHubRelease(tag: "v0.2.1", assets: [asset("Flick-windows-0.2.1.zip"), asset("SHA256SUMS.txt"), asset("Flick-mac-0.2.1.zip")])
    }

    @Test func aNewerReleaseOffersTheMacZipAndItsChecksums() throws {
        let check = try Updates.check(current: "0.2.0", release: fullRelease)
        #expect(check == .available(version: "0.2.1", app: asset("Flick-mac-0.2.1.zip"), sums: asset("SHA256SUMS.txt")))
    }

    @Test func theSameOrAnOlderReleaseIsUpToDate() throws {
        #expect(try Updates.check(current: "0.2.1", release: fullRelease) == .upToDate("0.2.1"))
        #expect(try Updates.check(current: "0.3.0", release: fullRelease) == .upToDate("0.3.0"))
    }

    @Test func draftsAndPrereleasesAreNeverOffered() throws {
        let draft = GitHubRelease(tag: "v0.2.1", draft: true, assets: fullRelease.assets)
        let pre = GitHubRelease(tag: "v0.2.1", prerelease: true, assets: fullRelease.assets)
        let preTag = GitHubRelease(tag: "v0.2.1-rc.1", assets: [asset("Flick-mac-0.2.1-rc.1.zip"), asset("SHA256SUMS.txt")])
        for r in [draft, pre, preTag] { #expect(try Updates.check(current: "0.2.0", release: r) == .upToDate("0.2.0")) }
    }

    @Test func aReleaseWithoutTheMacBuildIsNotOffered() throws {
        let windowsOnly = GitHubRelease(tag: "v0.2.1", assets: [asset("Flick-windows-0.2.1.zip"), asset("SHA256SUMS.txt")])
        #expect(try Updates.check(current: "0.2.0", release: windowsOnly) == .noMacBuild("0.2.1"))
        // Another version's zip in the release is not this release's Mac build.
        let stale = GitHubRelease(tag: "v0.2.1", assets: [asset("Flick-mac-0.2.0.zip"), asset("SHA256SUMS.txt")])
        #expect(try Updates.check(current: "0.2.0", release: stale) == .noMacBuild("0.2.1"))
        let noSums = GitHubRelease(tag: "v0.2.1", assets: [asset("Flick-mac-0.2.1.zip")])
        #expect(try Updates.check(current: "0.2.0", release: noSums) == .noMacBuild("0.2.1"))
    }

    /// A release also holds copies whose names never change, for the download
    /// links on the front page, and the phone app. They come first here, with
    /// other checksums, so picking one by accident would show.
    @Test func filesWithFixedNamesAreNotTakenForTheUpdate() throws {
        let extra = ["Flick-mac.zip", "Flick-windows.zip", "Flick-android.apk", "Flick-android-0.2.1.apk"].map(asset)
        let release = GitHubRelease(tag: "v0.2.1", assets: extra + fullRelease.assets)
        #expect(try Updates.check(current: "0.2.0", release: release)
            == .available(version: "0.2.1", app: asset("Flick-mac-0.2.1.zip"), sums: asset("SHA256SUMS.txt")))
        let (copy, own) = (String(repeating: "a", count: 64), String(repeating: "b", count: 64))
        let sums = "\(copy)  Flick-mac.zip\n\(copy)  Flick-android.apk\n\(own)  Flick-mac-0.2.1.zip\n"
        #expect(Updates.checksum(for: "Flick-mac-0.2.1.zip", in: sums) == own)
        // Alone they are no Mac build and no checksum for one.
        let only = GitHubRelease(tag: "v0.2.1", assets: extra + [asset("SHA256SUMS.txt")])
        #expect(try Updates.check(current: "0.2.0", release: only) == .noMacBuild("0.2.1"))
        #expect(Updates.checksum(for: "Flick-mac-0.2.1.zip", in: "\(copy)  Flick-mac.zip\n") == nil)
    }

    @Test func gitHubsJSONDecodes() throws {
        let json = #"{"tag_name":"v0.2.1","draft":false,"prerelease":false,"assets":[{"name":"SHA256SUMS.txt","size":180,"browser_download_url":"https://example.com/SHA256SUMS.txt"}]}"#
        let r = try JSONDecoder().decode(GitHubRelease.self, from: Data(json.utf8))
        #expect(r.tag == "v0.2.1" && r.assets.first?.name == "SHA256SUMS.txt" && r.assets.first?.size == 180)
    }

    func tempDir() throws -> URL {
        let d = FileManager.default.temporaryDirectory.appendingPathComponent("flick-updates-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: d, withIntermediateDirectories: true)
        return d
    }

    @Test func checksumsMatchByNameAndAWrongFileFails() throws {
        let d = try tempDir()
        defer { try? FileManager.default.removeItem(at: d) }
        let zip = d.appendingPathComponent("Flick-mac-0.2.1.zip")
        try Data("flick".utf8).write(to: zip)
        let good = "d6c3b2a2c1d3c2d0f3f6dd7a5f1f2e3b3d50b3a8b06ef4c7f1dc0ecdb4fe7b0e"
        let real = try Updates.sha256(of: zip)
        #expect(real.count == 64)
        let sums = "\(good)  Flick-windows-0.2.1.zip\n\(real.uppercased()) *Flick-mac-0.2.1.zip\n"
        #expect(Updates.checksum(for: "Flick-mac-0.2.1.zip", in: sums) == real)
        try Updates.verify(zip, named: "Flick-mac-0.2.1.zip", sums: sums)

        let wrong = "\(good)  Flick-mac-0.2.1.zip\n"
        #expect(throws: Updates.Problem.checksumMismatch("Flick-mac-0.2.1.zip")) {
            try Updates.verify(zip, named: "Flick-mac-0.2.1.zip", sums: wrong)
        }
        #expect(throws: Updates.Problem.checksumMissing("Flick-mac-0.2.1.zip")) {
            try Updates.verify(zip, named: "Flick-mac-0.2.1.zip", sums: "\(good)  Flick-windows-0.2.1.zip\n")
        }
        // A short or non-hex "checksum" is no checksum.
        #expect(Updates.checksum(for: "Flick-mac-0.2.1.zip", in: "abc  Flick-mac-0.2.1.zip") == nil)
    }

    /// A fake Flick.app whose executable writes its version to `ran` and stays up
    /// (or exits at once when `crash`).
    func fakeApp(at url: URL, version: String, id: String = "dev.flick.desktop", ran: URL, crash: Bool = false) throws {
        let macos = url.appendingPathComponent("Contents/MacOS")
        try FileManager.default.createDirectory(at: macos, withIntermediateDirectories: true)
        let plist: [String: Any] = ["CFBundleIdentifier": id, "CFBundleShortVersionString": version]
        try PropertyListSerialization.data(fromPropertyList: plist, format: .xml, options: 0)
            .write(to: url.appendingPathComponent("Contents/Info.plist"))
        let body = crash ? "echo \(version) >> '\(ran.path)'; exit 1" : "echo \(version) >> '\(ran.path)'; echo $$ > '\(ran.path).pid'; exec sleep 30"
        let exe = macos.appendingPathComponent("Flick")
        try "#!/bin/sh\n\(body)\n".write(to: exe, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: exe.path)
    }

    @Test func theBundleCheckWantsFlicksIdAndThePromisedVersion() throws {
        let d = try tempDir()
        defer { try? FileManager.default.removeItem(at: d) }
        let ran = d.appendingPathComponent("ran")
        try fakeApp(at: d.appendingPathComponent("a/Flick.app"), version: "0.2.1", ran: ran)
        try Updates.checkBundle(d.appendingPathComponent("a/Flick.app"), version: "0.2.1")
        #expect(throws: Updates.Problem.wrongVersion(expected: "0.2.2", found: "0.2.1")) {
            try Updates.checkBundle(d.appendingPathComponent("a/Flick.app"), version: "0.2.2")
        }
        try fakeApp(at: d.appendingPathComponent("b/Flick.app"), version: "0.2.1", id: "com.example.other", ran: ran)
        #expect(throws: Updates.Problem.wrongBundle("com.example.other")) {
            try Updates.checkBundle(d.appendingPathComponent("b/Flick.app"), version: "0.2.1")
        }
    }

    /// Runs the helper as Flick does, for an "old Flick" that is the given pid.
    func swap(_ d: URL, pid: Int32, settle: String = "1", origin: URL? = nil) throws -> Int32 {
        let script = d.appendingPathComponent("swap.sh")
        try Updates.swapScript.write(to: script, atomically: true, encoding: .utf8)
        let p = Process()
        p.executableURL = URL(fileURLWithPath: "/bin/sh")
        p.arguments = [script.path, String(pid), d.appendingPathComponent("Flick.app").path,
                       d.appendingPathComponent("stage/Flick.app").path, d.appendingPathComponent(".Flick-backup.app").path,
                       d.appendingPathComponent("log").path, settle] + (origin.map { [$0.path] } ?? [])
        try p.run()
        p.waitUntilExit()
        return p.terminationStatus
    }

    func installedVersion(_ d: URL) -> String? {
        let data = try? Data(contentsOf: d.appendingPathComponent("Flick.app/Contents/Info.plist"))
        let info = data.flatMap { try? PropertyListSerialization.propertyList(from: $0, format: nil) as? [String: Any] }
        return info?["CFBundleShortVersionString"] as? String
    }

    /// The started app writes `ran` itself, a moment after the helper returns.
    func eventually(_ ran: URL, _ want: String) -> Bool {
        for _ in 0..<30 {
            if (try? String(contentsOf: ran, encoding: .utf8)) == want { return true }
            Thread.sleep(forTimeInterval: 0.1)
        }
        return false
    }

    func stopStarted(_ ran: URL) {
        // Only the fake app that survived startup records its pid.
        guard let text = try? String(contentsOf: ran.appendingPathExtension("pid"), encoding: .utf8),
              let pid = pid_t(text.trimmingCharacters(in: .whitespacesAndNewlines)), pid > 1 else { return }
        kill(pid, SIGTERM)
    }

    @Test func theHelperWaitsForFlickToQuitThenSwapsAndStartsTheNewOne() throws {
        let d = try tempDir()
        let ran = d.appendingPathComponent("ran")
        defer { stopStarted(ran); try? FileManager.default.removeItem(at: d) }
        try fakeApp(at: d.appendingPathComponent("Flick.app"), version: "0.2.0", ran: ran)
        try fakeApp(at: d.appendingPathComponent("stage/Flick.app"), version: "0.2.1", ran: ran)
        // The "running Flick": quits a moment after the helper starts.
        let old = Process()
        old.executableURL = URL(fileURLWithPath: "/bin/sleep")
        old.arguments = ["0.5"]
        try old.run()
        #expect(try swap(d, pid: old.processIdentifier) == 0)
        #expect(!old.isRunning)  // it waited for the old one
        #expect(installedVersion(d) == "0.2.1")
        #expect(eventually(ran, "0.2.1\n"))
        #expect(!FileManager.default.fileExists(atPath: d.appendingPathComponent(".Flick-backup.app").path))
        #expect(!FileManager.default.fileExists(atPath: d.appendingPathComponent("stage/Flick.app").path))
        let log = try String(contentsOf: d.appendingPathComponent("log"), encoding: .utf8)
        #expect(log.contains("the new Flick is running"))
    }

    @Test func aNewVersionThatStopsAtOnceIsRolledBack() throws {
        let d = try tempDir()
        let ran = d.appendingPathComponent("ran")
        defer { stopStarted(ran); try? FileManager.default.removeItem(at: d) }
        try fakeApp(at: d.appendingPathComponent("Flick.app"), version: "0.2.0", ran: ran)
        try fakeApp(at: d.appendingPathComponent("stage/Flick.app"), version: "0.2.1", ran: ran, crash: true)
        #expect(try swap(d, pid: 999_999) == 1)
        #expect(installedVersion(d) == "0.2.0")
        // The new one ran and stopped; the old one was started again.
        #expect(eventually(ran, "0.2.1\n0.2.0\n"))
        let log = try String(contentsOf: d.appendingPathComponent("log"), encoding: .utf8)
        #expect(log.contains("the old one is back"))
    }

    /// A copy that moves itself into Applications: nothing is installed yet,
    /// and the copy it came from goes once the new one runs.
    @Test func aFirstInstallNeedsNoOldCopyAndRemovesTheOrigin() throws {
        let d = try tempDir()
        let ran = d.appendingPathComponent("ran")
        defer { stopStarted(ran); try? FileManager.default.removeItem(at: d) }
        let origin = d.appendingPathComponent("Downloads/Flick.app")
        try fakeApp(at: origin, version: "0.2.1", ran: ran)
        try fakeApp(at: d.appendingPathComponent("stage/Flick.app"), version: "0.2.1", ran: ran)
        #expect(try swap(d, pid: 999_999, origin: origin) == 0)
        #expect(installedVersion(d) == "0.2.1")
        #expect(eventually(ran, "0.2.1\n"))
        #expect(!FileManager.default.fileExists(atPath: origin.path))
        #expect(!FileManager.default.fileExists(atPath: d.appendingPathComponent(".Flick-backup.app").path))
        let log = try String(contentsOf: d.appendingPathComponent("log"), encoding: .utf8)
        #expect(log.contains("the new Flick is running"))
    }

    @Test func aFirstInstallThatStopsAtOnceLeavesTheOriginAlone() throws {
        let d = try tempDir()
        let ran = d.appendingPathComponent("ran")
        defer { stopStarted(ran); try? FileManager.default.removeItem(at: d) }
        let origin = d.appendingPathComponent("Downloads/Flick.app")
        try fakeApp(at: origin, version: "0.2.1", ran: ran)
        try fakeApp(at: d.appendingPathComponent("stage/Flick.app"), version: "0.2.1", ran: ran, crash: true)
        #expect(try swap(d, pid: 999_999, origin: origin) == 1)
        #expect(!FileManager.default.fileExists(atPath: d.appendingPathComponent("Flick.app").path))
        #expect(FileManager.default.fileExists(atPath: origin.path))
        let log = try String(contentsOf: d.appendingPathComponent("log"), encoding: .utf8)
        #expect(log.contains("it is removed again"))
    }
}
