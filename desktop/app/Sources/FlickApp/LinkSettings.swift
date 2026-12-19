import CoreImage.CIFilterBuiltins
import FlickClient
import FlickCore
import SwiftUI

/// Settings > Link (docs/link.md): pairs this Mac with your other computers
/// and phones on the same Wi-Fi. The brain owns the state; this page runs
/// its `python -m flick.link --json …` commands, which never print a token.
final class LinkModel: ObservableObject {
    static let shared = LinkModel()

    struct Peer: Identifiable, Equatable {
        let id: String, name: String, kind: String, role: String
    }
    struct Nearby: Identifiable, Equatable {
        let id: String, name: String, kind: String, host: String, port: Int
    }
    struct Invite: Equatable {
        let code: String, link: String?, addresses: [String], port: Int, expires: Date
    }

    @Published private(set) var loaded = false
    @Published private(set) var enabled = false
    @Published private(set) var name = ""
    @Published private(set) var addresses: [String] = []
    @Published private(set) var port = 8767
    @Published private(set) var peers: [Peer] = []
    @Published private(set) var defaultTarget: String?
    @Published private(set) var invite: Invite?
    @Published private(set) var nearby: [Nearby] = []
    @Published private(set) var searching = false
    @Published private(set) var busy = false
    @Published var note = ""
    /// Set only by `--render-link`: sample data stays, no command is run.
    private var frozen = false

    /// The default device's name, for the strip.
    var defaultName: String? { defaultTarget.flatMap { id in peers.first { $0.id == id }?.name } }

    func refresh() {
        guard !frozen else { return }
        run(["status"]) { [weak self] out in
            guard let self, let out else { return }
            enabled = out["enabled"] as? Bool ?? false
            let node = out["node"] as? [String: Any] ?? [:]
            name = node["name"] as? String ?? ""
            addresses = out["addresses"] as? [String] ?? []
            port = out["port"] as? Int ?? 8767
            defaultTarget = out["default_target"] as? String
            peers = (out["peers"] as? [[String: Any]] ?? []).compactMap { p in
                guard let id = p["id"] as? String else { return nil }
                return Peer(id: id, name: p["name"] as? String ?? "Device", kind: p["kind"] as? String ?? "",
                            role: p["role"] as? String ?? "")
            }
            // An expired code stays on the page, which says so, until it is closed.
            if out["invite"] is NSNull || out["invite"] == nil, let open = invite, open.expires > .now { invite = nil }
            loaded = true
        }
    }

    func setEnabled(_ on: Bool) {
        enabled = on
        run([on ? "on" : "off"]) { [weak self] _ in self?.refresh() }
    }

    func startInvite() {
        note = ""
        run(["invite"]) { [weak self] out in
            guard let self, let out, let code = out["code"] as? String else { return }
            invite = Invite(code: code, link: out["link"] as? String, addresses: out["addresses"] as? [String] ?? [],
                            port: out["port"] as? Int ?? port,
                            expires: Date(timeIntervalSince1970: out["expires"] as? Double ?? Date.now.timeIntervalSince1970 + 600))
            enabled = true
        }
    }

    func cancelInvite() {
        invite = nil
        run(["cancel"]) { _ in }
    }

    func search() {
        searching = true
        run(["nearby"], quiet: true) { [weak self] out in
            guard let self else { return }
            searching = false
            nearby = (out?["nodes"] as? [[String: Any]] ?? []).compactMap { n in
                guard let id = n["id"] as? String, let host = (n["hosts"] as? [String])?.first else { return nil }
                return Nearby(id: id, name: n["name"] as? String ?? "Computer", kind: n["kind"] as? String ?? "",
                              host: host, port: n["port"] as? Int ?? 8767)
            }.filter { found in !self.peers.contains { $0.id == found.id } }
        }
    }

    func join(host: String, port: Int, code: String, done: @escaping (Bool) -> Void) {
        note = ""
        run(["join", host, code, "--port", String(port)]) { [weak self] out in
            guard let self else { return }
            let ok = out?["id"] is String
            if ok { note = "Paired with \(out?["name"] as? String ?? "the computer")." }
            done(ok)
            refresh()
        }
    }

    func remove(_ peer: Peer) {
        run(["remove", peer.id]) { [weak self] _ in self?.refresh() }
    }

    func setDefault(_ id: String?) {
        defaultTarget = id
        run(["default", id ?? "local"]) { [weak self] _ in self?.refresh() }
    }

    /// Runs one command off the main thread; `done` gets its JSON on the main
    /// thread (nil on failure, with the reason in `note` unless quiet).
    private func run(_ args: [String], quiet: Bool = false, done: @escaping ([String: Any]?) -> Void) {
        guard !frozen else { return done(nil) }
        guard let cmd = try? BrainLaunch.pythonCommand(
            ["-m", "flick.link", "--json"] + args, install: BrainProcess.readInstall(),
            bundlePath: Bundle.main.bundlePath, uvCandidates: BrainProcess.uvCandidates,
            exists: { FileManager.default.fileExists(atPath: $0) })
        else {
            note = BrainLaunch.notInstalledMessage
            return done(nil)
        }
        busy = true
        DispatchQueue.global().async {
            let p = Process(), out = Pipe()
            p.executableURL = URL(fileURLWithPath: cmd.executable)
            p.arguments = cmd.arguments
            p.standardOutput = out
            p.standardError = FileHandle.nullDevice
            p.standardInput = FileHandle.nullDevice
            var answer: [String: Any]?
            if (try? p.run()) != nil {
                let data = out.fileHandleForReading.readDataToEndOfFile()
                p.waitUntilExit()
                answer = (try? JSONSerialization.jsonObject(with: data.prefix(256 * 1024))) as? [String: Any]
            }
            DispatchQueue.main.async { [weak self] in
                guard let self else { return }
                busy = false
                if let error = answer?["error"] as? String {
                    if !quiet { note = error.prefix(1).uppercased() + error.dropFirst() }
                    return done(nil)
                }
                if answer == nil, !quiet { note = "Flick Link did not answer. Try again." }
                done(answer)
            }
        }
    }

    /// Screenshot rendering only (`--render-link`): shows sample data and
    /// never runs the brain's commands.
    func showSample(enabled: Bool, name: String, addresses: [String], peers: [Peer], defaultTarget: String?, invite: Invite?) {
        frozen = true
        (self.enabled, self.name, self.addresses, self.peers) = (enabled, name, addresses, peers)
        (self.defaultTarget, self.invite, self.nearby, self.note, loaded) = (defaultTarget, invite, [], "", true)
    }

    static func kindName(_ kind: String) -> String {
        ["mac": "Mac", "windows": "Windows PC", "linux": "Linux computer", "iphone": "iPhone",
         "android": "Android phone"][kind] ?? kind
    }
}

struct LinkSettingsPage: View {
    @ObservedObject var link: LinkModel
    @ViewState private var host = ""
    @ViewState private var port = 8767
    @ViewState private var code = ""
    @ViewState private var joining = false

    var body: some View {
        Form {
            Section(header: FormHeader("Flick Link")) {
                Toggle(isOn: Binding(get: { link.enabled }, set: { link.setEnabled($0) })) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Work with my other devices")
                        Text("Say “on my iPhone, …” or “on Windows, …” to run a request there, and let paired devices run requests here. Only devices you pair, only on your own network, always encrypted.")
                            .font(T.callout).foregroundStyle(P.ink2)
                    }
                }
                if link.enabled, !link.addresses.isEmpty {
                    LabeledContent("This Mac") {
                        Text(link.addresses.joined(separator: ", ")).font(T.callout).textSelection(.enabled)
                    }
                }
            }
            Section(header: FormHeader("Paired devices")) {
                if link.peers.isEmpty {
                    Text("No devices yet.").font(T.callout).foregroundStyle(P.ink3)
                }
                ForEach(link.peers) { peer in
                    LabeledContent {
                        Button("Remove") { link.remove(peer) }
                    } label: {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(peer.name)
                            Text(LinkModel.kindName(peer.kind)).font(T.callout).foregroundStyle(P.ink2)
                        }
                    }
                }
                if !link.peers.isEmpty {
                    Picker("Default device", selection: Binding(get: { link.defaultTarget ?? "" },
                                                                set: { link.setDefault($0.isEmpty ? nil : $0) })) {
                        Text("This Mac").tag("")
                        ForEach(link.peers) { Text($0.name).tag($0.id) }
                    }
                    Text("Requests that don't name a device go here.").font(T.callout).foregroundStyle(P.ink2)
                }
            }
            Section(header: FormHeader("Pair new device")) {
                if let invite = link.invite {
                    InviteCard(invite: invite) { link.cancelInvite(); link.refresh() }
                } else {
                    Text("Shows a one-time code. On the iPhone or Android phone: Flick Settings → Link → Pair with a computer, then scan the QR code or type the code. On another computer: Settings → Link → Join another computer.")
                        .font(T.callout).foregroundStyle(P.ink2)
                    Button("Pair new device") { link.startInvite() }.disabled(link.busy)
                }
            }
            Section(header: FormHeader("Join another computer")) {
                ForEach(link.nearby) { found in
                    Button {
                        host = found.host
                        port = found.port
                    } label: {
                        HStack {
                            Image(systemName: host == found.host ? "checkmark.circle.fill" : "circle")
                            Text(found.name)
                            Text(LinkModel.kindName(found.kind)).foregroundStyle(P.ink2)
                            Spacer()
                        }
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                }
                Button(link.searching ? "Looking…" : "Find computers on this Wi-Fi") { link.search() }
                    .disabled(link.searching)
                TextField("Address", text: $host)
                TextField("Pairing code from the other computer", text: $code)
                Button(joining ? "Joining…" : "Join") {
                    joining = true
                    link.join(host: host.trimmingCharacters(in: .whitespaces), port: port, code: code) { ok in
                        joining = false
                        if ok { host = ""; code = "" }
                    }
                }
                .disabled(joining || host.trimmingCharacters(in: .whitespaces).isEmpty
                          || code.filter { $0.isLetter || $0.isNumber }.count != 16)
            }
            if !link.note.isEmpty {
                Section { Text(link.note).font(T.callout).foregroundStyle(P.ink2) }
            }
        }
        .onAppear { link.refresh() }
        // While a code is open, look for the device that uses it. Once more
        // after it closes: the device is stored a moment later.
        .task(id: link.invite) {
            repeat {
                try? await Task.sleep(for: .seconds(2))
                if Task.isCancelled { return }
                link.refresh()
            } while link.invite.map { $0.expires > .now } ?? false
        }
    }
}

/// The strip's "→ iPhone" chip: where requests go when they name no device.
struct LinkTargetChip: View {
    @ObservedObject var link = LinkModel.shared

    var body: some View {
        Group {
            if let name = link.defaultName {
                Text("→ " + name)
                    .font(.system(size: 10.5, weight: .semibold))
                    .foregroundStyle(Theme.Strip.text2)
                    .lineLimit(1).frame(maxWidth: 110)
                    .padding(.horizontal, 8).frame(height: 20)
                    .background(Capsule(style: .continuous).fill(Color.white.opacity(0.07)))
                    .overlay(Capsule(style: .continuous).strokeBorder(Theme.Strip.line, lineWidth: 1))
                    .fixedSize(horizontal: true, vertical: false)
                    .help("Requests that name no device run on \(name). Change it in Settings → Link.")
                    .accessibilityLabel("Default device: " + name)
            }
        }
        .onAppear { if !link.loaded { link.refresh() } }
    }
}

/// The open invitation: code, QR code and addresses, with the time left.
private struct InviteCard: View {
    let invite: LinkModel.Invite
    let cancel: () -> Void

    var body: some View {
        TimelineView(.periodic(from: .now, by: 1)) { context in
            let left = max(0, Int(invite.expires.timeIntervalSince(context.date)))
            HStack(alignment: .top, spacing: 18) {
                if let link = invite.link, let image = Self.qr(link) {
                    Image(nsImage: image).interpolation(.none).resizable()
                        .frame(width: 132, height: 132)
                        .padding(8).background(RoundedRectangle(cornerRadius: 10).fill(Color.white))
                        .accessibilityLabel("Pairing QR code")
                }
                VStack(alignment: .leading, spacing: 8) {
                    Text(invite.code).font(.system(size: 22, weight: .semibold, design: .monospaced))
                        .textSelection(.enabled).accessibilityLabel("Pairing code " + invite.code)
                    Text(invite.addresses.isEmpty ? "No network address found. Join Wi-Fi first."
                         : "Address: " + invite.addresses.joined(separator: ", "))
                        .font(T.callout).foregroundStyle(P.ink2).textSelection(.enabled)
                    Text(left > 0 ? "Works once, for \(left / 60):\(String(format: "%02d", left % 60)) more."
                         : "This code has expired.")
                        .font(T.callout).foregroundStyle(P.ink2)
                    Button(left > 0 ? "Cancel" : "Close", action: cancel)
                }
            }
        }
    }

    static func qr(_ text: String) -> NSImage? {
        let filter = CIFilter.qrCodeGenerator()
        filter.message = Data(text.utf8)
        filter.correctionLevel = "M"
        guard let output = filter.outputImage?.transformed(by: CGAffineTransform(scaleX: 6, y: 6)) else { return nil }
        let rep = NSCIImageRep(ciImage: output)
        let image = NSImage(size: rep.size)
        image.addRepresentation(rep)
        return image
    }
}
