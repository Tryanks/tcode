# Operating Tcode Traverse

Traverse helps a paired device find a Tcode host and exchange encrypted iroh traffic when the devices cannot connect directly. Run it separately from the Tcode application when you want to operate your own relay. The application serves its browser interface itself.

Keep the published directory together. The service starts the bundled official iroh relay for WebSocket transport, QUIC address discovery and ACME. The worker's HTTP and metrics ports bind to loopback. The public listeners, manifests, signed packet storage and access limits belong to the C# service.

## Start an instance

For a new installation, generate a TOML file and edit the public hostname, contact, region and data directory before starting the service. The account running the process needs write access to that directory.

```sh
tcode-traverse --print-default-config > traverse.toml
tcode-traverse --config traverse.toml
```

For a local check from a source checkout, run the following commands in separate terminals.

```sh
dotnet run --project src/Traverse -- --dev
curl -fsS http://127.0.0.1:8080/healthz
curl -fsS http://127.0.0.1:8080/relays.json
```

Development mode uses `./tcode-traverse-dev`. Override the folder or listener with `--data-dir DIR` and `--http-bind IP:PORT`. The development manifest advertises HTTP addresses. Tcode requires HTTPS for the relay and lookup addresses in a manifest.

## Select public listeners and certificates

| Default | Purpose |
| --- | --- |
| TCP 443 | HTTPS, the `/relay` WebSocket and ACME TLS-ALPN-01 |
| TCP 80 | Manifest, signed records, health and captive-portal probes. Also serves the WebSocket in TLS-off mode. |
| UDP 7842 | QUIC address discovery with TLS enabled |
| TCP 9090 on loopback | OpenMetrics, enabled by the template's `metrics.bind` setting |

The template selects `tls.mode = "letsencrypt"`. Point DNS at the instance and allow ACME validation to reach TCP 443. Certificates and the ACME account stay in `<data_dir>/acme`. Set `tls.acme_directory` to use a different issuer. Keep the data directory private.

For an existing certificate, set `tls.mode` to `"manual"` and supply the PEM chain and key in `tls.cert` and `tls.key`. Use `"reloading"` for files renewed externally. The service checks them daily and keeps the last good certificate if a reload fails. For a TLS pass-through proxy, set `tls.public_port` to the port seen by clients.

For a reverse proxy that terminates HTTPS, set `tls.mode = "off"`, leave `hostname` set to the public DNS name and bind `http.bind` to the private upstream address. Forward WebSocket upgrades and allow long-lived connections on `/relay`. The manifest advertises HTTPS on port 443 with QUIC discovery disabled. For direct TLS with an unreachable UDP port, set `relay.quic_addr_discovery = false` so the manifest publishes a zero discovery port.

## Connect a host

Add the base URL under **Settings → Remote → Traverse** in Tcode. Disable the official source if the host should publish only to your own service. With the application CLI, supply one `--traverse` per source.

```sh
Tcode serve --traverse https://traverse.example.org
Tcode serve --traverse official --traverse https://traverse.example.org
```

The host includes its sources in new pairing invitations. Check `/relays.json` to verify the public addresses, region and any `[[peers]]` entries. Its revision comes from the configuration file's modification time. Restart the service after editing the configuration.

## Run with Docker

Build from the repository root with `docker build -f src/Traverse/Dockerfile -t tcode-traverse:local .`. Run `docker run --rm tcode-traverse:local --print-default-config > src/Traverse/traverse.toml`, edit the hostname and contact, then run `TRAVERSE_IMAGE=tcode-traverse TRAVERSE_VERSION=local docker compose -f src/Traverse/docker-compose.yml up -d`. The image runs as UID and GID 65534. Allow that account to read the config and write its data directory. For an existing volume, stop the old service and make a backup before changing ownership. Keep the volume name and the same absolute data paths when moving Compose files.

## Protect service capacity

| Setting | Default | Scope |
| --- | --- | --- |
| `pkarr.put_per_second` and `pkarr.put_burst` | 4 and 8 | Signed packet writes per client IP |
| `pkarr.get_per_second` and `pkarr.get_burst` | 20 and 40 | Reads per client IP |
| `pkarr.eviction` | 7d | Time since last accepted update |
| `relay.rx_bytes_per_second` and `relay.rx_max_burst_bytes` | 2,000,000 and 4,000,000 | Bytes received from each relay client |
| `lock.far_connection_quota` | 64 | Concurrent distant clients when the region lock is enabled |

Only enable `http.trust_forwarded_for` behind a proxy that overwrites `X-Forwarded-For`. The region lock has a separate `lock.trust_proxy_headers` switch. It requires the proxy to overwrite both `X-Forwarded-For` and `X-TCP-RTT`, with RTT measured in microseconds. With trusted headers, a client qualifies as nearby if its address matches `lock.allow_cidrs` or the RTT is at most `lock.home_rtt_max_ms`. Otherwise every connection counts toward the far quota.

Keep the metrics listener private. It serves `/metrics` and `/` with relay traffic, active QUIC discovery counters labelled `component="qad"`, accepted WebSocket connections and packet lookup, rejection, limit and eviction counters. Omit `metrics.bind` to disable it.

## Preserve an existing packet store

Stop the old instance and back up the data directory before switching executables. Reuse its TOML and data directory. On first start the service reads the committed `records` table from `pkarr.redb`, verifies the page checksums and unexpired signatures, and commits them to `pkarr.db` in one transaction. It leaves the old file intact. If verification fails, recover the original file and restart to retry. After a successful migration, the service does not import that file again.

Use a stopped-service backup or a SQLite backup that includes committed WAL data. Reverting to the previous binary reads its earlier packet store. Hosts refresh their addresses as they reconnect.

The packet API accepts `GET`, `PUT` and `OPTIONS` on `/pkarr/<z32-endpoint-id>` and `/<z32-endpoint-id>`. The payload limit is 1,072 bytes. A successful write returns 204. Invalid signatures return 400, duplicate or stale packets 409, oversized packets 413 and throttled requests 429. A missing record returns 404.
