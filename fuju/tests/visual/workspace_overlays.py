"""Read-only composer and project menus from the populated desktop conversation."""


def capture_workspace_overlays(driver):
    sidebar = (0, 45, 255, driver.height - 55)
    driver.find_text("Field Notes", region=sidebar, timeout=60)
    driver.attempt("chat", lambda: driver.capture("chat", "Extra spaces are ignored"))
    driver.find_text("Project checkout", x_min=255, y_min=driver.height - 90, timeout=12)

    def open_menu(name, click, witness):
        try:
            click()
            driver.capture(name, witness)
        finally:
            driver.key("Escape")
            # Clicking empty space also closes menus supported by pointer-only platforms.
            driver.click(driver.width - 30, 115)

    def composer_picker(label, fallback):
        try:
            driver.click_text(label, x_min=256, y_min=driver.height - 115, timeout=1)
        except LookupError:
            driver.click(*fallback)

    driver.attempt("composer-models", lambda: open_menu(
        "composer-models", lambda: composer_picker("gpt-5.4", (490, driver.height - 76)), "Search model"))
    driver.attempt("composer-permissions", lambda: open_menu(
        "composer-permissions", lambda: composer_picker("Ask for approval", (680, driver.height - 76)), "Approve for me"))

    def project_context():
        x, y = driver.find_text("Field Notes", region=sidebar)
        driver.input("mousemove", x, y, "click", 3)
        driver.input("mousemove", driver.width + 15, driver.height + 15)
    driver.attempt("project-menu", lambda: open_menu("project-menu", project_context, "Thread rules"))
