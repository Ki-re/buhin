# Running your inventory on a server

One inventory for several computers: `buhin serve` runs on a server and has the storage, and the
command line, `buhin batch` and `buhin mcp` on your computers use it. This guide sets up the
server, moves the inventory you have, and connects a computer. For the registry of shared
parts, `buhin-server`, see [OPERATOR.md](OPERATOR.md).

You need a machine that is always on, a name for it such as `buhin.example.com`, and a TLS
proxy. Everybody who has the token can read and change everything.

## 1. Start the server

Build the image from the root of the repository:

```sh
docker build -f crates/buhin-cli/Dockerfile -t buhin .
```

Run everything else in this guide from a directory outside the repository that only you can read,
because the token, the copy of your inventory and the backups go there. Make the token in a file, not
in a command line, where other users and the history of the shell can see it:

```sh
mkdir -m 700 ~/buhin-server && cd ~/buhin-server
(umask 077; printf 'BUHIN_TOKEN=%s\n' "$(openssl rand -hex 32)" > buhin.env)
```

Start the server. It is published on the machine itself only; the proxy is what others reach:

```sh
docker volume create buhin-data
docker run -d --name buhin --restart unless-stopped \
  --env-file buhin.env -v buhin-data:/data -p 127.0.0.1:7341:7341 \
  buhin serve --bind 0.0.0.0:7341 --public-origin https://buhin.example.com
```

`--public-origin` is the address that computers and browsers use, exactly. A request for any other
host is refused.

Without Docker, run the binary with the same `serve` arguments and `BUHIN_TOKEN` in its environment.
`--public-origin` is refused together with `--bind 127.0.0.1:7341`, so the port is open to the
network: close it to everybody but the proxy with a firewall.

## 2. Put TLS in front of it

`buhin serve` speaks plain HTTP. The proxy has to have a certificate, pass the `Host` header on,
accept bodies of 300 MiB, and not log the `Authorization` header. With Caddy, which gets the
certificate by itself, this is the whole configuration:

```caddyfile
buhin.example.com {
    reverse_proxy 127.0.0.1:7341
}
```

nginx needs more lines, because it passes another `Host` on and accepts only 1 MiB:

```nginx
server {
    listen 443 ssl;
    server_name buhin.example.com;
    # ssl_certificate / ssl_certificate_key ...

    client_max_body_size 300m;
    proxy_read_timeout 600s;

    location / {
        proxy_pass http://127.0.0.1:7341;
        proxy_set_header Host $host;
    }
}
```

300 MiB leaves room for a file of 256 MiB, the largest. The server can need minutes for a large
package before it answers.

## 3. Move your inventory

Skip this for a new inventory. **It replaces everything that is on the server.** Stop everything that
uses the old inventory, agents included, and run `buhin store_info` there to note its counts. Copy
its whole directory, `~/.buhin`, to the server as `~/buhin-server/buhin-copy`, so that
`buhin-copy/buhin.db` exists. Then put it in the volume while the server is stopped:

```sh
docker stop -t 30 buhin &&
docker run --rm --user root --entrypoint sh \
  -v buhin-data:/data --mount "type=bind,source=$PWD/buhin-copy,target=/from,readonly" buhin \
  -c 'test -f /from/buhin.db && find /data -mindepth 1 -delete && cp -R /from/. /data && chown -R buhin /data' &&
docker run --rm -v buhin-data:/data buhin store_check &&
docker run --rm -v buhin-data:/data buhin store_info &&
docker start buhin
```

If `buhin-copy/buhin.db` does not exist, this stops before it deletes anything; `docker start buhin`
starts the server as it was. Otherwise `store_check` has to answer `"ok":true`, and the counts have to
be those you noted. Then delete `buhin-copy` on the server. Keep the old directory as a backup, but do
not work with it any more: the two are not kept in step.

The copy includes the registries you configured and their tokens. `registry_*` operations run on
the server from now on, for example `docker exec buhin buhin registry_list`. There, `127.0.0.1`
is the container: a registry on the same machine needs an address that the container can reach.

## 4. Connect a computer

Set two variables, for your user or in the configuration of the MCP client:

| Variable | Value |
|---|---|
| `BUHIN_URL` | `https://buhin.example.com` |
| `BUHIN_TOKEN` | The token from `buhin.env` |

`buhin store_info` then shows the counts of the server and `/data` as its home. If it fails:

| Error | What to check |
|---|---|
| `unauthorized` | The token is not that of the server |
| `unavailable` | The address, the certificate, and whether the server runs |
| `invalid_input` for the field `host` | `--public-origin` is not the address in `BUHIN_URL`, or the proxy does not pass `Host` on |
| `unknown_op` | The operation is a `registry_*` operation, see section 3 |

`--home <dir>` uses a local inventory for one call.

Paths are those of the computer you work on. `attachment_add`, `package_inspect` and
`package_import` send the file to the server, at most 256 MiB; `attachment_export` and
`package_export` write the file they receive. If an export fails, there is no file, and you can
repeat it.

The path is not sent, but the server learns the name of the file and a hash of the path. The hash has
no salt, so somebody who can read it there can confirm a path that they guess. As with a local
inventory, a call that repeats an idempotency key with the same path returns the first answer, even
if the file has changed: use a new key for a changed file.

## 5. Back up and update

Back up with the server stopped, so that the copy is complete. Note the counts of `buhin store_info`
with it, to compare them after a restore:

```sh
docker stop -t 30 buhin
(umask 077; docker run --rm --user root --entrypoint tar -v buhin-data:/data:ro buhin \
  -czf - -C /data . > "buhin-$(date +%Y%m%d-%H%M%S).tar.gz")
docker start buhin
```

The archive has the tokens of your registries, so keep it private. To restore it, unpack it as
`buhin-copy`, in place of any earlier one, and run the commands of section 3:

```sh
rm -rf buhin-copy && mkdir -m 700 buhin-copy && tar -xzf buhin-<time>.tar.gz -C buhin-copy
```

To update, make a backup, keep the old image with `docker tag buhin buhin:previous`, and build the new
one. Then run `docker stop -t 30 buhin && docker rm buhin` and start the server as in section 1, without
creating the volume again. Update the server before the computers.

A store of an older version is upgraded when it is opened, and the older version cannot open it
afterwards. To go back, put the old image in place first, because the commands of section 3 open the
store with the image `buhin`:

```sh
docker stop -t 30 buhin && docker rm buhin && docker tag buhin:previous buhin
```

Then run the `docker run` command of section 1 with `docker create` in place of `docker run -d`, and
restore the backup as above. What was written since the backup is lost.

To change the token, write a new `buhin.env` and start a new container the same way.
