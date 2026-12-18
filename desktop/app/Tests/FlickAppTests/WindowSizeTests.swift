import AppKit
import Testing
@testable import FlickApp

/// "What Flick sends" and History opened one point wide: the window did not
/// take its view's size. Consent that cannot be seen cannot be given.
@MainActor
@Test func everyWindowOpensAtItsViewsSize() {
    let state = onboardingState()
    for (name, least) in [("disclosure", CGSize(width: 480, height: 250)), ("history", CGSize(width: 780, height: 520)),
                          ("settings", SettingsView.size)] {
        let w = AppWindows.make(name, state: state)
        let size = w.contentLayoutRect.size
        #expect(size.width >= least.width - 1 && size.height >= least.height - 60, "\(name) opened at \(size)")
        w.close()
    }
}
