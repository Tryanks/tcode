"""Open both split orientations through the native command and select a saved thread."""


def capture_panes(driver):
    def split(name, shortcut):
        # The thread loads asynchronously. Target its composer so the shortcut reaches the app.
        driver.find_text("Field Notes", x_max=255, timeout=35)
        try:
            driver.find_text("Extra spaces", x_min=255, timeout=2)
        except LookupError:
            driver.find_text("Settled", x_max=255, timeout=15)
            try:
                driver.find_text("Search notebook", x_max=255, timeout=1)
            except LookupError:
                driver.click_text("Settled", x_max=255)
            driver.click_text("Search notebook", x_max=255)
            driver.find_text("Extra spaces", x_min=255, timeout=8)
        driver.click_text("Ask anything", x_min=255)
        driver.key(shortcut)
        header = ({"x_min": 725, "y_max": 52} if name == "panes-columns"
                  else {"x_min": 255, "y_min": 398, "y_max": 454})
        for attempt in range(3):
            driver.click_text("Add sample", x_max=251, y_min=145)
            try:
                driver.find_text("Add sample", timeout=2, **header)
                break
            except LookupError:
                if attempt == 2:
                    raise
        driver.find_text("Extra spaces", x_min=255)
        driver.capture(name, "Add sample", x_min=255)
        if name == "panes-columns":
            driver.click(1104, 630)
        else:
            driver.click(900, 640)
        driver.key("ctrl+shift+w")

    driver.attempt("panes-columns", lambda: split("panes-columns", "ctrl+d"))
    driver.attempt("panes-rows", lambda: split("panes-rows", "ctrl+shift+d"))
