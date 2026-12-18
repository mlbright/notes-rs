# Caddy configuration

Caddy runs on the production machine, terminates TLS, and proxies to the app on
loopback. Add to its Caddyfile, replacing the domain:

```caddyfile
notes.example.com {
    reverse_proxy http://127.0.0.1:3002
}
```

Notes:

- `reverse_proxy` sends `X-Forwarded-Proto` and preserves the original `Host`
  header by default. Both are required: the app checks `Host` against
  `APP_HOST` from `.env`, and redirects plain HTTP to HTTPS.
- The app caches and compresses its responses itself, so neither `file_server`
  nor `encode` is needed here.
- The app refuses attachments over 25 MB and request bodies over 256 MiB.
- Health check endpoint: `http://127.0.0.1:3002/up`.
