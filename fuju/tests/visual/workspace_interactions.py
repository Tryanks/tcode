"""Exercise related desktop interactions without repeatedly launching the same client and profile."""

from project_forms import capture_project_forms
from workspace_actions import capture_actions


PROJECT_FORMS = {
    "project-add", "project-add-create", "project-add-filter", "project-add-folder",
    "project-change-path", "project-change-path-invalid", "project-change-path-move",
}
WORKSPACE_ACTIONS = {
    "project-icon", "thread-rename", "thread-export", "composer-context-window",
    "composer-slash-commands", "composer-file-mentions", "composer-branches", "composer-workspace-picker", "composer-worktree-base",
}


def capture_workspace_interactions(driver, project_directory):
    original_targets = driver.targets
    requested = original_targets or (PROJECT_FORMS | WORKSPACE_ACTIONS | {"chat"})
    try:
        if "chat" in requested:
            driver.attempt("chat", lambda: driver.capture("chat", "Extra spaces are ignored", x_min=255))
        if requested & PROJECT_FORMS:
            driver.targets = requested & PROJECT_FORMS
            if "project-add-folder" in driver.targets:
                driver.targets.add("project-add-filter")
            capture_project_forms(driver, project_directory)
        for actions in ({"composer-context-window", "composer-slash-commands", "composer-file-mentions", "composer-branches"},
                        {"project-icon", "thread-rename", "thread-export"}, {"composer-workspace-picker", "composer-worktree-base"}):
            if requested & actions:
                driver.targets = requested & actions
                capture_actions(driver)
    finally:
        driver.targets = original_targets
