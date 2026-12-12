"""Drive the ordinary launch and navigation paths in each client."""


def capture_routes(driver, groups):
    # Wait for the live index to hydrate on each independently launched client.
    try:
        driver.find_text("Field Notes", x_max=255, timeout=18)
    except LookupError:
        pass
    if not driver.results.get("chat", {}).get("captured"):
        driver.attempt("chat", lambda: driver.capture("chat", "Extra spaces are ignored"))
    if "palette" in groups:
        def palette():
            try:
                driver.click_text("Search", x_max=255, y_min=35, y_max=95, timeout=2)
            except LookupError:
                driver.click(74, 68)
            driver.capture("palette", "Toggle terminal")
        driver.attempt("palette", palette)
        driver.key("Escape")
    if "empty" in groups:
        def empty():
            driver.click_text("Add sample", x_max=255)
            # This quiet existing thread has no turns and no provider is launched.
            driver.capture("empty", "Add sample notebooks", x_min=256)
        driver.attempt("empty", empty)
    if "queue" in groups:
        def queue():
            for message in ("Review the notebook filter", "Check the empty query"):
                # Use a future local time; no message is dispatched by the fixture.
                driver.click_text("Ask anything", x_min=255)
                driver.input("type", "--clearmodifiers", "/later 23:59 " + message)
                driver.key("Return")
                driver.find_text("Ask anything", x_min=255)
            driver.capture("queue", "Review the notebook filter", x_min=255)
        driver.attempt("queue", queue)
    if "machines" in groups:
        def machines():
            driver.click_text("This machine", x_max=255)
            driver.capture("machines", "No machines added yet")
        driver.attempt("machines", machines)

        def pairing():
            driver.click_text("Paste an invitation link")
            driver.capture("pair", "Paste the invitation a machine shows")
        driver.attempt("pair", pairing)
    if "tools" in groups:
        from tool_routes import capture_tools
        capture_tools(driver)
    if "settings" in groups:
        def settings():
            driver.click_text("Settings", x_max=255, y_min=driver.height // 2)
            driver.capture("settings-general", "language", x_min=255)
        driver.attempt("settings-general", settings)
        if driver.results["settings-general"]["captured"]:
            from settings_routes import capture_settings
            capture_settings(driver)
