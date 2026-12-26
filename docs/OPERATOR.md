# Operating a Buhin Registry Server

This guide explains how to run, secure, back up, restore, and upgrade `buhin-server`.
For the full HTTP API, limits, and security model, see [SERVER.md](SERVER.md).

## 1. Quick start

Build the server binary from the workspace root:

```sh
cargo build --release --locked -p buhin-server
```

Create a publisher account and a token, then start the server on loopback:

```sh
export BUHIN_SERVER_HOME=/var/lib/buhin-server
buhin-server account add alice
buhin-server token add alice --scope publish
buhin-server serve --bind 127.0.0.1:8780
```

`token add` prints the token once on stdout (`buhin_<id>_<secret>`). Store it safely; no
command ever prints it again.

### Running in Docker

Build and run the two-stage container image from the repository root:

```sh
docker build -f crates/buhin-server/Dockerfile -t buhin-server .
docker volume create buhin-server-data
docker run -d --name buhin-server \
  -p 127.0.0.1:8780:8780 \
  -v buhin-server-data:/data \
  buhin-server
```

Manage accounts and tokens through `docker exec`:

```sh
docker exec buhin-server buhin-server account add alice
docker exec buhin-server buhin-server token add alice --scope publish
```

## 2. Reverse proxy and TLS

`buhin-server` speaks plain HTTP/1.1 and has no TLS settings. Always place a TLS-terminating
reverse proxy in front of it when reachable outside loopback.

Requirements for the reverse proxy:

1. Forward the `Authorization` header unchanged.
2. Allow request bodies at least as large as `--max-package-mib` (default 128 MiB).
3. Allow at least **10 minutes** for an upload and its response (many proxies time out after
   60 s of silence while the server validates and hashes a large package).
4. Limit idle and slow connections.
5. Never log the `Authorization` header.
6. Pass `--trust-proxy` to `buhin-server serve` so per-address rate limits and request logs
   use the client address from `X-Forwarded-For` instead of sharing one bucket for the proxy.
   **Only** enable `--trust-proxy` when nothing except the proxy can reach the server port.

### Caddy example

```caddyfile
parts.example.com {
    request_body {
        max_size 130MB
    }
    reverse_proxy 127.0.0.1:8780 {
        transport http {
            read_timeout 10m
            write_timeout 10m
        }
    }
}
```

Run the server with `--trust-proxy`:

```sh
buhin-server serve --bind 127.0.0.1:8780 --trust-proxy
```

### nginx example

```nginx
server {
    listen 443 ssl http2;
    server_name parts.example.com;

    # ssl_certificate / ssl_certificate_key ...

    client_max_body_size 130m;
    proxy_read_timeout 600s;
    proxy_send_timeout 600s;
    proxy_request_buffering off;

    location / {
        proxy_pass http://127.0.0.1:8780;
        proxy_http_version 1.1;
        proxy_set_header Host $host;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_pass_header Authorization;
    }
}
```

## 3. Accounts, tokens, and packages

All management commands work while the server is running and take effect on the next request:

```sh
buhin-server account add <name>
buhin-server account list
buhin-server account remove <name>

buhin-server token add <account> --scope read
buhin-server token add <account> --scope publish
buhin-server token list [<account>]
buhin-server token revoke <token-id>

buhin-server package list [<account>]
buhin-server package remove <digest>
```

- Use `--scope read` for users or agents that only search and pull parts.
- `account remove` revokes every token of the account and withdraws all of its packages.
  Account names are never reused.
- A publisher can also withdraw their own package over HTTP without operator intervention:

```sh
curl -X DELETE -H @token-header.txt https://parts.example.com/api/v1/packages/<digest>
```

where `token-header.txt` contains a single `Authorization: Bearer <token>` line (mode `0600`).

## 4. Access control and `--anonymous-read`

By default, every route except `GET /api/v1/server` requires a valid bearer token.

Passing `--anonymous-read` (`BUHIN_SERVER_ANONYMOUS_READ=true`) allows unauthenticated search
and package downloads. **Only enable `--anonymous-read` for content that is safe to be public**
to anyone who can reach the server, including pages loaded in browsers on the same network via
DNS rebinding.

## 5. Tuning settings

Every `serve` flag can also be passed as an environment variable `BUHIN_SERVER_<NAME>` (a CLI
flag overrides the environment variable). Key defaults:

| Setting | Default | Notes |
|---|---|---|
| `--bind` | `127.0.0.1:8780` | Non-loopback prints a plain-HTTP warning |
| `--max-package-mib` | `128` | Max `.buhin` upload size (1–1024 MiB) |
| `--max-manifest-mib` | `2` | Max unpacked `manifest.json` size (1–4 MiB) |
| `--max-package-parts` | `2000` | Max parts per package (1–10000) |
| `--max-account-packages` | `1000` | Max visible packages per account |
| `--max-account-mib` | `5120` | Max visible files + unpacked manifests per account |
| `--max-uploads` / `--max-searches` | `4` / `4` | Concurrent permits (1–64); excess gets 503 |
| `--search-seconds` | `5` | SQLite deadline per search (1–20 s) |
| `--rate-per-token` / `--rate-per-address` | `120` / `300` | Requests per minute |
| `--max-page-size` | `100` | Upper bound on `limit` (20–100) |

Plan disk capacity for stored package files plus roughly 8 bytes of database space per byte of
unpacked manifest. Logs are written one line per request to stderr without tokens, headers,
query strings, or package text.

## 6. Backups and restore

### Stopped backup (recommended)

1. Stop `buhin-server`.
2. Copy the entire data directory (`buhin-server.db` and `packages/`; `tmp/` is not needed).
3. Start `buhin-server`.

### Online backup (while running)

Never copy `buhin-server.db` with `cp` or `rsync` while the server is running: uncommitted WAL
pages live in `buhin-server.db-wal` and a raw copy can be damaged.

1. Snapshot the database with SQLite first:

   ```sh
   sqlite3 /var/lib/buhin-server/buhin-server.db ".backup '/backup/buhin-server.db'"
   ```

2. Then copy `packages/` into `/backup/packages/`.

The order matters: files are only added or deleted after withdrawal, so the copy contains every
file referenced by the snapshot except packages withdrawn between step 1 and step 2. On restore,
startup logs any missing files; withdraw those digests with `buhin-server package remove`.

### Restore

1. Place the backed-up `buhin-server.db` (with that exact name) and `packages/` into the target
   data directory. Do **not** leave a `-wal` or `-shm` file from another database next to it.
2. Start `buhin-server`. If `packages/` is non-empty and `buhin-server.db` is missing or empty,
   the server refuses to start (`store`/`corrupt`) and deletes nothing.
3. Re-withdraw any packages withdrawn after the backup and re-revoke any tokens revoked after
   the backup.

## 7. Upgrades

1. Stop `buhin-server`.
2. Replace the binary (or update the container image).
3. Start `buhin-server`; schema migrations run automatically on startup.

An older binary refuses to open a database migrated by a newer version (`store`/`too_new`).

## 8. Client configuration notes

Clients configure registries with `buhin registry_set --json -` (so tokens stay out of shell
history and agent transcripts) or via `BUHIN_REGISTRY_URL` and `BUHIN_REGISTRY_TOKEN`.

- Tokens are stored in `registries.json` inside `BUHIN_HOME` (never in `buhin.db`).
- On Unix, `registries.json` is written with mode `0600`.
- On Windows, `registries.json` inherits the directory ACL of `BUHIN_HOME`: **do not place
  `BUHIN_HOME` in a shared folder when it holds registry tokens.**
