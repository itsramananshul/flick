import SwiftUI

/// Settings → Link (docs/link.md): paired computers, pairing with a code, and
/// where requests go when you don't name a device.
struct LinkSection: View {
    @ObservedObject var assistant: Assistant
    @StateObject private var nearby = LinkBrowser()
    @State private var desktops = LinkStore.desktops
    @State private var target = LinkStore.defaultTarget ?? ""
    @State private var address = ""
    @State private var port = 8767
    @State private var code = ""
    @State private var pin: String?
    @State private var note = ""
    @State private var pairing = false

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Label("Link", systemImage: "link").font(.headline).foregroundStyle(.white)
            Text("Say “on my Mac, …” or “on Windows, …” to run a request on a paired computer. Requests from paired devices run here too.")
            ForEach(desktops) { desktop in
                HStack {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(desktop.name).foregroundStyle(.white).font(.body)
                        Text(LinkRoute.kindName(desktop.kind))
                    }
                    Spacer()
                    Button("Remove") {
                        Task {
                            await LinkPairing.remove(desktop)
                            reload()
                        }
                    }.foregroundStyle(.white).fontWeight(.semibold)
                }
                Divider()
            }
            if !desktops.isEmpty {
                HStack {
                    Text("Default device").foregroundStyle(.white).font(.body)
                    Spacer()
                    Picker("Default device", selection: $target) {
                        Text("This iPhone").tag("")
                        ForEach(desktops) { Text($0.name).tag($0.id) }
                    }
                    .labelsHidden()
                    .tint(.white)
                }
                .onChange(of: target) { _, id in LinkStore.defaultTarget = id.isEmpty ? nil : id }
                Text("Requests that don't name a device go here.")
                Divider()
            }
            Text("Pair with a computer").foregroundStyle(.white).font(.body.weight(.semibold))
            Text("On the computer: Flick Settings → Link → Pair new device. Enter the code it shows.")
            ForEach(nearby.found.filter { found in !desktops.contains { $0.id == found.id } }) { found in
                Button {
                    address = found.host
                    port = found.port
                    pin = nil
                } label: {
                    HStack {
                        Image(systemName: address == found.host ? "checkmark.circle.fill" : "circle")
                        Text(found.name).foregroundStyle(.white)
                        Text(LinkRoute.kindName(found.kind))
                    }
                }
            }
            TextField("Computer address", text: $address)
                .keyboardType(.URL).foregroundStyle(.white)
                .onChange(of: address) { _, _ in pin = nil }
            Divider()
            TextField("Pairing code", text: $code).foregroundStyle(.white)
                .textInputAutocapitalization(.characters)
            Button {
                pair()
            } label: {
                Text(pairing ? "Pairing…" : "Pair")
                    .font(.body.weight(.semibold)).foregroundStyle(Color.ink)
                    .frame(maxWidth: .infinity, minHeight: 46)
                    .background(.white, in: Capsule())
            }
            .disabled(pairing || address.trimmingCharacters(in: .whitespaces).isEmpty || LinkCodes.key(code) == nil)
            if !note.isEmpty { Text(note) }
            Text("Pairing works on the same Wi-Fi. Each device keeps its own key, and you can remove any device here or on the computer.")
        }
        .font(.subheadline)
        .foregroundStyle(Color.muted)
        .lineSpacing(3)
        .autocorrectionDisabled()
        .textInputAutocapitalization(.never)
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(18)
        .background(Glass(shape: RoundedRectangle(cornerRadius: 20)))
        .onAppear {
            nearby.start()
            if let link = assistant.pairLink {
                assistant.pairLink = nil
                address = link.host
                port = link.port
                code = link.code
                pin = link.pin
                note = link.name.isEmpty ? "From the computer's QR code. Tap Pair." : "From \(link.name)'s QR code. Tap Pair."
            }
        }
        .onDisappear { nearby.stop() }
    }

    private func reload() {
        desktops = LinkStore.desktops
        target = LinkStore.defaultTarget ?? ""
    }

    private func pair() {
        pairing = true
        note = ""
        let host = address.trimmingCharacters(in: .whitespaces)
        Task {
            defer { pairing = false }
            do {
                let desktop = try await LinkPairing.join(host: host, port: port, code: code, pin: pin)
                code = ""
                address = ""
                pin = nil
                note = "Paired with \(desktop.name)."
                reload()
            } catch let refused as LinkRefused {
                note = refused.message
            } catch {
                note = "Couldn't reach that computer. Check the address and that Flick Link is on."
            }
        }
    }
}
