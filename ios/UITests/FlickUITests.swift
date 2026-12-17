import XCTest

final class FlickUITests: XCTestCase {
    @MainActor
    func testHomeAndSettings() {
        let app = XCUIApplication()
        app.launch()
        XCTAssertTrue(app.buttons["Start Flick"].waitForExistence(timeout: 10))
        capture("Home")
        app.buttons["Settings"].tap()
        XCTAssertTrue(app.buttons["Pair runner"].waitForExistence(timeout: 5))
        capture("Settings")
        app.buttons["Mac"].tap()
        XCTAssertTrue(app.buttons["Pair Mac"].waitForExistence(timeout: 5))
        capture("Mac")
        app.buttons["iPhone"].tap()
        XCTAssertTrue(app.buttons["Pair runner"].waitForExistence(timeout: 5))
        app.buttons["Done"].tap()
        XCTAssertTrue(app.buttons["Start Flick"].waitForExistence(timeout: 5))
    }

    @MainActor
    private func capture(_ name: String) {
        let image = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        image.name = name
        image.lifetime = .keepAlways
        add(image)
    }
}
