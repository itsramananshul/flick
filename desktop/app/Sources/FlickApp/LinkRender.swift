import AppKit
import FlickClient
import FlickCore
import SwiftUI

/// `FlickApp --render-link DIR`: the Settings > Link page (no devices, paired
/// devices, an open invitation with its QR code) and the Strip with its
/// "→ device" chip, to PNG at 2x. The windows are never shown: each view is
/// drawn into a bitmap, so nothing appears on screen and no input is used.
/// Sample data only: the brain is not asked, settings live in a throwaway suite.
@MainActor
enum LinkRender {
    static let peers: [LinkModel.Peer] = [
        .init(id: "a1", name: "Studio PC", kind: "windows", role: "desktop"),
        .init(id: "b2", name: "iPhone", kind: "iphone", role: "phone"),
        .init(id: "c3", name: "Pixel", kind: "android", role: "phone"),
    ]
    static let addresses = ["192.168.1.24"]

    static func invite() -> LinkModel.Invite {
        .init(code: "7K3M-Q9XA-4TDV-8HWE", link: "flick://link/pair?h=192.168.1.24&p=8767&c=7K3MQ9XA4TDV8HWE&n=MacBook",
              addresses: addresses, port: 8767, expires: Date().addingTimeInterval(9 * 60 + 41))
    }

    static func sample(_ link: LinkModel, devices: Bool, invite open: Bool) {
        link.showSample(enabled: true, name: "MacBook", addresses: addresses, peers: devices ? peers : [],
                        defaultTarget: devices ? "b2" : nil, invite: open ? invite() : nil)
    }

    /// Draws `view` in a window that is never ordered onto the screen.
    static func png(_ view: some View, size: CGSize, to file: URL) -> Bool {
        let host = NSHostingView(rootView: view.frame(width: size.width, height: size.height))
        host.frame = NSRect(origin: .zero, size: size)
        let w = NSWindow(contentRect: host.frame, styleMask: [.borderless], backing: .buffered, defer: false)
        w.contentView = host
        w.appearance = NSAppearance(named: .darkAqua)
        host.layoutSubtreeIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.8))  // let onAppear and the first layout settle
        host.layoutSubtreeIfNeeded()
        guard let rep = host.bitmapImageRepForCachingDisplay(in: host.bounds) else { return false }
        host.cacheDisplay(in: host.bounds, to: rep)
        guard let data = rep.representation(using: .png, properties: [:]), (try? data.write(to: file)) != nil else { return false }
        print(file.path)
        return true
    }

    static func run(to dir: String) -> Bool {
        KeychainStore.service = "dev.flick.desktop.link-render"
        let app = NSApplication.shared
        app.setActivationPolicy(.prohibited)
        let out = URL(fileURLWithPath: dir)
        try? FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)
        guard let store = UserDefaults(suiteName: Shots.suite) else { return false }
        store.removePersistentDomain(forName: Shots.suite)
        defer { store.removePersistentDomain(forName: Shots.suite) }
        Shots.isolateSettings(store: store)
        let state = Shots.sample()
        let link = LinkModel.shared
        var ok = true
        // The window scrolls at 560 pt; one tall render of the page body (same modifiers as SettingsView) shows all of it.
        for (name, devices, open) in [("mac-settings-link-devices-full-page", true, false), ("mac-settings-link-pairing-full-page", false, true)] {
            sample(link, devices: devices, invite: open)
            let page = LinkSettingsPage(link: link)
                .formStyle(.grouped).scrollContentBackground(.hidden).toggleStyle(FlickSwitch())
                .environment(\.colorScheme, .dark).tint(P.ink)
                .background(Theme.Strip.background)
            ok = png(page, size: CGSize(width: SettingsView.size.width - SettingsView.sidebarWidth - 1, height: 1000),
                     to: out.appendingPathComponent(name + ".png")) && ok
        }
        for (name, devices, open) in [("mac-settings-link-empty", false, false), ("mac-settings-link-devices", true, false),
                                      ("mac-settings-link-pairing", false, true)] {
            sample(link, devices: devices, invite: open)
            ok = png(SettingsView(state: state, page: .link), size: SettingsView.size,
                     to: out.appendingPathComponent(name + ".png")) && ok
        }
        for (name, devices) in [("mac-strip-chip", true), ("mac-strip-no-chip", false)] {
            sample(link, devices: devices, invite: false)
            let stage = Shots.stage("card", state: state)
            guard let view = stage.contentView else { ok = false; continue }
            view.layoutSubtreeIfNeeded()
            RunLoop.main.run(until: Date().addingTimeInterval(0.8))
            guard let rep = view.bitmapImageRepForCachingDisplay(in: view.bounds) else { ok = false; continue }
            view.cacheDisplay(in: view.bounds, to: rep)
            let file = out.appendingPathComponent(name + ".png")
            if let data = rep.representation(using: .png, properties: [:]), (try? data.write(to: file)) != nil { print(file.path) } else { ok = false }
        }
        return ok
    }
}
