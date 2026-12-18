import CoreGraphics
import Testing

@testable import FlickClient

/// A floating panel belongs to the app's windows and covers the document
/// behind it, wherever AX lists it.
@Suite struct WindowDepthTests {
    @Test func floatingPanelsCountAndMenusDoNot() {
        for level in [CGWindowLevelForKey(.normalWindow), CGWindowLevelForKey(.floatingWindow), CGWindowLevelForKey(.modalPanelWindow),
                      CGWindowLevelForKey(.utilityWindow)] {
            #expect(ScreenCapturer.appWindowLevels.contains(Int(level)))
        }
        for level in [CGWindowLevelForKey(.mainMenuWindow), CGWindowLevelForKey(.statusWindow), CGWindowLevelForKey(.desktopWindow)] {
            #expect(!ScreenCapturer.appWindowLevels.contains(Int(level)))
        }
    }

    @Test func thePanelInFrontComesFirst() {
        let doc = CGRect(x: 0, y: 0, width: 800, height: 600), panel = CGRect(x: 400, y: 50, width: 300, height: 500)
        let order = ScreenElementReader.frontToBack([(node: "document", frame: doc, depth: 1), (node: "panel", frame: panel, depth: 0)])
        #expect(order.map(\.node) == ["panel", "document"])
    }

    @Test func equalDepthKeepsTheOrderGiven() {
        let r = CGRect(x: 0, y: 0, width: 8, height: 8)
        #expect(ScreenElementReader.frontToBack([(node: "a", frame: r, depth: 0), (node: "b", frame: r, depth: 0)]).map(\.node) == ["a", "b"])
    }
}
