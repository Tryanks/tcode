"""Capture settings destinations by their visible labels, on either desktop client."""

import time


def capture_settings(driver):
    if getattr(driver, "targets", None) == {"settings-harness-permissions"}:
        from harness_routes import capture_harness_permissions
        driver.click_text("Harnesses", x_max=255)
        capture_harness_permissions(driver, compact=False)
        return
    if getattr(driver, "scene", None) == "settings-acp-installed":
        from harness_routes import capture_installed_acp
        driver.click_text("Harnesses", x_max=255)
        capture_installed_acp(driver, compact=False)
        return
    driver.attempt("settings-general", lambda: driver.capture("settings-general", expected="Appearance", x_min=255))

    def navigate(label):
        try:
            driver.click_text(label, x_max=255)
        except LookupError:
            driver.scroll(125, driver.height // 2, 6)
            try:
                driver.click_text(label, x_max=255)
            except LookupError:
                driver.scroll(125, driver.height // 2, -12)
                driver.click_text(label, x_max=255)

    # A witness belongs to the body of the destination, never just its navigation label.
    for slug, label, witness in (
        ("remote", "Remote", "Let other devices connect"),
        ("spaces", "Shared spaces", "Remote access is off"),
        ("group", "Machine group", "Remote access is off"),
        ("traverse", "Traverse", "Official"),
        ("threads", "Threads", "Delete confirmation"),
        ("control", "Control", "Available models"),
        ("collaboration", "Collaboration", "decision model"),
        ("harnesses", "Harnesses", "Add Harness"),
        ("git-platforms", "Git Platforms", "pull requests"),
        ("usage", "Usage", "Claude Code"),
        ("plugins", "Plugins", "Claude Code"),
        ("archived", "Archived Threads", "No archived threads"),
        ("computer-use", "Computer Use", "Enable computer use"),
        ("preview", "Preview", "Enable Preview"),
        ("maintenance", "Maintenance", "Performance"),
    ):
        def take(slug=slug, label=label, witness=witness):
            navigate(label)
            driver.capture("settings-" + slug, expected=witness, x_min=255)

        driver.attempt("settings-" + slug, take)

    def market(custom=False, invalid=False):
        navigate("Harnesses")
        driver.click_text("Add Harness", x_min=255, timeout=12)
        center = driver.width // 2
        dialog = (center - 335, 65, center + 338, 630)
        try:
            if not custom:
                driver.capture("settings-acp-marketplace", expected="Custom")
                return
            driver.click_text("Custom", region=(dialog[0], 490, dialog[2], 630), timeout=8)
            if not invalid:
                driver.capture("settings-acp-custom", expected="standard input", region=dialog)
                return
            # A harmless unterminated argument remains in the form; it cannot install a harness.
            x, y = driver.find_text("My Harness", region=dialog, timeout=8)
            driver.click(x, y)
            driver.input("type", "--clearmodifiers", "Draft harness")
            driver.click(x, y + 44)
            driver.input("type", "--clearmodifiers", "fixture-no-execution")
            driver.click(x, y + 88)
            driver.input("type", "--clearmodifiers", "'unclosed")
            try:
                driver.click_text("Add", x_min=center, y_min=y + 60, region=dialog, timeout=2)
            except LookupError:
                # Light-theme OCR can miss the white label on the blue trailing button.
                _, action_y = driver.find_text("Cancel", x_min=center, y_min=y + 60, region=dialog, timeout=6)
                driver.click(center + 245, action_y)
            driver.capture("settings-acp-custom-arguments", expected="These arguments cannot be read", region=dialog)
        finally:
            driver.key("Escape")

    driver.attempt("settings-acp-marketplace", market)
    driver.attempt("settings-acp-custom", lambda: market(True))
    if driver.targets and "settings-acp-custom-arguments" in driver.targets:
        driver.attempt("settings-acp-custom-arguments", lambda: market(True, True))

    def detail(section, choices, name, witness, dismiss=True):
        navigate(section)
        for choice in choices:
            try:
                driver.click_text(choice, x_min=255, timeout=1.5)
                break
            except LookupError:
                continue
        else:
            raise LookupError(f"No action {choices!r} on {section}")
        try:
            center = driver.width // 2
            region = (center - 240, 68, center + 250, 410) if name == "settings-add-git-platform" else None
            driver.capture(name, expected=witness, region=region)
        finally:
            if dismiss:
                driver.key("Escape")

    for section, choices, slug, witness in (
        ("Harnesses", ("Claude Code",), "settings-harness-install", "on PATH"),
        ("Git Platforms", ("Add Git platform", "Add Git"), "settings-add-git-platform", "Azure DevOps"),
        ("Git Platforms", ("github.com", "GitHub", "Connect", "Manage"), "settings-git-host", "token"),
        ("Collaboration", ("New collaboration", "New"), "settings-new-collaboration", "Decision model"),
    ):
        driver.attempt(slug, lambda section=section, choices=choices, slug=slug, witness=witness:
                       detail(section, choices, slug, witness))
    def decision_models():
        navigate("Collaboration")
        driver.click_text("New", x_min=255, y_max=160, timeout=8)
        driver.click_text("Choose the decision model", timeout=8)
        try:
            driver.capture("settings-decision-models", "claude-opus-5-5", region=(264, 40, 1000, 760))
        finally:
            driver.key("Escape")
            driver.key("Escape")

    if driver.targets and "settings-decision-models" in driver.targets:
        driver.attempt("settings-decision-models", decision_models)

    def browse_plugins():
        navigate("Plugins")
        try:
            driver.click_text("Browse plugins", x_min=255, timeout=2)
        except LookupError:
            _, y = driver.find_text("Each account keeps its plugins", x_min=255)
            right = (driver.width + 255 + min(768, driver.width - 255 - 48)) / 2
            driver.click(round(right - 68), y + 3)
        driver.find_text("Browse Claude Code plugins", x_min=255, timeout=8)
        driver.capture("settings-browse-plugins", expected="No plugins available", x_min=255)
        driver.click_text("Search plugins", x_min=255)
        driver.input("type", "--clearmodifiers", "Notebook")
        driver.find_text("Notebook", x_min=255)
        driver.click_text("Claude Code", x_min=255, y_min=54, y_max=107)
        driver.find_text("Each account keeps its plugins", x_min=255)

    driver.attempt("settings-browse-plugins", browse_plugins)

    def project_rules():
        navigate("Threads")
        for _ in range(12):
            try:
                driver.click_text("Add project", x_min=255, timeout=.5)
                break
            except LookupError:
                driver.scroll(750, driver.height - 130, 3)
        else:
            raise LookupError("Project override selector is missing")
        for label in ("Quick Chat", "Field Notes", "Visual fixture", "Quick chat"):
            try:
                driver.click_text(label, x_min=255, timeout=1)
                break
            except LookupError:
                continue
        else:
            # Fuju's native popup is a separate top-level surface. Use the focused menu item's
            # keyboard path when neither contrast pass recognizes the seeded project's label.
            driver.key("Down")
            driver.key("Return")
        try:
            center = driver.width // 2
            driver.capture("settings-project-thread-rules", expected="Use default",
                           region=(center - 224, 78, center + 224, 364))
        finally:
            driver.key("Escape")

    driver.attempt("settings-project-thread-rules", project_rules)

    def restore_confirmation():
        navigate("Maintenance")
        try:
            driver.click_text("Restore defaults", x_min=255)
        except LookupError:
            # The original uses red on white for this action, which monochrome OCR can miss.
            # Its trailing button is centered vertically against the four-line reset description.
            _, y = driver.find_text("Restore all defaults", x_min=255)
            right = (driver.width + 255) / 2 + min(768, driver.width - 255 - 48) / 2
            driver.click(round(right - 80), y + 24)
        try:
            driver.capture("settings-restore-confirmation", expected="Restore default settings")
        finally:
            driver.key("Escape")

    driver.attempt("settings-restore-confirmation", restore_confirmation)

    # These pages require the installed-provider / paused-platform fixture, supplied separately.
    def harness_child(name):
        navigate("Harnesses")
        driver.click_text("Codex", x_min=255, y_min=52, timeout=8)
        center = driver.width // 2
        modal = (center - 380, 60, center + 380, driver.height)
        try:
            capture_harness_child(driver, name, modal)
        finally:
            driver.key("Escape")

    for name in ("settings-harness-profile", "settings-harness-add-account"):
        if driver.targets and name in driver.targets:
            driver.attempt(name, lambda name=name: harness_child(name))

    if driver.targets and "settings-harness-account" in driver.targets:
        driver.attempt("settings-harness-account", lambda: detail("Harnesses", ("Codex",),
                       "settings-harness-account", "Field Notes account"))
    if driver.targets and "settings-host-managed" in driver.targets:
        driver.attempt("settings-host-managed", lambda: detail("Git Platforms", ("forgejo.example.invalid", "Manage"),
                       "settings-host-managed", "Use this Git platform"))

    if driver.targets and "settings-edit-collaboration" in driver.targets:
        driver.attempt("settings-edit-collaboration", lambda: detail("Collaboration", ("Notebook release review",),
                       "settings-edit-collaboration", "Coordinate the notebook release"))
    def guide(empty=False):
        navigate("Collaboration")
        _, y = driver.find_text("Model guides", x_min=255)
        driver.click_text("Notebook reviewer", x_min=255, y_min=y + 5)
        try:
            if not empty:
                driver.capture("settings-model-guide", expected="Start from the expected behavior")
                return
            center = driver.width // 2
            body = (center - 321, 170, center + 321, 515)
            driver.find_text("Written", region=body, timeout=12)
            driver.click_text("Start from the expected behavior", region=body, timeout=8)
            driver.key("ctrl+a")
            driver.key("BackSpace")
            driver.find_text("Research", region=body, timeout=8)
            driver.capture("settings-model-guide-empty", expected="None yet", region=body)
        finally:
            driver.key("Escape")

    if driver.targets and "settings-model-guide" in driver.targets:
        driver.attempt("settings-model-guide", guide)
    if driver.targets and "settings-model-guide-empty" in driver.targets:
        driver.attempt("settings-model-guide-empty", lambda: guide(True))



def capture_harness_child(driver, name, region):
    if name == "settings-harness-profile":
        driver.click_text("Field Notes account", region=region, timeout=8)
        # Login and probe diagnostics vary by platform. These two fields always
        # belong to the selected profile, independently of its auth state.
        driver.find_text("Shown as", region=region, timeout=8)
        driver.capture(name, "Accent color", region=region)
    else:
        driver.click_text("Sign in to another account", region=region, timeout=8)
        driver.capture(name, "its own", region=region)


def capture_compact_details(driver, sections=False, plugins=False):
    """Follow native phone navigation into a section or its nested settings."""
    def tap(label, *, y_min=48):
        for movement in (0, 5, 5, 5, -18, 4, 4, 4):
            if movement:
                driver.scroll(driver.width // 2, driver.height * 2 // 3, movement)
            try:
                driver.click_text(label, y_min=y_min, timeout=1.3)
                return
            except LookupError:
                continue
        raise LookupError(f"Missing compact row {label!r}")

    def menu():
        deadline = time.monotonic() + 45
        while time.monotonic() < deadline:
            lines = driver.lines()
            text = " ".join(word[0] for line in lines for word in line).casefold()
            top = " ".join(word[0] for line in lines for word in line if word[2] < 48).casefold()
            if "open settings" in text and ("actions" in text or "toggle theme" in text):
                # The original index can still be visible behind a transient command palette.
                driver.click_text("Open settings")
            elif "settings" in top and "general" in text and any(
                section in text for section in ("shared spaces", "machine group", "git platforms")
            ):
                return
            elif "no machines added" in text or "your machines" in text:
                driver.click(22, 26)
            elif "type a message" in text or "extra spaces" in text:
                driver.click(22, 26)
            elif (("search threads" in text or "add sample" in text or "draft the release" in text)
                  and "settings" not in top):
                driver.click(360, 26)
                # The cross-fade retains the old Threads header briefly. The same
                # coordinate opens Search on the new settings screen.
                try:
                    driver.find_text("General", y_min=52, timeout=6)
                except LookupError:
                    # A restored thread can replace the initial list while the gear
                    # is opening Settings. Inspect the new screen and retry the action.
                    continue
            elif "settings" in top and ("this device" in text or "git platforms" in text and "harnesses" in text):
                driver.scroll(160, 440, -18)
            elif "settings" in top or "field notes account" in text or "use default" in text or "delete confirmation" in text:
                driver.click(22, 26)
            else:
                time.sleep(.4)
        raise LookupError('Unable to return to the Settings section list: ' + text[:150])

    if plugins:
        def overview():
            menu()
            tap("Plugins")
            driver.find_text("Other Harnesses", y_min=52, timeout=8)
            driver.capture("settings-plugins", expected="Cursor plugins can only be installed")

        def harness():
            driver.click_text("Claude Code", y_min=52)
            driver.find_text("Each account keeps its plugins", y_min=52, timeout=10)
            driver.capture("settings-plugins-harness", expected="Each account keeps its plugins")
            driver.click_text("Plugins", y_min=53, y_max=147)
            driver.find_text("Other Harnesses", y_min=52, timeout=8)
            driver.find_text("Codex", y_min=52)

        driver.attempt("settings-plugins", overview)
        if driver.results.get("settings-plugins", {}).get("captured"):
            driver.attempt("settings-plugins-harness", harness)
        return

    if sections:
        # The original phone example runs without optional hosting and preview services.
        # Enter each settings section exposed by both native clients.
        for slug, label, witness in (
            ("threads", "Threads", "Delete confirmation"),
            ("control", "Control", "Available models"),
            ("collaboration", "Collaboration", "decision model"),
            ("harnesses", "Harnesses", "Codex"),
            ("git-platforms", "Git Platforms", "github.com"),
            ("usage", "Usage", "Claude Code"),
            ("plugins", "Plugins", "Claude Code"),
            ("archived", "Archived Threads", "No archived threads"),
            ("computer-use", "Computer Use", "Enable computer use"),
            ("maintenance", "Maintenance", "Performance"),
        ):
            def inspect(label=label, witness=witness, slug=slug):
                menu()
                tap(label)
                driver.capture("settings-" + slug, witness)
            driver.attempt("settings-" + slug, inspect)
        return

    def capture(section, row, name, witness):
        menu()
        tap(section)
        if name == "settings-thread-rules" and driver.kind == "fuju":
            # This page has another Field Notes row in the Projects group. Select
            # the instance under Project overrides, never the launch-project row.
            for _ in range(32):
                try:
                    _, top = driver.find_text("Project overrides", y_min=55, y_max=driver.height - 85, timeout=.5)
                    driver.click_text(row, y_min=top + 4, y_max=min(driver.height, top + 185), timeout=1)
                    break
                except LookupError:
                    driver.scroll(driver.width // 2, driver.height * 2 // 3, 1)
            else:
                raise LookupError("No Field Notes row under Project overrides")
        else:
            tap(row)
        if name == "settings-harness-detail":
            # Both clients get the same time budget for the local availability
            # probe. The account detail can remain in its genuine Checking state.
            deadline = time.monotonic() + 20
            while time.monotonic() < deadline:
                words = " ".join(word[0].casefold() for line in driver.lines() for word in line)
                if "account" in words and "checking" not in words:
                    break
                time.sleep(.4)
        driver.capture(name, expected=witness)

    driver.attempt('settings-thread-rules', lambda: capture('Threads', 'Field Notes', 'settings-thread-rules', 'Use default'))
    driver.attempt('settings-source-control-host', lambda: capture('Git Platforms', 'forgejo.example.invalid',
                   'settings-source-control-host', 'Use this Git platform'))
    driver.attempt('settings-harness-detail', lambda: capture('Harnesses', 'Codex', 'settings-harness-detail', 'Field Notes account'))

    def harness_child(name):
        menu()
        tap("Harnesses")
        tap("Codex")
        capture_harness_child(driver, name, (0, 52, driver.width, driver.height))

    for name in ("settings-harness-profile", "settings-harness-add-account"):
        if driver.targets and name in driver.targets:
            driver.attempt(name, lambda name=name: harness_child(name))
