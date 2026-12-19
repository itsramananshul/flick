import AppKit
import Combine
import CoreGraphics
import FlickCore
import Foundation
import Security
import SwiftUI

/// Settings > Updates: checks GitHub Releases on launch, about every hour, on
/// wake from sleep, when the Updates page opens and on
/// "Check now"; Install downloads the Mac build, checks its SHA-256, its bundle
/// and its signer, and hands over to a detached helper that swaps the app and
/// starts the new one, keeping the old copy until the new one runs.
@MainActor
final class Updater: ObservableObject {
    static let shared = Updater(defaults: AppState.store)

    enum Phase: Equatable {
        case idle
        case checking
        case upToDate(String)
        /// A newer release without a Mac build (yet): nothing to install.
        case noMacBuild(String)
        case available(String)
        case downloading(String)
        /// Downloaded and checked; restarts when Flick and the user are idle.
        case ready(String)
        case installing(String)
        case failed(String)
    }

    @Published private(set) var phase: Phase = .idle
    @Published private(set) var lastChecked: Date?
    /// Install a checked update by itself, restarting only while idle.
    @Published var automatic: Bool { didSet { defaults.set(automatic, forKey: "autoUpdate") } }

    /// What keeps an automatic restart waiting.
    enum Busy: Equatable {
        /// A task really runs: waited for as long as it takes.
        case task
        /// Anything else is over within `stuckAfter`, or stuck.
        case other(String)
        var reason: String { if case let .other(why) = self { return why } else { return "a task is running" } }
    }
    /// What Flick is doing, nil when nothing; AppState sets it.
    var busy: () -> Busy? = { nil }
    /// Stops the running task and releases every key and button; AppState sets it.
    var stopTask: () -> Void = {}
    static let stuckAfter: TimeInterval = 600
    private var otherSince: TimeInterval?
    private var waitLogged: String?
    // Replaced in tests.
    var log: (String) -> Void = { AppLog.write("update: \($0)") }
    var fetch: (URLRequest) async throws -> (Data, URLResponse) = { try await URLSession.shared.data(for: $0) }
    var random: () -> Double = { Double.random(in: 0..<1) }
    var wallClock: () -> Date = { Date() }
    /// Tests: stands in for downloading and checking an offered version.
    var fetchApp: ((Offer) async throws -> URL)?
    typealias Offer = (version: String, app: GitHubRelease.Asset, sums: GitHubRelease.Asset)
    /// The last answer GitHub gave and its ETag: sent back as If-None-Match,
    /// so an unchanged release costs nothing of GitHub's limit.
    private var etag: String?
    private var lastRelease: GitHubRelease?
    private var offeredRelease: GitHubRelease?
    var now: () -> TimeInterval = { ProcessInfo.processInfo.systemUptime }
    var userIdle: () -> TimeInterval = {
        CGEventSource.secondsSinceLastEventType(.combinedSessionState, eventType: CGEventType(rawValue: ~0)!)
    }
    var handOver: (URL, URL, URL) throws -> Void = { try Updater.handOver(staging: $0, current: $1, new: $2) }
    var quit: () -> Void = { Quitting.now() }
    /// How long the user must have left the keyboard and pointer alone before
    /// an automatic restart.
    static let userIdleBeforeRestart: TimeInterval = 120

    let current: String
    let appURL: URL
    private var offer: Offer?
    var staged: (version: String, app: URL)?
    /// Why the last update was rolled back.
    @Published private(set) var lastFailure: String?
    let defaults: UserDefaults
    private var timer: Timer?
    private var idleTimer: Timer?
    private var working = false

    /// The release to compare with: GitHub's latest, or a test's own feed.
    let feed: URL

    init(bundle: Bundle = .main, feed: URL? = nil, automatic: Bool? = nil, app: URL? = nil, defaults: UserDefaults = .standard) {
        current = bundle.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? Flick.version
        appURL = app ?? bundle.bundleURL
        self.defaults = defaults
        // FLICK_UPDATE_FEED: a test's own release, only for a copy built in the repository.
        let test = Install.isDevelopmentBuild(bundle.bundleURL)
            ? ProcessInfo.processInfo.environment["FLICK_UPDATE_FEED"].flatMap(URL.init(string:)) : nil
        self.feed = feed ?? test ?? Updates.latestURL
        self.automatic = automatic ?? defaults.object(forKey: "autoUpdate") as? Bool ?? true
    }

    /// Checks 5 s after launch, then about every hour (`Updates.nextCheck`),
    /// and 10 s after the Mac wakes (the network needs a moment).
    func start() {
        guard timer == nil else { return }
        // A helper that had to put this version back: say so, and leave that
        // version to the user's click instead of trying it again and again.
        if let why = try? String(contentsOf: stagingDir.appendingPathComponent("swap.sh.failed"), encoding: .utf8), !why.isEmpty {
            lastFailure = "The last update didn't work: \(why)."
            log("the last update failed: \(why)")
            defaults.set(defaults.string(forKey: "updateTried"), forKey: "updateFailed")
        }
        // What the last update left beside the app (its helper and an empty folder).
        try? FileManager.default.removeItem(at: stagingDir)
        DispatchQueue.main.asyncAfter(deadline: .now() + 5) { [weak self] in Task { await self?.check() } }
        scheduleNext()
        wakeObserver = NSWorkspace.shared.notificationCenter.addObserver(
            forName: NSWorkspace.didWakeNotification, object: nil, queue: .main
        ) { [weak self] _ in
            DispatchQueue.main.asyncAfter(deadline: .now() + 10) { Task { @MainActor in await self?.checkIfStale() } }
        }
    }
    private var wakeObserver: NSObjectProtocol?

    private func scheduleNext() {
        timer?.invalidate()
        timer = Timer.scheduledTimer(withTimeInterval: Updates.nextCheck(random: random()), repeats: false) { [weak self] _ in
            Task { @MainActor in
                await self?.check()
                self?.scheduleNext()
            }
        }
    }

    /// Waking up and opening Settings > Updates: a check, unless one was made
    /// in the last few minutes.
    func checkIfStale() async {
        if let last = lastChecked, wallClock().timeIntervalSince(last) < Updates.freshFor { return }
        await check()
    }

    var statusLine: String {
        switch phase {
        case .idle: return "Flick \(current)"
        case .checking: return "Checking for updates…"
        case let .upToDate(v): return "Flick is up to date (v\(v))"
        case let .noMacBuild(v): return "Flick is up to date (v\(current)); version \(v) has no Mac build yet"
        case let .available(v): return "Version \(v) is available"
        case let .downloading(v): return "Downloading version \(v)…"
        case let .ready(v): return "Version \(v) is ready; Flick restarts when you're away"
        case let .installing(v): return "Restarting into version \(v)…"
        case let .failed(why): return why
        }
    }

    private func complete(_ check: Updates.Check) async throws -> Bool {
        guard case let .available(_, app, sums) = check else { return false }
        let request = URLRequest(url: sums.url, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 20)
        let (data, response) = try await fetch(request)
        guard (response as? HTTPURLResponse)?.statusCode == 200,
              let text = String(data: data, encoding: .utf8) else { throw UpdateError("Couldn’t read SHA256SUMS.txt") }
        return Updates.checksum(for: app.name, in: text) != nil
    }

    // Cache only /latest under its ETag. An older release or checksum
    // can gain a Mac build while /latest still returns 304.
    private func select(_ latest: GitHubRelease) async throws -> (GitHubRelease, Updates.Check) {
        let check = try Updates.check(current: current, release: latest)
        if case .upToDate = check { return (latest, check) }
        if try await complete(check) { return (latest, check) }
        var releases: [GitHubRelease] = []
        var page = 1
        while true {
            let base = feed.deletingLastPathComponent().absoluteString.trimmingCharacters(in: CharacterSet(charactersIn: "/"))
            guard let url = URL(string: base + "?per_page=100&page=\(page)") else { throw UpdateError("Invalid release feed") }
            var req = URLRequest(url: url, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 20)
            req.setValue("Flick-updater", forHTTPHeaderField: "User-Agent")
            let (data, response) = try await fetch(req)
            guard let http = response as? HTTPURLResponse, http.statusCode == 200 else {
                throw UpdateError("Couldn’t load the release list")
            }
            releases += try JSONDecoder().decode([GitHubRelease].self, from: data)
            guard http.value(forHTTPHeaderField: "Link")?.contains("rel=\"next\"") == true else { break }
            page += 1
        }
        for release in Updates.candidates(releases, newerThan: current) {
            let candidate = try Updates.check(current: current, release: release)
            if try await complete(candidate) { return (release, candidate) }
        }
        return (latest, .noMacBuild(ReleaseVersion(latest.tag)?.description ?? latest.tag))
    }

    func check() async {
        guard !working, !restarting else { return }
        // A version that waits to be installed stays on offer while a newer
        // one is looked for: only a newer one changes anything.
        let waiting: String? = { if case let .ready(v) = phase { return v } else { return nil } }()
        if waiting == nil { phase = .checking }
        do {
            var req = URLRequest(url: feed, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 20)
            req.setValue("application/vnd.github+json", forHTTPHeaderField: "Accept")
            req.setValue("Flick-updater", forHTTPHeaderField: "User-Agent")
            if let etag, lastRelease != nil { req.setValue(etag, forHTTPHeaderField: "If-None-Match") }
            let (data, response) = try await fetch(req)
            lastChecked = wallClock()
            let http = response as? HTTPURLResponse
            let code = http?.statusCode ?? 0
            if code == 404 {  // no release yet
                if waiting == nil { phase = .upToDate(current) }
                return
            }
            let release: GitHubRelease
            if code == 304, let same = lastRelease {
                release = same
            } else {
                guard code == 200 else { throw UpdateError("GitHub answered \(code)") }
                release = try JSONDecoder().decode(GitHubRelease.self, from: data)
                etag = http?.value(forHTTPHeaderField: "ETag")
                lastRelease = release
            }
            let (selected, result) = try await select(release)
            switch result {
            case let .upToDate(v):
                guard waiting == nil else { return }
                offer = nil
                phase = .upToDate(v)
            case let .noMacBuild(v):
                guard waiting == nil else { return }
                offer = nil
                phase = .noMacBuild(v)
            case let .available(v, app, sums):
                if let waiting {
                    guard let next = ReleaseVersion(v), let ready = ReleaseVersion(waiting), next > ready else {
                        if v == waiting { offeredRelease = selected }
                        return
                    }
                    // Newer than the one that waits: that one is dropped.
                    log("version \(v) is out; it takes the place of \(waiting), which was waiting")
                    idleTimer?.invalidate()
                    staged = nil
                }
                stripFailure = nil
                offeredRelease = selected
                offer = (v, app, sums)
                phase = .available(v)
                if automatic, v != defaults.string(forKey: "updateFailed") { await install(now: false) }
            }
        } catch {
            lastChecked = wallClock()
            if waiting == nil { phase = .failed("Couldn't check for updates: \(Self.describe(error))") }
        }
    }

    // Deliberately per launch. Later never cancels the background download or idle restart.
    @Published private var deferred: (version: String, day: Date)?
    @Published private(set) var requestedFromStrip = false

    private var stripFailure: (version: String, line: String)?

    var notice: (version: String, highlight: String, failed: Bool)? {
        let version: String
        switch phase {
        case .available(let v), .downloading(let v), .ready(let v), .installing(let v): version = v
        case .failed:
            guard let stripFailure else { return nil }
            version = stripFailure.version
        default: return nil
        }
        guard let release = offeredRelease, defaults.string(forKey: "updateFailed") != version else { return nil }
        if let deferred, deferred.version == version,
           Calendar.current.isDate(deferred.day, inSameDayAs: wallClock()) { return nil }
        if case .failed = phase, let stripFailure { return (version, stripFailure.line, true) }
        return (version, release.highlight, false)
    }

    func later(_ version: String) {
        guard notice?.version == version else { return }
        deferred = (version, wallClock())
    }

    func updateFromStrip(_ version: String) async {
        guard notice?.version == version, !requestedFromStrip, busy() == nil else { return }
        stripFailure = nil
        requestedFromStrip = true
        await install(now: true)
    }

    /// Install: download and check, then restart. `now` (the buttons) always
    /// restarts, stopping a running task first; by itself Flick waits until
    /// it and the user are idle.
    func install(now: Bool) async {
        if now { wantsNow = true }  // a click during the automatic download counts
        guard !working else { return }
        if let s = staged, !FileManager.default.fileExists(atPath: s.app.path) { staged = nil }  // removed meanwhile
        if staged == nil {
            guard let offer else {
                wantsNow = false
                requestedFromStrip = false
                if now { phase = .failed("The downloaded update is gone. Check again.") }
                return
            }
            working = true
            defer { working = false }
            phase = .downloading(offer.version)
            do {
                if let fetchApp { staged = (offer.version, try await fetchApp(offer)) } else { staged = (offer.version, try await download(offer)) }
            } catch {
                wantsNow = false
                if requestedFromStrip { stripFailure = (offer.version, "The update didn't download. Try again.") }
                requestedFromStrip = false
                phase = .failed("Update not installed: \(Self.describe(error))")
                return
            }
        }
        guard let staged else { return }
        if wantsNow {
            wantsNow = false
            restart(into: staged.app, version: staged.version, why: "the user clicked", stopRunningTask: !requestedFromStrip)
            return
        }
        phase = .ready(staged.version)
        waitForIdle()
    }
    private var wantsNow = false
    /// A checked download is there: a failed restart can be tried again.
    var canRestart: Bool { staged != nil }

    private func waitForIdle() {
        idleTimer?.invalidate()
        idleTimer = Timer.scheduledTimer(withTimeInterval: 15, repeats: true) { [weak self] _ in
            Task { @MainActor in self?.restartIfIdle() }
        }
    }

    /// One look at whether the automatic restart can happen; says why not,
    /// once per reason.
    func restartIfIdle() {
        guard let staged, case .ready = phase else { return }
        var waits: String?
        switch busy() {
        case .task?:
            otherSince = nil
            waits = Busy.task.reason
        case .other(let why)?:
            let since = otherSince ?? now()
            otherSince = since
            if now() - since < Self.stuckAfter { waits = why } else { log("\(why) for \(Int(Self.stuckAfter / 60)) minutes: taken as stuck") }
        case nil: otherSince = nil
        }
        if waits == nil, userIdle() < Self.userIdleBeforeRestart { waits = "the Mac is in use" }
        if let waits {
            if waits != waitLogged { log("version \(staged.version) is ready and waits: \(waits)") }
            waitLogged = waits
            return
        }
        idleTimer?.invalidate()
        restart(into: staged.app, version: staged.version, why: "nothing runs and the user is away")
    }

    /// Where a download unpacks: beside the app, so the swap is a rename on one volume.
    var stagingDir: URL { appURL.deletingLastPathComponent().appendingPathComponent(".Flick-update", isDirectory: true) }

    private func download(_ offer: Offer) async throws -> URL {
        let fm = FileManager.default
        guard fm.isWritableFile(atPath: appURL.deletingLastPathComponent().path) else {
            throw UpdateError("Flick can't write to \(appURL.deletingLastPathComponent().path)")
        }
        guard offer.app.size <= Updates.maxDownload else { throw Updates.Problem.tooLarge(offer.app.size) }
        try? fm.removeItem(at: stagingDir)
        try fm.createDirectory(at: stagingDir, withIntermediateDirectories: true)
        let (sumsData, sumsResponse) = try await URLSession.shared.data(from: offer.sums.url)
        guard (sumsResponse as? HTTPURLResponse)?.statusCode == 200, let sums = String(data: sumsData, encoding: .utf8) else {
            throw UpdateError("couldn't download SHA256SUMS.txt")
        }
        let (tmp, response) = try await URLSession.shared.download(from: offer.app.url)
        guard (response as? HTTPURLResponse)?.statusCode == 200 else { throw UpdateError("couldn't download \(offer.app.name)") }
        let zip = stagingDir.appendingPathComponent(offer.app.name)
        try fm.moveItem(at: tmp, to: zip)
        try Updates.verify(zip, named: offer.app.name, sums: sums)
        let unpacked = stagingDir.appendingPathComponent("unpacked", isDirectory: true)
        try Self.run("/usr/bin/ditto", ["-x", "-k", zip.path, unpacked.path])
        try? fm.removeItem(at: zip)
        let app = unpacked.appendingPathComponent("Flick.app", isDirectory: true)
        try Updates.checkBundle(app, version: offer.version)
        try Self.sameSigner(app, as: appURL)
        _ = try? Self.run("/usr/bin/xattr", ["-dr", "com.apple.quarantine", app.path])
        return app
    }

    /// Starts the detached helper, then quits; the helper waits for this
    /// process to exit before it touches the app.
    private func restart(into app: URL, version: String, why: String, stopRunningTask: Bool = false) {
        guard !restarting else { return }
        restarting = true
        phase = .installing(version)  // "Restarting…", before anything that takes time
        log("restarting into \(version): \(why)")
        defaults.set(version, forKey: "updateTried")
        DispatchQueue.main.async { [self] in
            // A task may have started while the strip was downloading.
            let taskRunning = busy() == .task
            if !stopRunningTask && taskRunning {
                restarting = false
                requestedFromStrip = false
                phase = .ready(version)
                if automatic { waitForIdle() }
                return
            }
            if taskRunning { stopTask() }
            do {
                try handOver(stagingDir, appURL, app)
            } catch {
                restarting = false
                if requestedFromStrip { stripFailure = (version, "Flick couldn't restart. Try again.") }
                requestedFromStrip = false
                log("the restart failed: \(Self.describe(error))")
                phase = .failed("Flick couldn't restart into version \(version): \(Self.describe(error))")
                return
            }
            // A moment for the window to show it, and for the brain to hear of the stop.
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.4) { [self] in quit() }
        }
    }
    private var restarting = false

    /// Writes the swap helper into `staging` and starts it detached: once
    /// this process exits it puts `new` in place of `current` (keeping the old
    /// copy until the new one runs) and starts it. `origin`, a copy that moved
    /// itself in, is removed after that.
    static func handOver(staging: URL, current: URL, new: URL, origin: URL? = nil) throws {
        let script = staging.appendingPathComponent("swap.sh")
        let backup = current.deletingLastPathComponent().appendingPathComponent(".Flick-backup.app", isDirectory: true)
        let log = AppLog.file
        try? FileManager.default.createDirectory(at: log.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Updates.swapScript.write(to: script, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: script.path)
        var args = [String(getpid()), current.path, new.path, backup.path, log.path]
        if let origin { args += ["8", origin.path] }
        // `sh -c '... &'` exits at once, so the helper belongs to launchd, not to Flick.
        let started = staging.appendingPathComponent("swap.sh.started")
        try? FileManager.default.removeItem(at: started)
        try run("/bin/sh", ["-c", "nohup /bin/sh \"$0\" \"$@\" >/dev/null 2>&1 &", script.path] + args)
        // Flick quits only for a helper that runs.
        for _ in 0..<60 where !FileManager.default.fileExists(atPath: started.path) { usleep(50_000) }
        guard FileManager.default.fileExists(atPath: started.path) else { throw UpdateError("the update helper did not start") }
    }

    // MARK: - checks

    /// Throws unless both apps are validly signed with the same leaf certificate.
    static func sameSigner(_ candidate: URL, as running: URL) throws {
        guard let mine = try leafCertificate(running) else { throw Updates.Problem.unsigned }
        guard let theirs = try leafCertificate(candidate, validate: true), theirs == mine else {
            throw Updates.Problem.wrongSigner
        }
    }

    static func leafCertificate(_ app: URL, validate: Bool = false) throws -> Data? {
        var code: SecStaticCode?
        guard SecStaticCodeCreateWithPath(app as CFURL, [], &code) == errSecSuccess, let code else {
            throw Updates.Problem.notFound("a code signature")
        }
        if validate {
            let flags = SecCSFlags(rawValue: kSecCSCheckAllArchitectures | kSecCSStrictValidate | kSecCSCheckNestedCode)
            guard SecStaticCodeCheckValidity(code, flags, nil) == errSecSuccess else { throw Updates.Problem.wrongSigner }
        }
        var info: CFDictionary?
        guard SecCodeCopySigningInformation(code, SecCSFlags(rawValue: kSecCSSigningInformation), &info) == errSecSuccess,
              let dict = info as? [String: Any],
              let certs = dict[kSecCodeInfoCertificates as String] as? [SecCertificate], let leaf = certs.first else {
            return nil  // ad-hoc: no certificate
        }
        return SecCertificateCopyData(leaf) as Data
    }

    @discardableResult
    static func run(_ tool: String, _ args: [String]) throws -> String {
        let p = Process()
        p.executableURL = URL(fileURLWithPath: tool)
        p.arguments = args
        let out = Pipe()
        p.standardOutput = out
        p.standardError = out
        try p.run()
        let data = out.fileHandleForReading.readDataToEndOfFile()
        p.waitUntilExit()
        let text = String(decoding: data, as: UTF8.self)
        guard p.terminationStatus == 0 else {
            throw UpdateError("\(URL(fileURLWithPath: tool).lastPathComponent) failed: \(text.prefix(200))")
        }
        return text
    }

    /// For `--shot`: show a state without the network.
    func preview(_ p: Phase, checked: Date? = nil) {
        phase = p
        lastChecked = checked
    }

    static func describe(_ error: Error) -> String {
        if let p = error as? Updates.Problem { return p.description }
        if let e = error as? UpdateError { return e.message }
        return error.localizedDescription
    }
}

struct UpdateError: Error {
    let message: String
    init(_ message: String) { self.message = message }
}

/// Quitting for an update must end: the helper waits for this process.
enum Quitting {
    /// What the quit is doing, for the log line when it takes too long.
    nonisolated(unsafe) static var step = "asking the app to quit"
    static let patience: TimeInterval = 6

    /// Quits. After `patience` seconds (a dialog that refuses to close, a
    /// brain or an app that does not answer) it says what held it and ends
    /// the process; SIGTERM releases every key and button first.
    @MainActor static func now() {
        DispatchQueue.global(qos: .userInitiated).asyncAfter(deadline: .now() + patience) {
            AppLog.write("update: Flick was still \(step) after \(Int(patience)) s; ended")
            kill(getpid(), SIGTERM)
            sleep(2)
            kill(getpid(), SIGKILL)
        }
        // AppKit refuses to quit while a sheet or an alert is up.
        for w in NSApp.windows { if let sheet = w.attachedSheet { w.endSheet(sheet) } }
        if NSApp.modalWindow != nil { NSApp.abortModal() }
        NSApp.terminate(nil)
    }
}

/// Settings > Updates.
struct UpdatesPage: View {
    @ObservedObject var updater: Updater
    /// A task runs now: the buttons say that they stop it.
    var taskRunning = false

    var body: some View {
        Form {
            Section(header: FormHeader("This Mac")) {
                LabeledContent {
                    switch updater.phase {
                    case .available:
                        Button(taskRunning ? "Stop task and install" : "Install") { Task { await updater.install(now: true) } }
                    case .ready:
                        restartButton
                    case .failed where updater.canRestart:
                        restartButton
                    case .checking, .downloading, .installing:
                        ProgressView().controlSize(.small)
                    default:
                        Button("Check now") { Task { await updater.check() } }
                    }
                } label: {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(updater.statusLine)
                            .foregroundStyle(isProblem ? P.cutaway : P.ink)
                            .fixedSize(horizontal: false, vertical: true)
                        Text(detail).font(T.callout).foregroundStyle(P.ink2)
                    }
                }
                Toggle(isOn: $updater.automatic) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Install updates automatically")
                        Text("Flick checks when it starts, about every hour, when the Mac wakes and when you open this page. A new version is downloaded and checked, then Flick restarts once nothing is running and you've been away for 2 minutes.")
                            .font(T.callout).foregroundStyle(P.ink2).fixedSize(horizontal: false, vertical: true)
                    }
                }
            }
            Section(header: FormHeader("How updates are checked")) {
                Text("Updates come from Flick's GitHub releases. Each download must match its SHA-256 in the release's SHA256SUMS.txt and be signed with the same certificate as this copy of Flick; otherwise nothing changes. The old version is kept until the new one starts.")
                    .font(T.callout).foregroundStyle(P.ink2).fixedSize(horizontal: false, vertical: true)
                Link("Flick releases", destination: URL(string: "https://github.com/\(Updates.repository)/releases")!)
                    .font(T.callout)
            }
        }
        // Opening the page looks for a new version, unless that was just done.
        .task { await updater.checkIfStale() }
    }

    private var restartButton: some View {
        Button(taskRunning ? "Stop task and restart" : "Restart now") { Task { await updater.install(now: true) } }
    }

    private var isProblem: Bool { if case .failed = updater.phase { return true } else { return false } }

    private var detail: String {
        let version = [updater.lastFailure, "This is version \(updater.current)."].compactMap { $0 }.joined(separator: " ")
        guard let at = updater.lastChecked else { return version }
        let f = DateFormatter()
        f.dateStyle = .none
        f.timeStyle = .short
        return "\(version) Last checked at \(f.string(from: at))."
    }
}

/// `FlickApp --render-updates DIR`: Settings > Updates in each state, to PNG,
/// drawn offscreen like --render-link (nothing on screen, no network).
@MainActor
enum UpdatesRender {
    static let states = ["uptodate", "nomacbuild", "checking", "available", "downloading", "ready", "installing", "failed"]

    static func run(to dir: String) -> Bool {
        let app = NSApplication.shared
        app.setActivationPolicy(.prohibited)
        let out = URL(fileURLWithPath: dir)
        try? FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)
        guard let store = UserDefaults(suiteName: Shots.suite) else { return false }
        store.removePersistentDomain(forName: Shots.suite)
        defer { store.removePersistentDomain(forName: Shots.suite) }
        Shots.isolateSettings(store: store)
        let state = Shots.sample()
        var ok = true
        for name in states {
            Shots.previewUpdateOnMain(name)
            ok = LinkRender.png(SettingsView(state: state, page: .updates), size: SettingsView.size,
                                to: out.appendingPathComponent("mac-settings-updates-\(name).png")) && ok
        }
        return ok
    }
}

/// `Flick --install-update FEED_URL`: compares this copy with the release JSON
/// at FEED_URL (GitHub's releases/latest format) and installs what it offers at
/// once, with no window, through the same download, checks and swap helper as
/// Settings > Updates. For the end-to-end update test on a throwaway copy.
/// Exits 0 when the helper has taken over or nothing is newer, 1 otherwise.
@MainActor
enum UpdateRun {
    static func run(feed: String) {
        guard let url = URL(string: feed), url.scheme != nil else {
            FileHandle.standardError.write(Data("--install-update needs a URL\n".utf8))
            exit(2)
        }
        let app = NSApplication.shared
        app.setActivationPolicy(.prohibited)
        let updater = Updater(feed: url, automatic: false)
        Task { @MainActor in
            await updater.check()
            print(updater.statusLine)
            switch updater.phase {
            case .upToDate, .noMacBuild: exit(0)
            case .available: break
            default: exit(1)
            }
            // Restarts at once: the helper starts and this process quits.
            await updater.install(now: true)
            try? await Task.sleep(for: .seconds(10))  // quits before this is over
            print(updater.statusLine)
            exit(1)
        }
        app.run()
    }
}
