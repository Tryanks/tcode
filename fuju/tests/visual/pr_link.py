"""Verify the PR editor, the disabled empty action and the host's invalid-reference response."""


def capture_pr_link(driver):
    driver.find_text("Commit", x_min=500, y_max=60, timeout=30)
    driver.click(94, 67)
    driver.find_text("Quick thread", timeout=10)
    driver.input("type", "--clearmodifiers", "Toggle diff panel")
    driver.key("Return")
    driver.find_text("Plan", x_min=500, y_max=70, timeout=12)
    driver.click(driver.width - 350, 20)
    driver.find_text("No linked pull requests", x_min=600, timeout=12)
    driver.click_text("Link pull request", x_min=600)
    dialog = (driver.width // 2 - 226, 74, driver.width // 2 + 226, 310)
    driver.find_text("Paste a pull request URL", timeout=10)

    def submit():
        # The primary button is next to Cancel in both renderers. Its white label can
        # have too little contrast for OCR in the disabled state.
        x, y = driver.find_text("Cancel", x_min=dialog[0], x_max=dialog[2], y_min=210, y_max=300)
        driver.click(x + 68, y)

    driver.attempt("pr-link-dialog", lambda: driver.capture("pr-link-dialog", "Paste a pull request URL", region=dialog))

    def empty():
        submit()
        driver.capture("pr-link-empty", "Paste a pull request URL", region=dialog)
        driver.results["pr-link-empty"]["input"] = "Click the disabled Link action with an empty editor"

    driver.attempt("pr-link-empty", empty)

    def invalid():
        driver.click(driver.width // 2, driver.height // 10 + 108)
        driver.input("type", "--clearmodifiers", "invalid reference")
        driver.find_text("invalid reference", x_min=dialog[0], x_max=dialog[2], timeout=10)
        submit()
        driver.capture("pr-link-invalid", "URL or number", region=dialog)
        driver.results["pr-link-invalid"]["input"] = "Submit invalid reference through the enabled Link button"

    driver.attempt("pr-link-invalid", invalid)
