---
title: Installation
slug: installation
---
# Installation

## Requirements

- A server running **Debian 12** or newer, or **Ubuntu 22.04** or newer, 64-bit (x86_64)
- root access
- a **domain** or subdomain (e.g. `panel.example.com`) with an A record pointing to the server
- ports **80** and **443** open (for the SSL certificate and the panel)

The panel alone needs 1 CPU core and 1 GB RAM. Node requirements depend on your games.

## Install the panel

Run as root:

```bash
curl -fsSL https://github.com/nexorahost/nexoragamepanel/releases/latest/download/install.sh | bash
```

The installer sets up PostgreSQL, the panel, the Caddy web server and the update service. At the end it shows an address and a **setup code**. In your browser:

1. Enter the setup code
2. Enter your domain – the panel checks that it points to the server
3. Create the administrator (two-factor sign-in is required right after)

The panel then obtains a Let's Encrypt certificate automatically and is available at `https://your-domain`.

Lost the code? Run `nexoforge-setup-code` as root.

## Setup without a browser

Pass domain and email directly. The admin password is printed at the end:

```bash
curl -fsSL https://github.com/nexorahost/nexoragamepanel/releases/latest/download/install.sh | bash -s -- panel --domain panel.example.com --email admin@example.com
```

Add `--node` to also set up and connect a node on the same server.

## Where things live

| Path | Contents |
|---|---|
| `/etc/nexoforge/panel.env` | panel settings (database, app key) |
| `/var/lib/nexoforge-panel` | panel state, database backups |
| `/usr/local/lib/nexoforge` | installed panel and node versions |
| `/etc/caddy/nexoforge.caddy` | web server config (managed by the panel) |

Services: `nexoforge-panel`, `nexoforge-node`, `caddy`. Logs: `journalctl -u nexoforge-panel`.
