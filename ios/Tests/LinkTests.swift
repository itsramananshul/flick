import XCTest
@testable import Flick

final class LinkTests: XCTestCase {
    // The same vectors as desktop/tests/test_link.py and the Android LinkCodesTest.
    private let pin = String(repeating: "a", count: 64)
    private let nonce = "0123456789abcdef0123456789abcdef"
    private let token = String(repeating: "b", count: 64)

    func testCodesNormalizeLikeTheComputer() {
        XCTAssertEqual(LinkCodes.normalize("abcd-efgh-jkmn-pqrs"), "ABCDEFGHJKMNPQRS")
        XCTAssertEqual(LinkCodes.normalize(" ABCD EFGH JKMN PQRS "), "ABCDEFGHJKMNPQRS")
        XCTAssertEqual(LinkCodes.normalize("oooo-iiii-llll-0000"), "0000111111110000")
        XCTAssertNil(LinkCodes.normalize("ABCD-EFGH-JKMN"))
        XCTAssertNil(LinkCodes.normalize("ABCD-EFGH-JKMN-PQRU"))
    }

    func testProofsMatchTheOtherPlatforms() throws {
        let key = try XCTUnwrap(LinkCodes.key("abcd-efgh-jkmn-pqrs"))
        XCTAssertEqual(key.withUnsafeBytes { Data($0) }.hex,
                       "d6ded05928f5efa69f968d20a86b0b6af134ad62afba11650f6b602ef12a389d")
        XCTAssertEqual(LinkCodes.joinerProof(key, pin: pin, nonce: nonce),
                       "19694bdb3da3cba2cb98389b89832ead50895d33639e02ba32d242ee2af5758a")
        XCTAssertEqual(LinkCodes.inviterConfirm(key, pin: pin, nonce: nonce, token: token),
                       "e68c4158210915ef5895e254a40edf4b2d620c32be99993801c3b0f3d8033f4c")
    }

    func testPairLinks() throws {
        let url = try XCTUnwrap(URL(string: "flick://link/pair?h=192.168.1.20&p=8767&c=ABCD-EFGH-JKMN-PQRS&f=\(pin)&n=Studio"))
        XCTAssertEqual(LinkCodes.parse(url),
                       LinkCodes.PairLink(host: "192.168.1.20", port: 8767, code: "ABCDEFGHJKMNPQRS", pin: pin, name: "Studio"))
        for bad in ["flick://link/pair?h=192.168.1.20&p=8767&c=ABCD-EFGH-JKMN-PQRS&f=abc",
                    "flick://link/pair?h=bad host&p=8767&c=ABCD-EFGH-JKMN-PQRS&f=\(pin)",
                    "https://link/pair?h=192.168.1.20&p=8767&c=ABCD-EFGH-JKMN-PQRS&f=\(pin)"] {
            if let url = URL(string: bad) { XCTAssertNil(LinkCodes.parse(url), bad) }
        }
    }

    private let me = LinkRoute.Node(id: String(repeating: "0", count: 32), name: "Sam's iPhone", kind: "iphone", via: nil)
    private let mac = LinkRoute.Node(id: String(repeating: "1", count: 32), name: "Sam's MacBook", kind: "mac",
                                     via: String(repeating: "1", count: 32))
    private let pc = LinkRoute.Node(id: String(repeating: "2", count: 32), name: "Studio PC", kind: "windows",
                                    via: String(repeating: "2", count: 32))
    private let pixel = LinkRoute.Node(id: String(repeating: "3", count: 32), name: "Pixel 9", kind: "android",
                                       via: String(repeating: "1", count: 32))

    private func route(_ text: String, default target: String? = nil) -> LinkRoute.Decision {
        LinkRoute.route(text, me: me, desktops: [mac, pc], phones: [pixel], defaultTarget: target)
    }

    func testDevicePhrasesPickTheNode() {
        XCTAssertEqual(route("On my Mac, open Chrome"), .remote("open Chrome", mac))
        XCTAssertEqual(route("open Notepad on Windows."), .remote("open Notepad", pc))
        XCTAssertEqual(route("on Studio PC: open Notepad"), .remote("open Notepad", pc))
        XCTAssertEqual(route("on my Android, open Maps"), .remote("open Maps", pixel))
        XCTAssertEqual(route("on my phone, open Maps"), .here("open Maps"))
        XCTAssertEqual(route("On my iPhone open Notes"), .here("open Notes"))
    }

    func testPlainRequestsUseTheDefault() {
        XCTAssertEqual(route("open Chrome"), .here("open Chrome"))
        XCTAssertEqual(route("open Chrome", default: mac.id), .remote("open Chrome", mac))
        XCTAssertEqual(route("turn on the pc"), .here("turn on the pc"))
        XCTAssertEqual(route("search for iphone cases on amazon"), .here("search for iphone cases on amazon"))
        XCTAssertEqual(route("open Chrome", default: "f" + String(repeating: "0", count: 31)),
                       .refused("open Chrome", "The default device is no longer paired. Choose another in Settings."))
    }

    func testUnpairedKindsAreRefused() {
        XCTAssertEqual(LinkRoute.route("on linux, open a terminal", me: me, desktops: [mac], phones: [], defaultTarget: nil),
                       .refused("open a terminal", "No Linux computer is paired with this device."))
    }

    func testNewNotesSkipWhatWasShown() {
        XCTAssertEqual(LinkNode.newNotes(["a", "b"], ["b", "c"]), ["c"])
        XCTAssertEqual(LinkNode.newNotes([], ["a"]), ["a"])
        XCTAssertEqual(LinkNode.newNotes(["a"], ["x", "y"]), ["x", "y"])
    }
}
