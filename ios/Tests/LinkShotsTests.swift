import SwiftUI
import UIKit
import XCTest
@testable import Flick

/// Draws Settings → Link and the Home chip to PNG on the simulator, no tapping.
/// Skipped unless FLICK_SHOTS_DIR is set (pass it as TEST_RUNNER_FLICK_SHOTS_DIR):
///
///   TEST_RUNNER_FLICK_SHOTS_DIR=$PWD/../docs/screenshots/link xcodebuild test -project Flick.xcodeproj -scheme Flick \
///     -destination 'platform=iOS Simulator,name=Flick iPhone' -only-testing:FlickTests/LinkShotsTests -jobs 2
///
/// Sample computers only; the keys it writes are removed again.
final class LinkShotsTests: XCTestCase {
    private var out: URL?
    private let keys = ["link.desktops", "link.default"]
    private let pin = String(repeating: "ab", count: 32)

    override func setUpWithError() throws {
        guard let dir = ProcessInfo.processInfo.environment["FLICK_SHOTS_DIR"] else {
            throw XCTSkip("set FLICK_SHOTS_DIR to render")
        }
        out = URL(fileURLWithPath: dir)
        try FileManager.default.createDirectory(at: out!, withIntermediateDirectories: true)
        keys.forEach { UserDefaults.standard.removeObject(forKey: $0) }
    }

    override func tearDown() {
        keys.forEach { UserDefaults.standard.removeObject(forKey: $0) }
    }

    private func seed(default id: String?) {
        let list = [("a1", "Studio PC", "windows", "192.168.1.21"), ("b2", "MacBook", "mac", "192.168.1.24"),
                    ("c3", "Studio", "linux", "192.168.1.30")]
            .map { LinkDesktop(id: $0.0, name: $0.1, kind: $0.2, hosts: [$0.3], port: 8767, pin: pin) }
        UserDefaults.standard.set(try? JSONEncoder().encode(list), forKey: "link.desktops")
        if let id { UserDefaults.standard.set(id, forKey: "link.default") }
    }

    /// Settings' own look: the ink page and its padding, the Link section inside.
    private func page(_ assistant: Assistant) -> some View {
        ScrollView {
            LinkSection(assistant: assistant).padding(20)
        }
        .background(Color.ink)
        .preferredColorScheme(.dark)
    }

    @MainActor
    private func shot<V: View>(_ name: String, size: CGSize = CGSize(width: 393, height: 852), _ view: V) throws {
        let scene = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first
        let window = scene.map { UIWindow(windowScene: $0) } ?? UIWindow()
        window.frame = CGRect(origin: .zero, size: size)
        let host = UIHostingController(rootView: view)
        host.view.backgroundColor = UIColor(Color.ink)
        window.rootViewController = host
        window.overrideUserInterfaceStyle = .dark
        window.isHidden = false
        host.view.frame = window.bounds
        host.view.layoutIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(1.0))
        host.view.layoutIfNeeded()
        let format = UIGraphicsImageRendererFormat()
        format.scale = 3
        let image = UIGraphicsImageRenderer(size: size, format: format).image { _ in
            host.view.drawHierarchy(in: CGRect(origin: .zero, size: size), afterScreenUpdates: true)
        }
        window.isHidden = true
        let file = out!.appendingPathComponent(name + ".png")
        try XCTUnwrap(image.pngData()).write(to: file)
        print("shot \(file.path)")
    }

    @MainActor
    private func assistant() -> Assistant { Assistant(remote: nil, voice: TestVoice()) }

    @MainActor func testSettingsLinkNoDevices() throws {
        try shot("ios-settings-link-empty", size: CGSize(width: 393, height: 1000), page(assistant()))
    }

    @MainActor func testSettingsLinkPairedDevices() throws {
        seed(default: "b2")
        try shot("ios-settings-link-devices", size: CGSize(width: 393, height: 1000), page(assistant()))
    }

    /// A computer's QR code opened in Flick: address and code filled in, waiting for the tap.
    @MainActor func testSettingsLinkPairingFromQr() throws {
        let app = assistant()
        app.pairLink = LinkCodes.parse(try XCTUnwrap(URL(string: "flick://link/pair?h=192.168.1.24&p=8767&c=7K3MQ9XA4TDV8HWE&f=\(pin)&n=MacBook")))
        try XCTUnwrap(app.pairLink)
        try shot("ios-settings-link-pairing-from-qr", size: CGSize(width: 393, height: 1000), page(app))
    }

    @MainActor func testHomeChip() throws {
        seed(default: "b2")
        try shot("ios-home-chip", Home(assistant: assistant()).preferredColorScheme(.dark))
    }

    @MainActor func testHomeNoChip() throws {
        try shot("ios-home-no-chip", Home(assistant: assistant()).preferredColorScheme(.dark))
    }
}
