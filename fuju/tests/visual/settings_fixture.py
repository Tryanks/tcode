"""Synthetic settings for account, managed platform, collaboration and guide drill-ins."""

import json
from pathlib import Path


def write_settings_fixture(profile: Path, scene: str, provider_cli: Path | None):
    path = profile / "settings.json"
    settings = json.loads(path.read_text())
    if scene == "settings-acp-installed":
        settings["acp_agents"] = {"fixture-local": {
            "id": "fixture-local", "name": "Notebook helper", "version": "1.0",
            "launch": {"kind": "custom", "command": "fixture-command"}, "enabled": False}}
    elif scene == "settings-conditional":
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


def write_browser_devices(profile, grouped, with_space=False):
    """One disconnected disposable device, plus optionally the fixture host's own group."""
    import secrets
    import subprocess
    secret = secrets.token_bytes(32)
    # RFC 8410 PKCS#8 Ed25519 private key and X.509 public key. Never print the private key.
    pkcs8 = bytes.fromhex('302e020100300506032b657004220420') + secret
    spki = subprocess.run(['openssl','pkey','-inform','DER','-pubout','-outform','DER'],
                          input=pkcs8, check=True, capture_output=True).stdout
    if len(spki) != 44 or not spki.startswith(bytes.fromhex('302a300506032b6570032100')):
        raise RuntimeError('The fixture public key was not Ed25519.')
    identity = spki[-32:].hex()
    spare = {'id':secrets.token_hex(32), 'name':'Spare tablet', 'platform':'Test OS',
             'access':{'type':'full'}, 'created_unix':1704067200}
    host = {'v':6, 'host_name':'Field Notes', 'secret_key':secret.hex(), 'devices':[spare]}
    if grouped:
        entry = {'state':'member', 'counter':1, 'by':identity, 'changed_unix':1704067200}
        host['group'] = {'id':secrets.token_hex(32), 'name':'Notebook team',
                         'machines':[{'id':identity, 'name':'Field Notes', 'entry':entry}],
                         'devices':[{'id':spare['id'], 'name':spare['name'], 'platform':spare['platform'], 'entry':entry}]}
    if with_space:
        import base64
        import uuid
        # A paused, unused synthetic invitation gives both implementations the same
        # visible state without exposing even a disposable space access link.
        host['spaces'] = [{'id':str(uuid.uuid4()), 'name':'Notebook space', 'created_unix':1704067200,
            'project_ids':[], 'secret':base64.urlsafe_b64encode(secrets.token_bytes(16)).decode().rstrip('='),
            'link_enabled':False, 'link_failures':0}]
    target = profile / 'traverse.json'
    with target.open('x') as stream:
        json.dump(host, stream)
    target.chmod(0o600)
