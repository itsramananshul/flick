import CoreGraphics
import Testing
@testable import FlickCore

/// Background scroll in a web page: which element to bring into view next.
struct ScrollPickTests {
    let viewport = CGRect(x: 0, y: 100, width: 800, height: 600)  // y 100...700

    @Test func downPicksTheNearestElementBelowTheEdge() {
        let rows = [CGRect(x: 0, y: 120, width: 800, height: 40),   // in view
                    CGRect(x: 0, y: 760, width: 800, height: 40),   // below, farther
                    CGRect(x: 0, y: 705, width: 800, height: 40)]   // just below
        #expect(ScrollPick.nextOffscreen(viewport: viewport, candidates: rows, direction: .down) == 2)
    }

    @Test func aClippedRowIsUsedWhenNothingIsFullyPastTheEdge() {
        let rows = [CGRect(x: 0, y: 0, width: 800, height: 900),    // a wrapper spanning everything
                    CGRect(x: 0, y: 650, width: 800, height: 120)]  // clipped by the bottom edge
        #expect(ScrollPick.nextOffscreen(viewport: viewport, candidates: rows, direction: .down) == 1)
    }

    @Test func upAndNothingToScroll() {
        let rows = [CGRect(x: 0, y: 20, width: 800, height: 60), CGRect(x: 0, y: 300, width: 800, height: 40)]
        #expect(ScrollPick.nextOffscreen(viewport: viewport, candidates: rows, direction: .up) == 0)
        #expect(ScrollPick.nextOffscreen(viewport: viewport, candidates: [rows[1]], direction: .down) == nil)
    }

    @Test func aPageTargetReachesAboutOneViewportPastTheEdge() {
        let rows = (0..<30).map { CGRect(x: 0, y: 100 + CGFloat($0) * 50, width: 800, height: 40) }  // y 100 ... 1590
        // Past the bottom edge (700) and ending by 700 + 0.9 * 600 = 1240: the row at 1200...1240 reaches farthest.
        let i = ScrollPick.pageTarget(viewport: viewport, candidates: rows, direction: .down)
        #expect(i.map { rows[$0].minY } == 1200)
        // Nothing within a page: the nearest past the edge.
        let far = [CGRect(x: 0, y: 2000, width: 800, height: 40), CGRect(x: 0, y: 3000, width: 800, height: 40)]
        #expect(ScrollPick.pageTarget(viewport: viewport, candidates: far, direction: .down) == 0)
        #expect(ScrollPick.pageTarget(viewport: viewport, candidates: rows, direction: .up) == nil)
    }

    @Test func pagesFromAWheelAmount() {
        #expect(ScrollPick.pages(points: -325, extent: 600) == 1)
        #expect(ScrollPick.pages(points: -1300, extent: 600) == 2)
        #expect(ScrollPick.pages(points: 50_000, extent: 600) == 10)
    }
}
