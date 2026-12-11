"""Exercise the link dialog using a local thread and an invalid reference."""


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

    def dialog():
        driver.capture("pr-link-dialog", "Paste a pull request URL", region=(300, 70, 900, 500))

    driver.attempt("pr-link-dialog", dialog)
    driver.key("Return")
    driver.attempt("pr-link-empty", lambda: driver.capture("pr-link-empty", "enter 123 or", x_min=300))
    driver.input("type", "--clearmodifiers", "invalid reference")
    driver.key("Return")
    driver.attempt("pr-link-invalid", lambda: driver.capture("pr-link-invalid", "a pull request URL or number", x_min=300))
