# Remote Access

Making Mariner reachable outside your network. Pick the path that matches
your setup:

```
Can you open a port on your router (port forwarding)?
│
├─ YES ─→ Use a reverse proxy (§2)
│         ├─ Docker + Traefik (Dokploy)?   → §2.1 Traefik
│         ├─ Want automatic HTTPS?          → §2.2 Caddy
│         └─ Manual TLS or existing certs?  → §2.3 nginx
│
└─ NO (CGNAT, ISP blocks ports, etc.)
   ├─ Using Tailscale / WireGuard already?
   │  └─ You're done -- no changes needed. Set `bind_address = "0.0.0.0"`
   │     and access via the VPN overlay IP.
   └─ No VPN overlay?
      └─ Use Cloudflare Tunnel → §3
```

Or skip all of it: Mariner is designed to serve **HTTPS directly** (no proxy
at all) via `tls_cert_path` / `tls_key_path` -- see §1. (Direct TLS is not
implemented yet; the fields are reserved and setting them is currently a
startup error.)

---

## 1. What Mariner needs from you

Regardless of which path you choose, Mariner needs to know **which proxy to
trust** for forwarded headers. Without this, every request looks like it
came from the proxy itself.

| Proxy type | `trusted_proxies` value | Why |
|---|---|---|
| Caddy / nginx on same machine | Usually not needed | The server sees your real IP directly |
| Docker with bridge network | `["172.17.0.1"]` | Requests appear to come from the Docker host |
| Cloudflare Tunnel (`cloudflared`) | Docker: `["172.17.0.1"]` or the cloudflared container's IP | Same as above |
| Tailscale / WireGuard | Not needed | VPN overlay already preserves real IPs |

Relevant `[server]` config (all optional -- omitting keeps the plain-HTTP
loopback default):

| Field | Type | Default | Description |
|---|---|---|---|
| `tls_cert_path` / `tls_key_path` | `PathBuf?` | `None` | **Reserved — direct TLS is not implemented yet.** Setting either is a startup error until the rustls path ships; terminate TLS at a reverse proxy (§2) instead |
| `trusted_proxies` | `[IpAddr]` | `[]` | Proxy IPs whose `X-Forwarded-*` headers are trusted (ignored from anyone else) |
| `public_url` | `String?` | `None` | Externally-visible base URL for absolute URLs (stream URLs, OIDC redirects) |

Env vars: `MARINER_SERVER__TLS_CERT_PATH`, `MARINER_SERVER__TLS_KEY_PATH`,
`MARINER_SERVER__TRUSTED_PROXIES` (comma-separated),
`MARINER_SERVER__PUBLIC_URL`.

**Direct TLS (no proxy):** not implemented yet (tracked as a future task).
The `tls_cert_path` / `tls_key_path` fields are reserved for it and currently
fail startup if set. Until then, terminate TLS at a reverse proxy (§2) or a
tunnel (§3) — the `Secure` session cookie needs HTTPS to work outside
localhost.

---

## 2. Reverse proxy

The proxy terminates TLS; Mariner serves plain HTTP to it. Set
`bind_address = "0.0.0.0"` in `mariner.toml` (or
`MARINER_SERVER__BIND_ADDRESS=0.0.0.0`) so the proxy can reach it.

Each path below has a **complete, copy-paste config file** in
`docs/remote-access/` -- the snippets here are orientation only:

| Proxy | Full example |
|---|---|
| Traefik | [`traefik.example`](remote-access/traefik.example) |
| Caddy | [`Caddyfile.example`](remote-access/Caddyfile.example) |
| nginx | [`nginx.example`](remote-access/nginx.example) |

### 2.1 Traefik (Docker)

Ideal for Dokploy / Docker Compose setups. Traefik discovers Mariner via
labels:

```yaml
# docker-compose.yml
services:
  mariner:
    image: mariner:latest
    environment:
      MARINER_SERVER__BIND_ADDRESS: "0.0.0.0"
      MARINER_SERVER__TRUSTED_PROXIES: "172.17.0.1"
      MARINER_SERVER__PUBLIC_URL: "https://media.example.com"
    volumes:
      - /mnt/nas/media:/media:ro
      - mariner-data:/app/data
    labels:
      - "traefik.enable=true"
      - "traefik.http.routers.mariner.rule=Host(`media.example.com`)"
      - "traefik.http.routers.mariner.entrypoints=websecure"
      - "traefik.http.routers.mariner.tls.certresolver=letsencrypt"
    networks: [proxy]

networks:
  proxy:
    external: true
```

### 2.2 Caddy

Automatic Let's Encrypt -- a two-line Caddyfile is all it takes:

```
media.example.com {
    reverse_proxy 127.0.0.1:7797
}
```

Caddy fetches and renews the certificate itself, so Mariner needs no TLS
config -- just `bind_address = "0.0.0.0"` and, when Caddy runs on the
same host, `trusted_proxies` is usually unnecessary.

### 2.3 nginx

Full reverse proxy with TLS termination. Generate a certificate (e.g.
certbot), then -- for the complete server block including the HTTP→HTTPS
redirect and WebSocket headers, see
[`nginx.example`](remote-access/nginx.example). The essentials:

```nginx
server {
    listen 443 ssl;
    server_name media.example.com;

    ssl_certificate     /etc/letsencrypt/live/media.example.com/fullchain.pem;
    ssl_certificate_key /etc/letsencrypt/live/media.example.com/privkey.pem;

    client_max_body_size 0;   # media files are large; don't buffer

    location / {
        proxy_pass http://127.0.0.1:7797;
        proxy_set_header Host $host;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto $scheme;
        # Stream responses without buffering (Range requests + SSE need this)
        proxy_buffering off;
        proxy_request_buffering off;
        proxy_read_timeout 3600s;
    }
}
```

> **SSE note:** `GET /api/v1/events` streams server-sent events. Any proxy
> in front of it must not buffer the response -- Caddy and the Traefik
> config above handle this by default; for nginx set `proxy_buffering off`
> as shown.

### 2.4 Inbound limits: what the proxy owns, what Mariner owns

Mariner bounds what it must to stay memory-safe: request bodies are capped at
2 MiB (JSON/config payloads only -- media bytes always travel in responses),
and `GET /api/v1/events` admits at most 64 concurrent SSE subscribers, after
which it answers `503` with `Retry-After: 5`. Everything in front of the
application -- connection caps, header/URI size limits, slowloris timeouts,
and per-IP request rate limiting -- is the reverse proxy's job; set those in
[`traefik.example`](remote-access/traefik.example),
[`Caddyfile.example`](remote-access/Caddyfile.example), or
[`nginx.example`](remote-access/nginx.example) rather than expecting Mariner
to police them.

---

## 3. Cloudflare Tunnel (no port forwarding)

Behind CGNAT or can't open ports? `cloudflared` creates a secure tunnel
from your server to Cloudflare's edge -- no port forwarding, no dynamic
DNS, no TLS configuration on the Mariner side.

```
Internet → Cloudflare Edge (TLS) → cloudflared tunnel → Mariner (HTTP)
```

### Step 1: Install cloudflared

**Docker** (alongside Mariner in compose):

```yaml
services:
  cloudflared:
    image: cloudflare/cloudflared:latest
    command: tunnel run mariner
    environment:
      TUNNEL_TOKEN: ${CF_TUNNEL_TOKEN}   # from Step 2
    restart: unless-stopped
```

**Bare-metal (Linux):**

```bash
curl -L https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-linux-amd64 -o /usr/local/bin/cloudflared
chmod +x /usr/local/bin/cloudflared
```

### Step 2: Create the tunnel

1. Go to Cloudflare Zero Trust → Networks → Tunnels.
2. Click "Create a tunnel", name it `mariner`.
3. Copy the tunnel token (starts with `eyJ...`).

### Step 3: Configure the tunnel

Bare-metal, create `/etc/cloudflared/config.yml`:

```yaml
tunnel: <your-tunnel-id>
credentials-file: /etc/cloudflared/<tunnel-id>.json

ingress:
  - hostname: media.example.com
    service: http://127.0.0.1:7797   # ← Mariner
  - service: http_status:404
```

For Docker, point at the Mariner container name:
`service: http://mariner:7797`.

### Step 4: Point DNS at the tunnel

In Cloudflare Zero Trust → Tunnels → mariner → Public Hostnames:
- Subdomain: `media`, Domain: `example.com`
- Service: `http://127.0.0.1:7797` (or `http://mariner:7797` for Docker)

Or via CLI: `cloudflared tunnel route dns mariner media.example.com`

### Step 5: Start Mariner

**Docker Compose (full stack):**

```yaml
services:
  mariner:
    image: mariner:latest
    environment:
      MARINER_SERVER__BIND_ADDRESS: "0.0.0.0"
      MARINER_SERVER__TRUSTED_PROXIES: "172.17.0.1"   # Docker gateway
      MARINER_SERVER__PUBLIC_URL: "https://media.example.com"
      MARINER_LIBRARIES: "/media/movies;/media/tv"
    volumes:
      - /mnt/nas/media:/media:ro
      - mariner-data:/app/data
    restart: unless-stopped

  cloudflared:
    image: cloudflare/cloudflared:latest
    command: tunnel run mariner
    environment:
      TUNNEL_TOKEN: ${CF_TUNNEL_TOKEN}
    restart: unless-stopped
```

**Bare-metal:**

```bash
# mariner.toml
[server]
bind_address = "127.0.0.1"
port = 7797
trusted_proxies = ["127.0.0.1"]
public_url = "https://media.example.com"
```

```bash
./mariner &
cloudflared tunnel run mariner &
```

---

## Quick test: is remote access working?

Start the server with `bind_address = "0.0.0.0"`, then from a machine
outside your network:

```bash
curl https://media.example.com/api/v1/health
# → {"status":"ok"}
```

If you get `{"status":"ok"}` back, the server is reachable. If not,
revisit your port forwarding / tunnel setup.

## Troubleshooting

**"502 Bad Gateway" from Cloudflare:** the tunnel can't reach Mariner.
Check: is Mariner running on the right port (`ss -tlnp | grep 7797`)? Is
`bind_address` set to `0.0.0.0` (Docker containers can't reach the host's
`127.0.0.1`)? In Docker, use the service name (`mariner:7797`), not
`127.0.0.1`.

**All client IPs show as `172.17.0.1`:** set
`trusted_proxies = ["172.17.0.1"]` in Mariner's config. Without this,
Mariner ignores the `X-Forwarded-For` header.

**"too many redirects":** Cloudflare SSL/TLS mode must be **Full** or
**Full (Strict)** -- not "Flexible". In the Cloudflare dashboard: SSL/TLS
→ Overview → set to Full.

**SSE stream stalls or buffers:** the proxy must not buffer
`text/event-stream` responses (see the nginx note in §2.3).
