import Testing
@testable import FlickCore

/// What a click at a point presses, for the brain's Close and Quit question.
@Suite struct PointTargetTests {
    @Test func theIconInsideAButtonIsTheButton() {
        let window = FakeNode("AXWindow", title: "Notes")
        let tab = window.add(FakeNode("AXRadioButton", title: "Inbox"))
        let close = tab.add(FakeNode("AXButton", label: "Close"))
        let icon = close.add(FakeNode("AXImage"))
        #expect(PointTarget.pick(from: icon) === close)
        #expect(PointTarget.pick(from: tab) === tab)
    }

    @Test func nothingPressableIsTheElementItself() {
        let window = FakeNode("AXWindow", title: "Notes")
        let text = window.add(FakeNode("AXStaticText", value: "hello"))
        #expect(PointTarget.pick(from: text) === text)
        #expect(PointTarget.pick(from: window) === window)
    }

    @Test func anAncestorTooFarUpDoesNotStandForIt() {
        var n = FakeNode("AXButton", title: "Close")
        let button = n
        for _ in 0..<5 { n = n.add(FakeNode("AXGroup")) }
        let keep = [button]  // parents are weak
        #expect(PointTarget.pick(from: n) === n)
        #expect(keep.count == 1)
    }

    @Test func aPasswordFieldIsNeverNamed() {
        let field = FakeNode("AXTextField", subrole: "AXSecureTextField", label: "Password")
        let inner = field.add(FakeNode("AXGroup"))
        #expect(PointTarget.pick(from: field) == nil)
        #expect(PointTarget.pick(from: inner) == nil)
    }

    @Test func anUnnamedRedButtonIsNamedByItsSubrole() {
        #expect(PointTarget.label("", title: "", subrole: "AXCloseButton") == "close button")
        #expect(PointTarget.label("Schließen", title: "", subrole: "AXCloseButton") == "Schließen")
        #expect(PointTarget.label("", title: "", subrole: "AXMinimizeButton") == "")
    }
}
