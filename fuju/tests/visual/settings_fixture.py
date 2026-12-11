"""Synthetic settings for account, managed platform, collaboration and guide drill-ins."""

import json
from pathlib import Path


def write_settings_fixture(profile: Path, scene: str, provider_cli: Path | None):
    path = profile / "settings.json"
    settings = json.loads(path.read_text())
    if scene == "settings-conditional":
        if provider_cli is None or not provider_cli.is_file():
            raise ValueError("settings-conditional needs --provider-cli pointing to an installed Codex executable")
        settings["source_control"] = {"hosts": {"forgejo.example.invalid": {
            "kind": "forgejo", "enabled": False, "account": None}}}
        settings["providers"] = {"codex": {"binary_path": str(provider_cli.resolve()), "enabled": True}}
        settings["profiles"] = {"fixture-notes-account": {
            "kind": "codex", "display_name": "Field Notes account", "enabled": True}}
    else:
        settings["providers"] = {"codex": {"custom_models": ["Notebook editor", "Notebook reviewer"]}}
        settings["collaborations"] = [{
            "id": "fixture-release-review", "name": "Notebook release review",
            "lead": {"provider": "codex", "model": "Notebook editor"},
            "lead_mandate": "Coordinate the notebook release checklist. Ask the reviewer to verify the search behavior.",
            "members": [{"id": "fixture-reviewer", "provider": "codex", "model": "Notebook reviewer",
                         "mandate": "Check the notebook search behavior and report any mismatch against the release checklist."}]}]
        settings["model_guides"] = [{"provider": "codex", "model": "Notebook reviewer",
                                     "text": "Start from the expected behavior. Use the release checklist to verify the result before reporting."}]
    path.write_text(json.dumps(settings))
