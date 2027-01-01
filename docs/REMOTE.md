# Running your inventory on a server

One inventory for several computers: `buhin serve` runs on a server and has the storage, and the
command line, `buhin batch` and `buhin mcp` on your computers use it. This guide sets up the
server, moves the inventory you have, and connects a computer. For the registry of shared
parts, `buhin-server`, see [OPERATOR.md](OPERATOR.md).

You need a machine that is always on, a name for it such as `buhin.example.com`, and a TLS
proxy. Everybody who has the token can read and change everything.

## 1. Start the server

Make a token and keep it in a file that only you can read. Do not put it in a command line, where
other users and the history of the shell can see it:

```sh
umask 077
printf 'BUHIN_TOKEN=%s\n' "$(openssl rand -hex 32)" > buhin.env
```

Build the image from the root of the repository and start it. It listens on the machine itself
only; the proxy is what others reach:

```sh
docker build -f crates/buhin-cli/Dockerfile -t buhin .
docker volume create buhin-data
docker run -d --name buhin --restart unless-stopped \
  --env-file buhin.env -v buhin-data:/data -p 127.0.0.1:7341:7341 \
  buhin serve --bind 0.0.0.0:7341 --public-origin https://buhin.example.com
```

`--public-origin` is the address that computers and browsers use, exactly. A request for any other
host is refused.

Without Docker, run the binary with the same `serve` arguments, `--bind 127.0.0.1:7341`, and
`BUHIN_TOKEN` in its environment.

## 2. Put TLS in front of it

`buhin serve` speaks plain HTTP. The proxy has to have a certificate, pass the `Host` header on,
accept bodies of 8 MiB or more, and not log the `Authorization` header. With Caddy, which gets the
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
    proxy_read_timeout 150s;

    location / {
        proxy_pass http://127.0.0.1:7341;
        proxy_set_header Host $host;
    }
}
```

300 MiB leaves room for an attachment that is uploaded in the web view.

## 3. Move your inventory

Skip this for a new inventory. Stop everything that uses the old one, agents included, and copy
its whole directory, `~/.buhin`, to the server, here as `buhin-copy`. Then put it in the volume
while the server is stopped:

```sh
docker stop buhin
docker run --rm --user root --entrypoint sh \
  -v buhin-data:/data -v "$PWD/buhin-copy:/from:ro" buhin \
  -c 'rm -rf /data/* && cp -R /from/. /data && chown -R buhin /data'
docker run --rm -v buhin-data:/data buhin store_check
docker start buhin
```

This replaces what is in the volume. `store_check` has to answer `"ok":true`. Keep the old
directory as a backup, but do not work with it any more: the two are not kept in step.

The copy includes the registries you configured and their tokens. `registry_*` operations run on
the server from now on, for example `docker exec buhin buhin registry_list`.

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

`--home <dir>` uses a local inventory for one call.

## 5. Back up and update

Back up with the server stopped, so that the copy is complete:

```sh
docker stop buhin
docker run --rm --user root --entrypoint tar -v buhin-data:/data:ro -v "$PWD:/backup" buhin \
  -czf /backup/buhin-backup.tar.gz -C /data .
docker start buhin
```

The archive has the tokens of your registries, so keep it private. To restore it, unpack it into an
empty directory `buhin-copy` and follow section 3.

To update, make a backup, build the image again, remove the container with `docker rm -f buhin`
and start it as in section 1. Update the server before the computers. The volume stays, and a store of an
older version is upgraded when it is opened. An older version cannot open it afterwards.

To change the token, write a new `buhin.env` and start a new container the same way.
