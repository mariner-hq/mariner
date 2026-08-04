# Cloudflare Tunnel -- Remote Access Without Port Forwarding

If you're behind CGNAT or can't open ports on your router, Cloudflare
Tunnel (via `cloudflared`) is the simplest way to expose Mariner to the
internet.  It creates a secure tunnel from your server to Cloudflare's
edge -- no port forwarding, no dynamic DNS, no TLS configuration on the
Mariner side.

This is the setup you'd use with Dokploy, Docker Compose, or a bare-metal
install.

---

## Overview

```
Internet → Cloudflare Edge (TLS) → cloudflared tunnel → Mariner (HTTP)
```

Cloudflare terminates TLS at the edge.  The tunnel between `cloudflared`
and Mariner is encrypted, so plain HTTP inside your network is fine.

---

## Step 1: Install cloudflared

Choose your platform:

**Docker:**
```yaml
# docker-compose.yml (alongside Mariner)
services:
  cloudflared:
    image: cloudflare/cloudflared:latest
    command: tunnel run mariner
    environment:
      TUNNEL_TOKEN: ${CF_TUNNEL_TOKEN}   # See Step 2
    restart: unless-stopped
```

**Bare-metal (Linux):**
```bash
curl -L https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-linux-amd64 -o /usr/local/bin/cloudflared
chmod +x /usr/local/bin/cloudflared
```

---

## Step 2: Create the tunnel

1. Go to Cloudflare Zero Trust → Networks → Tunnels.
2. Click "Create a tunnel", name it `mariner`.
3. Copy the tunnel token (starts with `eyJ...`).

---

## Step 3: Configure the tunnel

Create `/etc/cloudflared/config.yml` (bare-metal) or use the Docker
approach above:

```yaml
tunnel: <your-tunnel-id>
credentials-file: /etc/cloudflared/<tunnel-id>.json

ingress:
  - hostname: media.example.com
    service: http://127.0.0.1:7797   # ← Mariner
  - service: http_status:404
```

For Docker, use the Mariner container name:
```yaml
    service: http://mariner:7797
```

---

## Step 4: Point DNS at the tunnel

In Cloudflare Zero Trust → Tunnels → mariner → Public Hostnames:
- Subdomain: `media`
- Domain: `example.com`
- Service: `http://127.0.0.1:7797` (or `http://mariner:7797` for Docker)

Or via CLI:
```bash
cloudflared tunnel route dns mariner media.example.com
```

---

## Step 5: Start Mariner

### Docker Compose (full stack)

```yaml
# docker-compose.yml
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
      - ./data:/data
    restart: unless-stopped

  cloudflared:
    image: cloudflare/cloudflared:latest
    command: tunnel run mariner
    environment:
      TUNNEL_TOKEN: ${CF_TUNNEL_TOKEN}
    restart: unless-stopped
```

### Bare-metal

```bash
# mariner.toml
[server]
bind_address = "127.0.0.1"
port = 7797
trusted_proxies = ["127.0.0.1"]
public_url = "https://media.example.com"
```

Then start both:
```bash
./mariner &
cloudflared tunnel run mariner &
```

---

## Step 6: Test

```bash
curl https://media.example.com/api/v1/health
# → {"status":"ok"}
```

---

## Troubleshooting

**"502 Bad Gateway" from Cloudflare:**
The tunnel can't reach Mariner.  Check:
- Is Mariner running on the right port?  `ss -tlnp | grep 7797`
- Is `bind_address` set to `0.0.0.0`?  (Docker containers can't reach
  `127.0.0.1` of the host)
- In Docker, use the service name (`mariner:7797`), not `127.0.0.1`.

**All client IPs show as `172.17.0.1`:**
Set `trusted_proxies = ["172.17.0.1"]` in Mariner's config.  Without this,
Mariner ignores the `X-Forwarded-For` header from cloudflared.

**"too many redirects":**
Cloudflare SSL/TLS mode must be **Full** or **Full (Strict)** -- not
"Flexible".  In Cloudflare dashboard: SSL/TLS → Overview → set to Full.
