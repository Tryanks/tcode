import XCTest

final class InvitationTests: XCTestCase {
    @MainActor
    private func openInvitation(in app: XCUIApplication) -> (field: XCUIElement, keyboard: XCUIElement) {
        continueAfterFailure = false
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
        return (field, keyboard)
    }

    @MainActor
    func testBackDismissesTheInvitationKeyboard() {
        let app = XCUIApplication()
        let (field, keyboard) = openInvitation(in: app)
        app.buttons["Threads"].tap()
        XCTAssertTrue(keyboard.waitForNonExistence(timeout: 5))
        XCTAssertTrue(field.exists)
        app.buttons["Threads"].tap()
        XCTAssertTrue(app.buttons["Add a machine"].waitForExistence(timeout: 5))
    }

    @MainActor
    func testSpacebarDragMovesTheInsertionPointInBothDirections() {
        let app = XCUIApplication()
        let (field, keyboard) = openInvitation(in: app)
        func dragSpacebar(by distance: CGFloat) {
            let space = keyboard.keys["space"].coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
            space.press(forDuration: 0.8,
                        thenDragTo: space.withOffset(CGVector(dx: distance, dy: 0)),
                        withVelocity: .slow, thenHoldForDuration: 0.25)
        }
        for key in "abcdef" { keyboard.keys[String(key)].tap() }
        dragSpacebar(by: -75)
        keyboard.keys["x"].tap()
        XCTAssertEqual(field.value as? String, "xabcdef")
        dragSpacebar(by: 75)
        keyboard.keys["y"].tap()
        XCTAssertEqual(field.value as? String, "xabcdefy")
    }
}
