# Run Tcode on a NAS or Linux server

The image runs the same Tcode executable as the desktop. Its `serve` command hosts agents, terminals and files without creating a window. The default Compose service publishes only the iroh UDP port. The optional HTTPS service uses the same process, profile and project mount. One profile belongs to one trusted operator. A browser granted write access can run processes as that operator.

## Start a machine

Build this checkout to test a change before a release. After release you can use the existing GHCR package name and pin `TCODE_VERSION` to the version you installed.

```console
docker build -t tcode-local:latest .
```

Put the following settings in a private `.env` beside [docker-compose.yml](../docker-compose.yml). Substitute the numeric owner and group of the project directory. A blank `TCODE_AGENTS=` skips all agent installs.

```ini
TCODE_IMAGE=tcode-local
TCODE_VERSION=latest
TCODE_PROJECTS=/srv/projects
TCODE_NAME=Studio
PUID=1000
PGID=1000
TZ=UTC
TCODE_AGENTS=claude,codex,pi,opencode,cursor,grok,antigravity
```

```console
docker compose up -d
docker compose ps
docker compose exec tcode /opt/tcode/Tcode --container status
docker compose exec tcode /opt/tcode/Tcode --container pair
```

The last command prints a single-use invitation in your terminal. Keep it private. Scan it or paste it in Machines on a native client. Issue another invitation in Settings → Remote when needed. The health check asks the current host for a pong. Pairing data stays out of container logs.

The image uses the official Traverse service by default. Add `--traverse off` to the service command for direct connections or `--traverse https://relay.example.org` to use [your own instance](../src/Traverse/README.md). Repeat the option for multiple servers. If multicast discovery does not cross the bridge, enter the server's LAN IP on the client. Linux host networking also supports multicast discovery. Remove the port mappings when using `network_mode: host`.

## Add browser access

Use a certificate whose subject alternative name matches the address people will visit. Give the configured application UID read access to the certificate, PEM private key and a file containing a long unique password. Keep the key and password outside the checkout and project mounts. Compose bind mounts local secrets with their existing file permissions.

```ini
TCODE_BROWSER_NAME=studio.example.org
TCODE_BROWSER_CERT=/srv/tcode-secrets/fullchain.pem
TCODE_BROWSER_KEY=/srv/tcode-secrets/key.pem
TCODE_PASSWORD_FILE=/srv/tcode-secrets/password
```

```console
docker compose -f docker-compose.yml -f docker-compose.web.yml up -d
```

Open `https://studio.example.org:47420/`. The client signs in over HTTPS and uses a same-origin secure WebSocket. The old plaintext endpoint is closed. A bookmarked URL cannot sign in. Revoke browsers under Settings → Web access. A supplied password file is read at each launch, so update it if you change the password. Existing deployments may also pass `TCODE_PASSWORD` directly in the environment. Set only one password source. To rotate and revoke all browser grants, stop the running host and run the following with the same Compose project and secret mounts.

```console
docker compose -f docker-compose.yml -f docker-compose.web.yml stop tcode
docker compose -f docker-compose.yml -f docker-compose.web.yml run --rm tcode set-password --revoke-tokens
docker compose -f docker-compose.yml -f docker-compose.web.yml up -d
```

## Keep the profile across upgrades

Stop the host and back up the entire `tcode-data` volume, including hidden files and attachments. Keep the same Compose project name or explicitly point `tcode-data` at the old volume. An empty volume creates a different machine. Never start two hosts against the same volume. Avoid `down -v` unless you intend to erase the stored profile.

| Mount | Contents |
| --- | --- |
| `/data/tcode` | Machine key, grants, devices, previous state and the new `managed/profile.sqlite3` |
| `/data/home` | Agent accounts, configuration, global tools and shell history |
| `/data/agents` | Per-architecture npm installations, selected executable links and shared npm cache |
| `/data/bin` | Additional programs you supply for the operator |
| `/projects` | Projects owned by the host user. Keep their existing paths for restored threads. |

The initial import leaves the earlier project database intact. Subsequent starts read the managed database. Restore the stopped-volume backup to roll back, since an earlier binary cannot see new changes there. If you use a custom command in an existing installation, remove the old binary name and pass the arguments after `serve` to the new entrypoint. For external browser listeners, add the TLS configuration above before opening a TCP port.

The entrypoint prepares the data directories, applies `PUID` and `PGID`, then drops privileges before installing any CLI. The project mount keeps its original ownership. For a rootless image invocation, prepare writable directories and supply `--user` yourself. Do not mount the Docker socket on a shared machine. Access to a host daemon can confer control over the host. If a dedicated operator needs a sibling container, install a Docker CLI in a derived image, mount the socket explicitly and pass its group ID as `DOCKER_GID`.

## Manage CLI installations

A direct image launch without `TCODE_AGENTS` selects all seven. Compose preserves the previous six-agent default. The first launch downloads the selected packages. A failed CLI install leaves the machine accessible and retries at next start. Deselecting an npm package removes that global installation. Native installers keep their data in the home directory and the entrypoint removes only its managed links. Tcode's terminal and CLI updater use the same persistent npm prefix.

| Selection | Source | Sign-in |
| --- | --- | --- |
| `claude` | `@anthropic-ai/claude-code` | `claude auth login` |
| `codex` | `@openai/codex` | `codex login` |
| `pi` | `@earendil-works/pi-coding-agent` | Open pi and choose the provider |
| `opencode` | `@opencode/cli` | `opencode auth login` |
| `cursor` | Official Cursor Linux installer | `cursor-agent login` |
| `grok` | `@xai-official/grok` | `grok login` |
| `antigravity` | Official Antigravity Linux installer | `agy acp --login` |

Use a Tcode terminal pane to sign in or configure credentials in the provider's own settings. The shell in the image is Bash. For a direct console, use `docker compose exec --user 1000:1000 tcode bash -l` with your own IDs. Install other ACP agents from the normal harness settings.

## NAS platforms

- On Synology, create a Container Manager project from the Compose files. Use the owner of the shared folder for `PUID` and `PGID`. Set `TCODE_PROJECTS` to its absolute path.
- On Unraid, save [the template](../deploy/unraid.xml) as `/boot/config/plugins/dockerMan/templates-user/my-tcode.xml`, choose **Add Container → tcode**, then check the project and appdata paths. Run `/opt/tcode/Tcode --container pair` from the container console. Use the Compose overlay above for HTTPS.
- On TrueNAS SCALE, use **Install via YAML**, substitute the environment values explicitly and bind the project and data datasets to their container paths. Allow the UDP port for native clients. Expose the TCP port only when HTTPS is configured.
