import Foundation
import Testing
@testable import FlickApp
@testable import FlickClient
@testable import FlickCore

/// Settings > Updates with a downloaded update: what a click and the
/// automatic restart do. No app quits and no helper starts.
@MainActor
private final class Ready {
    let updater: Updater
    let dir: URL
    var events: [String] = []
    var log: [String] = []
    var busy: Updater.Busy?
    var away: TimeInterval = 0
    var now: TimeInterval = 1_000
    var refuse: String?

    init() throws {
        dir = FileManager.default.temporaryDirectory.appendingPathComponent("flick-updater-\(UUID().uuidString)")
        let new = dir.appendingPathComponent(".Flick-update/unpacked/Flick.app")
        try FileManager.default.createDirectory(at: new, withIntermediateDirectories: true)
        let suite = "dev.flick.desktop.updater-tests-\(UUID().uuidString)"
        updater = Updater(feed: URL(string: "http://127.0.0.1:9/none")!, automatic: true,
                          app: dir.appendingPathComponent("Flick.app"), defaults: UserDefaults(suiteName: suite)!)
        UserDefaults.standard.removePersistentDomain(forName: suite)
        updater.staged = ("9.9.9", new)
        updater.preview(.ready("9.9.9"))
        updater.busy = { [unowned self] in self.busy }
        updater.stopTask = { [unowned self] in self.events.append("stop task"); self.busy = nil }
        updater.handOver = { [unowned self] _, _, _ in
            if let refuse = self.refuse { throw UpdateError(refuse) }
            self.events.append("hand over")
        }
        updater.quit = { [unowned self] in self.events.append("quit") }
        updater.userIdle = { [unowned self] in self.away }
        updater.now = { [unowned self] in self.now }
        updater.log = { [unowned self] in self.log.append($0) }
    }

    func settle(_ want: Int) async {
        for _ in 0..<500 where events.count < want { try? await Task.sleep(nanoseconds: 10_000_000) }
    }
    deinit { try? FileManager.default.removeItem(at: dir) }
}

@MainActor @Test(arguments: [nil, .other("the brain says \"Thinking\""), .other("the user is speaking")] as [Updater.Busy?])
func restartNowRestartsWhateverTheLabelSays(_ busy: Updater.Busy?) async throws {
    let r = try Ready()
    r.busy = busy
    await r.updater.install(now: true)
    #expect(r.updater.phase == .installing("9.9.9"), "shown at once")
    #expect(r.updater.statusLine == "Restarting into version 9.9.9…")
    await r.settle(2)
    #expect(r.events == ["hand over", "quit"])
}

@MainActor @Test func restartNowStopsARunningTaskFirst() async throws {
    let r = try Ready()
    r.busy = .task
    await r.updater.install(now: true)
    await r.updater.install(now: true)  // an impatient second click
    await r.settle(3)
    #expect(r.events == ["stop task", "hand over", "quit"])
}

@MainActor @Test func aFailedHandOverSaysSoAndCanBeTriedAgain() async throws {
    let r = try Ready()
    r.refuse = "the update helper did not start"
    await r.updater.install(now: true)
    for _ in 0..<200 where r.log.count < 2 { try await Task.sleep(nanoseconds: 10_000_000) }
    #expect(r.updater.phase == .failed("Flick couldn't restart into version 9.9.9: the update helper did not start"))
    #expect(r.events.isEmpty && r.updater.canRestart)
    r.refuse = nil
    await r.updater.install(now: true)
    await r.settle(2)
    #expect(r.events == ["hand over", "quit"])
}

@MainActor @Test func aDownloadThatIsGoneIsSaid() async throws {
    let r = try Ready()
    try FileManager.default.removeItem(at: r.updater.staged!.app)
    await r.updater.install(now: true)
    #expect(r.updater.phase == .failed("The downloaded update is gone. Check again."))
}

@MainActor @Test func theAutomaticRestartWaitsForATaskAndSaysWhyOnce() async throws {
    let r = try Ready()
    r.busy = .task
    r.away = 9_000
    for _ in 0..<100 { r.now += 600; r.updater.restartIfIdle() }
    #expect(r.events.isEmpty)
    #expect(r.log == ["version 9.9.9 is ready and waits: a task is running"])
    r.busy = nil
    r.away = 5
    r.updater.restartIfIdle()
    #expect(r.log.last == "version 9.9.9 is ready and waits: the Mac is in use")
    r.away = 121
    r.updater.restartIfIdle()
    await r.settle(2)
    #expect(r.events == ["hand over", "quit"])
}

@MainActor @Test func aStuckStateDoesNotBlockTheAutomaticRestartForever() async throws {
    let r = try Ready()
    r.busy = .other("Flick is speaking")
    r.away = 9_000
    r.updater.restartIfIdle()
    r.now += 599
    r.updater.restartIfIdle()
    #expect(r.events.isEmpty)
    r.now += 2
    r.updater.restartIfIdle()
    await r.settle(2)
    #expect(r.events == ["hand over", "quit"] && r.log.contains { $0.contains("taken as stuck") })
}

@MainActor @Test func theHelperIsKnownToRunBeforeFlickQuits() throws {
    let r = try Ready()
    let staging = r.dir.appendingPathComponent(".Flick-update")
    // No app to swap: the helper says it started, then waits for this test's process.
    try Updater.handOver(staging: staging, current: r.dir.appendingPathComponent("Flick.app"),
                         new: staging.appendingPathComponent("unpacked/Flick.app"))
    let marker = staging.appendingPathComponent("swap.sh.started")
    let pid = try #require(pid_t(String(contentsOf: marker, encoding: .utf8).trimmingCharacters(in: .whitespacesAndNewlines)))
    try #require(pid > 1)
    #expect(kill(pid, SIGTERM) == 0)
}

@MainActor @Test func aRolledBackVersionIsShown() throws {
    let r = try Ready()
    r.updater.defaults.set("9.9.9", forKey: "updateTried")
    try "the new Flick stopped at once; the old one is back".write(
        to: r.updater.stagingDir.appendingPathComponent("swap.sh.failed"), atomically: true, encoding: .utf8)
    r.updater.start()
    #expect(r.updater.lastFailure == "The last update didn't work: the new Flick stopped at once; the old one is back.")
    #expect(r.updater.defaults.string(forKey: "updateFailed") == "9.9.9")
}

// MARK: - What counts as busy

@MainActor
private func app(_ name: String) -> AppState {
    KeychainStore.service = "dev.flick.desktop.\(name)"
    let store = UserDefaults(suiteName: "dev.flick.desktop.\(name)")!
    store.removePersistentDomain(forName: "dev.flick.desktop.\(name)")
    let s = AppState(store: store)
    s.keyIsSaved = { _ in false }
    s.provider = "OpenAI"
    s.model = "gpt-6-luna"
    s.consent = Disclosure.Consent(accepted: Set(s.recipients(includeLive: true)))
    s.ensureBrain = { _, _ in }
    s.scheduleReconnect = { _, _ in }
    s.flickSpeaking = { false }
    s.tasks = []
    s.session = ClientSession(config: SessionConfig(), overlay: s.overlay)
    s.status = .connected
    s.brainSession = "now"
    s.wire(s.session!)
    return s
}

@MainActor private func thinking(_ s: AppState) throws {
    s.session!.handle(try Envelope(type: EventType.labelUpdated, ts: 0, data: .object(["label": .string("Thinking")])))
}

private func record(_ state: String, run: String) -> TaskRecord {
    TaskRecord(id: UUID().uuidString, run: run, title: "t", state: state, started: Date(), mode: "drive")
}

/// The owner's case: Flick was ended in the middle of a task, the record
/// stayed "active" in history.json, and no restart ever happened again.
@Test func aTaskCutOffInAnEarlierRunIsNotRunning() throws {
    let old = [record("active", run: "old/1"), record("queued", run: "old/2"), record("done", run: "old/3")]
    let loaded = TaskBook.endingUnfinished(try JSONDecoder().decode([TaskRecord].self, from: JSONEncoder().encode(old)))
    #expect(loaded.map(\.state) == ["stopped", "stopped", "done"])
    #expect(loaded[0].ended != nil && loaded[0].notes == [TaskBook.cutOff] && loaded[2].notes.isEmpty)
}

@MainActor @Test func aLostConnectionEndsItsTaskAndItsLabel() throws {
    let s = app("busy-lost")
    s.tasks = [record("active", run: "now/1")]
    try thinking(s)
    #expect(s.busy == .task && s.label == .thinking)
    s.session!.events.disconnected("the brain stopped")
    #expect(s.busy == nil && s.label == .idle && s.tasks[0].state == "stopped")
    #expect(![.thinking, .working, .waiting].contains(s.overlay.model.state))
}

@MainActor @Test func reconnectingOrRefusedConsentLeavesNothingBusy() throws {
    let s = app("busy-consent")
    s.tasks = [record("active", run: "now/1")]
    try thinking(s)
    s.showDisclosure = {}
    s.consent = Disclosure.Consent(accepted: [])
    s.connect()
    #expect(s.status == .off && s.busy == nil && s.overlay.model.state != .thinking)
}

@MainActor @Test func aLabelWithoutATaskIsClearedAfterAMinute() throws {
    let s = app("busy-label")
    var now: TimeInterval = 500
    s.audioClock = { now }
    try thinking(s)
    #expect(s.busy == .other("the brain says \"Thinking\""))
    now += 61
    #expect(s.busy == nil && s.label == .idle && s.overlay.model.state == .idle)
}

@MainActor @Test func stoppingForTheRestartClosesTheTask() throws {
    let s = app("busy-stop")
    s.tasks = [record("active", run: "now/1")]
    try thinking(s)
    var nack: Envelope?
    s.session!.connection.sentTap = { if $0.type == EventType.inputNack { nack = $0 } }
    s.stopForRestart()
    #expect(nack?.data["scope"]?.string == "escape")
    #expect(s.busy == nil && s.tasks[0].state == "stopped")
}

/// Swapping the globals would reach other tests: only the refusals are checked here.
@Test func onlyARepositoryBuildTakesATestHome() {
    let before = HistoryStore.folder
    TestHome.use(bundle: URL(fileURLWithPath: "/Applications/Flick.app"), environment: ["FLICK_TEST_HOME": "/tmp/none"])
    TestHome.use(bundle: URL(fileURLWithPath: "/x/desktop/app/build.noindex/Flick.app"), environment: [:])
    #expect(HistoryStore.folder == before && AppLog.file.path.hasSuffix(".flick/logs/flick-app.log"))
    #expect(getenv("FLICK_CONTROL_DIR") == nil, "a refused test home tells the brain nothing")
}

/// A test copy's brain left control-8791.sock in the user's ~/.flick.
@Test func aTestCopysBrainKeepsItsControlSocketInTheTestHome() {
    let env = TestHome.brainEnvironment(home: URL(fileURLWithPath: "/tmp/home"))
    #expect(env == ["FLICK_CONTROL_DIR": "/tmp/home/brain"])
}

// MARK: - how often, and what a newer version does to one that waits

@MainActor
private final class Feed {
    var tag = "v9.9.9"
    var etag = "\"a\""
    var requests: [String?] = []  // the If-None-Match of each request
    var fetched: [String] = []
    let ready: Ready

    init() throws {
        ready = try Ready()
        let u = ready.updater
        u.fetch = { [weak self] req in
            guard let self else { throw UpdateError("gone") }
            if req.url?.lastPathComponent == "sums" {
                let line = String(repeating: "a", count: 64) + "  Flick-mac-\(self.tag.dropFirst()).zip"
                return (Data(line.utf8), HTTPURLResponse(url: req.url!, statusCode: 200, httpVersion: nil, headerFields: nil)!)
            }
            let sent = req.value(forHTTPHeaderField: "If-None-Match")
            self.requests.append(sent)
            let url = req.url!
            if sent == self.etag {
                return (Data(), HTTPURLResponse(url: url, statusCode: 304, httpVersion: nil, headerFields: ["ETag": self.etag])!)
            }
            let v = String(self.tag.dropFirst())
            let json = """
            {"tag_name": "\(self.tag)", "draft": false, "prerelease": false, "assets": [
              {"name": "Flick-mac-\(v).zip", "browser_download_url": "https://example.invalid/app.zip", "size": 1000},
              {"name": "SHA256SUMS.txt", "browser_download_url": "https://example.invalid/sums", "size": 100}]}
            """
            return (Data(json.utf8), HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: ["ETag": self.etag])!)
        }
        u.fetchApp = { [weak self] offer in
            guard let self else { throw UpdateError("gone") }
            self.fetched.append(offer.version)
            let app = self.ready.dir.appendingPathComponent(".Flick-update/unpacked-\(offer.version)/Flick.app")
            try FileManager.default.createDirectory(at: app, withIntermediateDirectories: true)
            return app
        }
    }
}

@MainActor @Test func anUnchangedReleaseIsAskedForWithItsETagAndChangesNothing() async throws {
    let f = try Feed()
    let u = f.ready.updater
    await u.check()
    #expect(u.phase == .ready("9.9.9") && f.fetched.isEmpty, "the same version that waits: nothing to do")
    await u.check()
    #expect(f.requests == [nil, "\"a\""], "the second request is conditional")
    #expect(u.phase == .ready("9.9.9"))
}

@MainActor @Test func aNewerVersionTakesThePlaceOfOneThatWaits() async throws {
    let f = try Feed()
    let u = f.ready.updater
    await u.check()
    f.tag = "v9.9.10"
    f.etag = "\"b\""
    await u.check()
    #expect(f.fetched == ["9.9.10"])
    #expect(u.phase == .ready("9.9.10") && u.staged?.version == "9.9.10")
    #expect(f.ready.log.contains { $0.contains("9.9.10 is out") })
    // And it is that one the restart goes into.
    f.ready.away = 600
    u.restartIfIdle()
    #expect(u.phase == .installing("9.9.10"))
    await f.ready.settle(2)  // the hand-over runs a moment later and still needs the rig
    #expect(f.ready.events == ["hand over", "quit"])
}

@MainActor @Test func aFailedCheckLeavesTheWaitingVersionReady() async throws {
    let f = try Feed()
    let u = f.ready.updater
    u.fetch = { _ in throw UpdateError("offline") }
    await u.check()
    #expect(u.phase == .ready("9.9.9"))
}

@MainActor @Test func openingThePageOrWakingChecksOnlyWhenTheLastCheckIsOld() async throws {
    let f = try Feed()
    let u = f.ready.updater
    var clock = Date(timeIntervalSince1970: 1_000_000)
    u.wallClock = { clock }
    await u.checkIfStale()
    await u.checkIfStale()
    #expect(f.requests.count == 1)
    clock += Updates.freshFor + 1
    await u.checkIfStale()
    #expect(f.requests.count == 2)
}

@Test func checksComeAboutEveryHour() {
    #expect(Updates.nextCheck(random: 0) == 3600)
    #expect(Updates.nextCheck(random: 0.5) == 3900)
    #expect(Updates.nextCheck(random: 1) == 4200)
}

/// Without a sign-in GitHub counts every request, a 304 too, against 60 an
/// hour for one address: the number of checks has to stay far below that.
@MainActor @Test func anHourOfWakingAndOpeningThePageStaysFarUnderGitHubsLimit() async throws {
    let f = try Feed()
    let u = f.ready.updater
    var clock = Date(timeIntervalSince1970: 1_000_000)
    u.wallClock = { clock }
    // The page is opened or the Mac wakes every 10 seconds for an hour.
    for _ in 0..<360 {
        await u.checkIfStale()
        clock += 10
    }
    #expect(f.requests.count <= 12, "\(f.requests.count) requests in an hour")
    #expect(Updates.mostChecksAnHour == 13 && Updates.mostChecksAnHour <= 20)
}

@Test func updateNoticeUsesPlainReleaseText() throws {
    let release = GitHubRelease(tag: "v9.9.9", assets: [], body: "# Flick 9.9.9\n\n**Switch to an [open tab](https://example.org).**\nMore.")
    #expect(release.highlight == "Switch to an open tab.")
    #expect(!GitHubRelease(tag: "v9.9.9", assets: []).highlight.isEmpty)
}

@MainActor @Test func updateNoticeLaterWaitsForTomorrowWithoutBlockingIdleRestart() async throws {
    let f = try Feed()
    let u = f.ready.updater
    let today = Date()
    u.wallClock = { today }
    await u.check()
    #expect(u.notice?.version == "9.9.9")
    u.later("9.9.9")
    await u.check()
    #expect(u.notice == nil)
    u.wallClock = { Calendar.current.date(byAdding: .day, value: 1, to: today)! }
    #expect(u.notice?.version == "9.9.9")
    u.later("9.9.9")
    f.ready.away = 300
    u.restartIfIdle()
    await f.ready.settle(2)
    #expect(f.ready.events == ["hand over", "quit"])
}

@MainActor @Test func updateNoticeOnlyOnAnIdleStrip() async throws {
    let f = try Feed()
    let state = app("notice-visibility")
    state.onboarded = true
    let strip = StripPresenter()
    let view = StripView(state: state, model: state.overlay.model, strip: strip, updater: f.ready.updater)
    await f.ready.updater.check()
    #expect(view.island == .update)
    #expect(!strip.expanded && strip.focusToken == 0)
    state.tasks = [record("active", run: "now")]
    #expect(view.island != .update)
    state.tasks = []
    strip.expanded = true
    #expect(view.island != .update)
    strip.expanded = false
    state.hearing = true
    #expect(view.island != .update)
}

@MainActor @Test func updateNoticeDownloadsOnceAndHandsOver() async throws {
    let f = try Feed()
    let u = f.ready.updater
    u.automatic = false
    u.later("9.9.9")
    f.tag = "v9.9.10"
    await u.check()
    #expect(f.fetched.isEmpty)
    await u.updateFromStrip("9.9.9")
    #expect(f.fetched.isEmpty)
    await u.updateFromStrip("9.9.10")
    await f.ready.settle(2)
    #expect(f.fetched == ["9.9.10"])
    #expect(f.ready.events == ["hand over", "quit"])
}

@MainActor @Test func updateNoticeLeavesANewTaskAloneEvenDuringDownload() async throws {
    let f = try Feed()
    let u = f.ready.updater
    u.automatic = false
    f.tag = "v9.9.10"
    await u.check()
    let fetch = try #require(u.fetchApp)
    u.fetchApp = { [unowned f] offer in
        f.ready.busy = .task
        return try await fetch(offer)
    }
    await u.updateFromStrip("9.9.10")
    for _ in 0..<100 where u.phase != .ready("9.9.10") { try await Task.sleep(nanoseconds: 10_000_000) }
    #expect(u.phase == .ready("9.9.10"))
    #expect(f.ready.events.isEmpty)
}

@MainActor @Test func updateNoticeNewVersionOverridesLaterAndReusesTheVerifiedCopy() async throws {
    let f = try Feed()
    let u = f.ready.updater
    await u.check()
    u.later("9.9.9")
    f.tag = "v9.9.10"
    f.etag = "new"
    await u.check()
    #expect(u.notice?.version == "9.9.10")
    await u.updateFromStrip("9.9.10")
    await f.ready.settle(2)
    #expect(f.fetched == ["9.9.10"])
    #expect(f.ready.events == ["hand over", "quit"])
}

@MainActor @Test func updateNoticeWaitsForQuietAndPausesOnHover() async throws {
    let f = try Feed()
    let state = app("notice-mic")
    state.onboarded = true
    state.handsFree = true
    let controller = StripController(state: state)
    let strip = controller.presenter
    let view = StripView(state: state, model: state.overlay.model, strip: strip, updater: f.ready.updater)
    await f.ready.updater.check()
    #expect(view.island == .update)
    state.hearing = true
    #expect(!view.showNotice && view.countdownKey == nil)
    state.hearing = false
    state.reply = "Hello"
    #expect(!view.showNotice)
    state.reply = nil
    state.flickSpeaking = { true }
    #expect(!view.showNotice)
    state.flickSpeaking = { false }
    let key = try #require(view.countdownKey)
    for _ in 0..<19 { strip.tickNotice(key) }
    strip.hovering = true
    #expect(view.countdownKey == nil && view.showNotice)
    strip.hovering = false
    strip.tickNotice(key)
    #expect(view.island == .idle && view.quietNotice)
    strip.hovering = true
    #expect(view.island == .update)
    strip.hovering = false
    controller.expand(focus: false, byUser: false)
    #expect(!view.showNotice)
    controller.expand(focus: false, byUser: true)
    #expect(view.showNotice && view.island == .ask)
    state.draft = "typing"
    #expect(!view.showNotice)
}

@MainActor @Test func updateNoticeFailureCanRetryAndButtonsReturnKeyboard() async throws {
    let f = try Feed()
    let u = f.ready.updater
    let state = app("notice-focus")
    state.onboarded = true
    var returns = 0
    state.returnStripKeyboard = { returns += 1 }
    state.showDisclosure = { #expect(returns == 1) }
    state.micButtonTapped()
    #expect(returns == 1)
    let view = StripView(state: state, model: state.overlay.model, strip: StripPresenter(), updater: u)
    u.automatic = false
    f.tag = "v9.9.10"
    await u.check()
    let fetch = u.fetchApp
    u.fetchApp = { _ in throw UpdateError("offline") }
    await view.updateNow("9.9.10")
    #expect(returns == 2 && u.notice?.failed == true && !u.requestedFromStrip)
    #expect(u.notice?.highlight == "The update didn't download. Try again.")
    u.fetchApp = fetch
    await view.updateNow("9.9.10")
    await f.ready.settle(2)
    #expect(returns == 3 && f.ready.events == ["hand over", "quit"])
}

@MainActor @Test func updateNoticeLaterAfterFailure() async throws {
    let f = try Feed()
    let u = f.ready.updater
    let state = app("notice-later")
    var returned = false
    state.returnStripKeyboard = { returned = true }
    u.automatic = false
    f.tag = "v9.9.10"
    await u.check()
    u.fetchApp = { _ in throw UpdateError("offline") }
    await u.updateFromStrip("9.9.10")
    let view = StripView(state: state, model: state.overlay.model, strip: StripPresenter(), updater: u)
    view.later("9.9.10")
    #expect(returned && u.notice == nil)
}

@MainActor @Test func updateNoticeRetryAfterRestartFailureUsesTheSameDownload() async throws {
    let f = try Feed()
    let u = f.ready.updater
    await u.check()
    f.ready.refuse = "unavailable"
    await u.updateFromStrip("9.9.9")
    for _ in 0..<100 where u.requestedFromStrip { try await Task.sleep(for: .milliseconds(10)) }
    #expect(u.notice?.failed == true && u.canRestart)
    #expect(u.notice?.highlight == "Flick couldn't restart. Try again.")
    f.ready.refuse = nil
    await u.updateFromStrip("9.9.9")
    await f.ready.settle(2)
    #expect(f.fetched.isEmpty && f.ready.events == ["hand over", "quit"])
}

@MainActor @Test func firstKeyReleasesTheStripButNeverTakesItFromAFollowUp() throws {
    let state = app("first-key")
    let session = try #require(state.session)
    var calls = 0
    state.prepareStripKeys = { calls += 1; return calls != 2 }
    state.tasks = [record("active", run: "first")]
    #expect(session.prepareKeyboard())
    #expect(calls == 1)
    state.draft = "repeat"
    #expect(session.prepareKeyboard())
    state.draft = ""
    #expect(session.prepareKeyboard())
    #expect(calls == 1)
    state.tasks = [record("active", run: "gone")]
    #expect(!session.prepareKeyboard())
    #expect(!session.prepareKeyboard())
    #expect(calls == 2)
    state.tasks = [record("active", run: "new")]
    #expect(session.prepareKeyboard())
    #expect(calls == 3)
}

@MainActor @Test func fallbackRechecksAssetsEvenWhenLatestIsUnchanged() async throws {
    let ready = try Ready()
    let u = ready.updater
    u.preview(.idle)
    u.staged = nil
    u.automatic = false
    var stage = 0
    func release(_ v: String, zip: Bool = true, draft: Bool = false, pre: Bool = false) -> String {
        let asset = zip ? """
        {"name":"Flick-mac-\(v).zip","size":20,"browser_download_url":"https://example.invalid/app"},
        """ : ""
        return """
        {"tag_name":"v\(v)","body":"News for \(v)","draft":\(draft),"prerelease":\(pre),"assets":[\(asset)
        {"name":"SHA256SUMS.txt","size":100,"browser_download_url":"https://example.invalid/sums/\(v)"}]}
        """
    }
    u.fetch = { request in
        let url = request.url!
        func answer(_ text: String, _ code: Int = 200) -> (Data, URLResponse) {
            (Data(text.utf8), HTTPURLResponse(url: url, statusCode: code, httpVersion: nil, headerFields: ["ETag": "same"])!)
        }
        if url == u.feed {
            return request.value(forHTTPHeaderField: "If-None-Match") == nil ? answer(release("9.1.4", zip: false)) : answer("", 304)
        }
        if url.query != nil {
            if stage == 3 { return answer("", 503) }
            return answer("[" + [release("9.1.1"), release("9.1.4", zip: stage >= 2),
                                release("9.1.3", draft: true), release("9.1.5", pre: true), release("9.1.2")].joined(separator: ",") + "]")
        }
        let v = url.lastPathComponent
        if stage == 0 || v == "9.1.2" { return answer("other platform") }
        return answer(String(repeating: "b", count: 64) + "  Flick-mac-\(v).zip")
    }
    await u.check()
    #expect(u.phase == .noMacBuild("9.1.4"))
    stage = 1
    await u.check()
    #expect(u.phase == .available("9.1.1"))
    #expect(u.notice?.highlight == "News for 9.1.1")
    stage = 2
    await u.check()
    #expect(u.phase == .available("9.1.4"))
    stage = 3
    await u.check()
    guard case .failed = u.phase else { Issue.record("failed release listing was hidden"); return }
}
