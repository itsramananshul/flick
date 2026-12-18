import Foundation
import Testing
@testable import FlickClient

/// A browser is an app the system has registered as one, never a name on a list.
@Suite struct BrowsersTests {
    @Test func anAppTheSystemRegisteredIsABrowserWhateverItsName() {
        let b = Browsers(registered: { ["org.nobody.heardofit"] })
        #expect(b.isBrowser("org.nobody.HeardOfIt") == true)
        #expect(b.isBrowser("com.google.Chrome") == false)  // not registered on this Mac
        #expect(b.isBrowser(nil) == nil)
        #expect(b.isBrowser("") == nil)
    }

    @Test func theSystemIsAskedOnceThenAgainWhenOld() async throws {
        final class Box: @unchecked Sendable {
            let lock = NSLock()
            var reads = 0, clock = 0.0
            func with<T>(_ f: (Box) -> T) -> T { lock.lock(); defer { lock.unlock() }; return f(self) }
        }
        let box = Box()
        let b = Browsers(registered: { box.with { $0.reads += 1; return $0.reads == 1 ? ["a.b"] : ["a.b", "new.one"] } },
                         now: { box.with { $0.clock } })
        for _ in 0..<5 { #expect(b.isBrowser("new.one") == false) }
        #expect(box.with { $0.reads } == 1)
        box.with { $0.clock = Browsers.keepFor + 1 }
        _ = b.isBrowser("new.one")  // answers at once, asks again behind
        for _ in 0..<200 where b.isBrowser("new.one") != true { try await Task.sleep(for: .milliseconds(10)) }
        #expect(b.isBrowser("new.one") == true)
    }

    @Test func safariIsRegisteredHereAndAnEditorIsNot() {
        let ids = Browsers.registeredWithSystem()
        #expect(ids.contains("com.apple.safari"))
        #expect(!ids.contains("com.apple.textedit"))  // opens HTML files, not web addresses
    }
}
