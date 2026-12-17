import CoreGraphics
import Testing
@testable import FlickApp

/// The confirmation capsule opens beside Flick's cursor and never off screen.
@Test func confirmCapsuleOpensBesideTheCursor() {
    let right = CursorConfirm.origin(tip: CGPoint(x: 200, y: 300), width: 380, screenMaxX: 1440)
    #expect(right > 200)
    let left = CursorConfirm.origin(tip: CGPoint(x: 1300, y: 300), width: 380, screenMaxX: 1440)
    #expect(left + 380 <= 1300)
}

/// The idle island's outline: square top against the screen edge, round bottom.
@Test func notchShapeHasASquareTop() {
    let p = NotchShape(bottomRadius: 12).path(in: CGRect(x: 0, y: 0, width: 200, height: 32))
    #expect(p.contains(CGPoint(x: 0.5, y: 0.5)))       // top-left corner filled
    #expect(!p.contains(CGPoint(x: 0.5, y: 31.5)))     // bottom-left corner rounded off
}

@Test func noNotchMeansTheIslandHangsUnderTheMenuBar() {
    #expect(!NotchGeometry.none.present)
    #expect(NotchGeometry(width: 186, height: 32).present)
}
