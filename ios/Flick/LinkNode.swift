import Foundation
import Network

/// Flick computers on this Wi-Fi, from Bonjour (_flick-link._tcp). A found
/// address is a hint: pairing needs the code, and every later call checks the pin.
@MainActor
final class LinkBrowser: ObservableObject {
    struct Found: Equatable, Identifiable {
        let id: String, name: String, kind: String, host: String, port: Int
    }

    @Published private(set) var found: [Found] = []
    private var browser: NWBrowser?

    func start() {
        guard browser == nil else { return }
        let browser = NWBrowser(for: .bonjourWithTXTRecord(type: "_flick-link._tcp", domain: nil), using: .tcp)
        browser.browseResultsChangedHandler = { [weak self] results, _ in
            let found: [Found] = results.compactMap { result in
                guard case .bonjour(let txt) = result.metadata, let id = txt["id"], LinkCodes.isHex(id, 32),
                      txt["v"] == "1" else { return nil }
                // The computer answers for its own Bonjour host name, flick-<id8>.local.
                return Found(id: id, name: String((txt["n"] ?? "Computer").prefix(40)), kind: txt["k"] ?? "",
                             host: "flick-\(id.prefix(8)).local", port: Int(txt["p"] ?? "") ?? 8767)
            }
            Task { @MainActor in self?.found = found }
        }
        browser.start(queue: .main)
        self.browser = browser
    }

    func stop() {
        browser?.cancel()
        browser = nil
    }
}

/// Flick Link while Flick listens (docs/link.md): runs tasks paired computers
/// send to this iPhone, sends "on my Mac, …" there, and passes "stop" on.
@MainActor
final class LinkNode {
    /// Runs text on this iPhone without routing it again; false when busy.
    var onTask: ((String) -> Bool)?
    var onStop: (() -> Void)?
    var say: ((String) -> Void)?
    var show: ((String) -> Void)?

    let browser = LinkBrowser()
    private var polls: [Task<Void, Never>] = []
    private var rosterTask: Task<Void, Never>?
    private var relay: Task<Void, Never>?
    private var rosters: [String: LinkRoute.Node] = [:]
    private var seen: [String: Date] = [:]

    private struct Inbound { let desktop: LinkDesktop, id: String }
    private var inbound: Inbound?
    private var notes: [String] = []
    private var confirm: [String: Any]?
    private var cancelConfirm: (() -> Void)?
    private var remoteConfirm: (desktop: LinkDesktop, task: String, id: String)?

    var relaying: Bool { relay != nil }
    private var desktops: [LinkDesktop] { LinkStore.desktops }

    private func call(_ desktop: LinkDesktop) -> LinkCall {
        let discovered = browser.found.first { $0.id == desktop.id }?.host
        return LinkCall(desktop: desktop, found: { discovered })
    }

    func start() {
        stop()
        guard !desktops.isEmpty else { return }
        browser.start()
        polls = desktops.map { desktop in Task { [weak self] in await self?.poll(desktop.id) } }
        rosterTask = Task { [weak self] in
            while !Task.isCancelled {
                await self?.refreshRosters()
                try? await Task.sleep(for: .seconds(60))
            }
        }
    }

    func stop() {
        polls.forEach { $0.cancel() }
        polls = []
        rosterTask?.cancel()
        relay?.cancel()
        relay = nil
        browser.stop()
        if inbound != nil { ended("Flick stopped on the iPhone.") }
    }

    // MARK: A computer asks this iPhone

    private func poll(_ id: String) async {
        while !Task.isCancelled {
            guard let desktop = desktops.first(where: { $0.id == id }) else { return }
            do {
                let batch = try await call(desktop).call("inbox", ["wait": 25], timeout: 35)
                seen[id] = .now
                handle(desktop, batch)
            } catch let refused as LinkRefused where refused.status == 401 {
                try? await Task.sleep(for: .seconds(30))
            } catch {
                try? await Task.sleep(for: .seconds(3))
            }
        }
    }

    private func handle(_ desktop: LinkDesktop, _ batch: [String: Any]) {
        for answer in batch["confirms"] as? [[String: Any]] ?? [] {
            if answer["confirm_id"] as? String == confirm?["id"] as? String, answer["approved"] as? Bool == false {
                cancelConfirm?()  // Auto mode's countdown: a "no" from the computer cancels it here
            }
        }
        for stop in batch["stops"] as? [String] ?? [] {
            if stop == "*" { relay?.cancel() }
            if let running = inbound, stop == "*" || stop == running.id {
                onStop?()
                ended("Stopped from another device.")
            }
        }
        for task in batch["tasks"] as? [[String: Any]] ?? [] {
            guard let id = task["id"] as? String, let text = (task["text"] as? String).map({ String($0.prefix(2000)) }) else { continue }
            guard inbound == nil, relay == nil, !text.isEmpty else {
                report(desktop, id, "failed", "The iPhone is busy with another task.")
                continue
            }
            inbound = Inbound(desktop: desktop, id: id)
            notes = []
            confirm = nil
            report(desktop, id, "active")
            if let origin = task["origin"] as? String, !origin.isEmpty { show?("From \(origin): \(text)") }
            if onTask?(text) != true {
                inbound = nil
                report(desktop, id, "failed", "The iPhone is busy.")
            }
        }
    }

    private func report(_ desktop: LinkDesktop, _ id: String, _ state: String, _ message: String = "") {
        let body: [String: Any] = ["id": id, "state": state, "notes": notes, "message": String(message.prefix(1000)),
                                   "confirm": state == "active" ? (confirm ?? NSNull()) as Any : NSNull()]
        let link = call(desktop)
        Task { _ = try? await link.call("report", body, timeout: 6) }
    }

    func progress(_ line: String) {
        guard let running = inbound, !line.isEmpty, notes.last != line else { return }
        notes = Array((notes + [String(line.prefix(500))]).suffix(20))
        report(running.desktop, running.id, "active")
    }

    /// Auto mode's countdown before a risky action: the computer that asked sees it too.
    func confirming(_ summary: String, cancel: @escaping () -> Void) {
        guard let running = inbound, confirm == nil else { return }
        confirm = ["id": UUID().uuidString, "summary": String(summary.prefix(300))]
        cancelConfirm = cancel
        report(running.desktop, running.id, "active")
    }

    func confirmed() {
        guard let running = inbound, confirm != nil else { return }
        confirm = nil
        cancelConfirm = nil
        report(running.desktop, running.id, "active")
    }

    func finished(_ reply: String) {
        guard let running = inbound else { return }
        inbound = nil
        confirm = nil
        report(running.desktop, running.id, "done", reply)
    }

    func ended(_ reason: String) {
        guard let running = inbound else { return }
        inbound = nil
        confirm = nil
        report(running.desktop, running.id, "stopped", reason)
    }

    // MARK: This iPhone asks another device

    /// The text to run on this iPhone, or nil when it went to another device (or was refused out loud).
    func route(_ text: String) -> String? {
        guard !desktops.isEmpty else { return text }
        switch decide(text, defaultTarget: LinkStore.defaultTarget) {
        case .here(let rest): return rest
        case .refused(_, let reason): say?(reason); return nil
        case .remote(let rest, let node): send(rest, to: node); return nil
        }
    }

    /// Whether `text` names a device ("on my Mac, …", "on my phone …"): such words are
    /// routed as a request of their own, never folded into the task running here.
    func namesDevice(_ text: String) -> Bool {
        decide(text, defaultTarget: nil) != .here(text)
    }

    private func decide(_ text: String, defaultTarget: String?) -> LinkRoute.Decision {
        let me = LinkRoute.Node(id: LinkStore.nodeID, name: LinkStore.nodeName, kind: "iphone", via: nil)
        let computers = desktops.map { LinkRoute.Node(id: $0.id, name: $0.name, kind: $0.kind, via: $0.id) }
        return LinkRoute.route(text, me: me, desktops: computers, phones: Array(rosters.values),
                               defaultTarget: defaultTarget, seen: seen)
    }

    /// "Yes" or "no" while another device waits for an answer here.
    func answerVoice(_ text: String) -> Bool {
        guard let pending = remoteConfirm else { return false }
        let phrase = text.lowercased().trimmingCharacters(in: .punctuationCharacters.union(.whitespaces))
        let yes = ["yes", "yeah", "yep", "do it", "go ahead", "ok", "okay", "confirm"].contains(phrase)
        let no = ["no", "nope", "don't", "do not", "cancel", "don’t"].contains(phrase)
        guard yes || no else { return false }
        remoteConfirm = nil
        let link = call(pending.desktop)
        Task { _ = try? await link.call("confirm", ["id": pending.task, "confirm_id": pending.id, "approved": yes]) }
        show?(yes ? "Okay, going ahead." : "Okay, not doing that.")
        return true
    }

    private func send(_ text: String, to node: LinkRoute.Node) {
        relay?.cancel()
        guard let desktop = desktops.first(where: { $0.id == node.via }) else {
            say?("\(node.name) is no longer paired.")
            return
        }
        let link = call(desktop)
        relay = Task { [weak self] in
            let id = UUID().uuidString.lowercased()
            var started = false
            defer { Task { @MainActor in self?.relay = nil; self?.remoteConfirm = nil } }
            do {
                self?.show?("On \(node.name): \(text)")
                _ = try await link.call("run", ["id": id, "text": text, "target": node.id])
                started = true
                var shown: [String] = []
                var status: [String: Any] = [:]
                while true {
                    try await Task.sleep(for: .milliseconds(700))
                    status = try await link.call("status", ["id": id])
                    let now = status["notes"] as? [String] ?? []
                    if let fresh = LinkNode.newNotes(shown, now).last { self?.show?("On \(node.name): \(fresh)") }
                    shown = now
                    let ask = status["confirm"] as? [String: Any]
                    if let ask, let cid = ask["id"] as? String, self?.remoteConfirm?.id != cid {
                        self?.remoteConfirm = (desktop, id, cid)
                        self?.say?("On \(node.name): \(ask["summary"] as? String ?? "go ahead"). Yes or no?")
                    } else if ask == nil {
                        self?.remoteConfirm = nil
                    }
                    if status["state"] as? String != "active" { break }
                }
                let message = String((status["message"] as? String ?? "").prefix(1000))
                if status["state"] as? String == "done" {
                    self?.say?(message.isEmpty ? "Done." : message)
                } else {
                    self?.say?("Stopped on \(node.name)." + (message.isEmpty ? "" : " " + message))
                }
            } catch is CancellationError {
                if started { Task.detached { _ = try? await link.call("stop", ["id": id], timeout: 3) } }
            } catch let refused as LinkRefused {
                self?.say?(refused.message)
            } catch {
                if started { Task.detached { _ = try? await link.call("stop", ["id": id], timeout: 3) } }
                self?.say?("\(node.name) is not reachable.")
            }
        }
    }

    /// "Stop" on this iPhone: the task sent from here, and link tasks on every paired computer.
    func userStopped() {
        relay?.cancel()
        for desktop in desktops {
            let link = call(desktop)
            Task { _ = try? await link.call("stop", ["all": true], timeout: 3) }
        }
    }

    private func refreshRosters() async {
        var found: [String: LinkRoute.Node] = [:]
        for desktop in desktops {
            guard let hello = try? await call(desktop).call("hello", timeout: 4) else { continue }
            seen[desktop.id] = .now
            for peer in hello["peers"] as? [[String: Any]] ?? [] {
                guard let id = peer["id"] as? String, LinkCodes.isHex(id, 32), id != LinkStore.nodeID,
                      peer["online"] as? Bool == true else { continue }
                found[id] = LinkRoute.Node(id: id, name: String((peer["name"] as? String ?? "").prefix(40)),
                                           kind: peer["kind"] as? String ?? "", via: desktop.id)
            }
        }
        rosters = found
    }

    /// Notes in `now` not shown yet; the runner sends only its newest notes.
    nonisolated static func newNotes(_ before: [String], _ now: [String]) -> [String] {
        for k in stride(from: min(before.count, now.count), through: 1, by: -1) where Array(before.suffix(k)) == Array(now.prefix(k)) {
            return Array(now.dropFirst(k))
        }
        return now
    }
}
