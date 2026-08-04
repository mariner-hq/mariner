# Remote Access -- Making Mariner Reachable Outside Your Network

Mariner v1 supports two remote-access models, depending on your network
situation.  Pick the path that matches your setup.

---

## Decision tree

```
Can you open a port on your router (port forwarding)?
│
├─ YES ─→ Use a reverse proxy
│         │
│         ├─ Already using Docker + Traefik (Dokploy)?
│         │  └─ Use Traefik  →  docs/remote-access/traefik.example
│         │
│         ├─ Want automatic HTTPS (Let's Encrypt)?
│         │  └─ Use Caddy  →  docs/remote-access/Caddyfile.example
│         │
│         └─ Want manual TLS or already have certs?
│            └─ Use nginx  →  docs/remote-access/nginx.example
│
└─ NO (CGNAT, ISP blocks ports, etc.)
   │
   ├─ Using Tailscale / WireGuard already?
   │  └─ You're done -- no changes needed. The server is reachable
   │     via your VPN overlay. Just set `bind_address = "0.0.0.0"`
   │     and access it via the Tailscale/WireGuard IP.
   │
   └─ No VPN overlay?
      └─ Use Cloudflare Tunnel → docs/remote-access/cloudflare-tunnel.md
```

---

## What Mariner needs from you

Regardless of which path you choose, Mariner needs to know **which proxy to
trust** for forwarded headers.  Without this, every request looks like it
came from the proxy itself.

| Proxy type | `trusted_proxies` value | Why |
|---|---|---|
| Caddy / nginx on same machine | Usually not needed -- the connection is local | The server sees your real IP directly |
| Docker with bridge network | `["172.17.0.1"]` (Docker's default gateway) | Requests appear to come from the Docker host |
| Cloudflare Tunnel (`cloudflared`) | Docker: `["172.17.0.1"]` or the cloudflared container's IP | Same as above |
| Tailscale / WireGuard | Not needed | VPN overlay already preserves real IPs |

---

## Quick test: is my remote access working?

Start the server with `bind_address = "0.0.0.0"`, then from a machine
outside your network:

```bash
curl http://<your-public-ip>:7797/api/v1/health
```

If you get `{"status":"ok"}` back, the server is reachable.  If not,
revisit your port forwarding / tunnel setup.

---

## Next steps after remote access is working

1. Set `trusted_proxies` so your real client IP appears in logs.
2. Set `public_url` so stream URLs and API responses use the correct
   external address (e.g. `https://media.example.com`).
3. If you're not terminating TLS at a proxy, configure
   `tls_cert_path` / `tls_key_path` for the server itself (see
   `mariner.toml.example`).
