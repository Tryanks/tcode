import XCTest

final class InvitationTests: XCTestCase {
    @MainActor
    func testBackDismissesTheInvitationKeyboard() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments += ["-AppleLanguages", "(en)", "-AppleLocale", "en_US"]
        app.launch()
        let add = app.buttons["Add a machine"]
        XCTAssertTrue(add.waitForExistence(timeout: 15))
        add.tap()
        let field = app.textFields["Invitation link"]
        XCTAssertTrue(field.waitForExistence(timeout: 5))
        field.tap()
        let keyboard = app.keyboards.firstMatch
        XCTAssertTrue(keyboard.waitForExistence(timeout: 5))
        app.buttons["Threads"].tap()
        XCTAssertTrue(keyboard.waitForNonExistence(timeout: 5))
        XCTAssertTrue(field.exists)
        app.buttons["Threads"].tap()
        XCTAssertTrue(add.waitForExistence(timeout: 5))
    }
}
