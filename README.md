<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="branding/logo/NexoraGamePanel-Logo-B-dark.png">
    <img src="branding/logo/NexoraGamePanel-Logo-B-light.png" alt="NexoraGamePanel" width="420">
  </picture>
</p>

<p align="center">
  <b>The free game server panel for hosting companies and communities.</b><br>
  Rust + React · no Docker · 70+ games included · switch from Pterodactyl in an hour
</p>

<p align="center">
  <a href="https://demo.nexoragamepanel.com"><b>Live demo</b></a> ·
  <a href="https://nexoragamepanel.com">Website</a> ·
  <a href="https://nexoragamepanel.com/docs/en/index.html">Docs</a> ·
  <a href="https://nexoragamepanel.com/docs/en/pterodactyl.html">Switch from Pterodactyl</a> ·
  <a href="README.de.md">Deutsch</a>
</p>

<p align="center">
  <a href="https://github.com/nexorahost/nexoragamepanel/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/nexorahost/nexoragamepanel?label=release"></a>
  <a href="LICENSE"><img alt="Licence AGPL-3.0" src="https://img.shields.io/badge/licence-AGPL--3.0-blue"></a>
  <a href="https://github.com/nexorahost/nexoragamepanel/stargazers"><img alt="GitHub stars" src="https://img.shields.io/github/stars/nexorahost/nexoragamepanel?style=flat"></a>
</p>

<p align="center">
  <img src="site/img/kunde_server.webp" alt="Server page with live console and stats" width="900">
</p>

NexoraGamePanel is a complete game server panel: web interface and API in Rust and React, with its own node daemon. Game servers run directly with `crun` and cgroups v2 – no Docker, less overhead, more servers per machine. One command installs everything, including PostgreSQL and SSL.

Built by [NexoraHost](https://nexorahost.com) and used there in production with real customers. Licence: [AGPL-3.0](LICENSE) – use, modify and share it freely. If you run a modified version for others (e.g. as a hosting company), you must publish its source code under the AGPL as well.

## Why NexoraGamePanel?

- **No Docker.** Lean containers with `crun`, each customer in their own network and namespace.
- **70+ games ready to go** – Minecraft, ARK, Rust, Palworld, Valheim, DayZ and many more. Pterodactyl/Pelican eggs can be imported.
- **Switch in an hour.** The built-in migration takes users, eggs, servers and files straight from Pterodactyl or Pelican. Your old panel stays untouched.
- **Your brand.** Design studio with live preview: colours, logos, login page and a customer home page built from blocks. No code changes needed.
- **Made for hosting.** WHMCS module, REST API, webhooks, login links, multiple nodes with automatic placement and server moves.
- **Updates in one click.** Signed releases for panel and nodes – running servers stay online.
- **No licence keys, no limits** on nodes, servers or customers.

## Screenshots

Try it yourself in the [live demo](https://demo.nexoragamepanel.com) as a host or as a customer.

| Customer home page | Administration |
|---|---|
| <img src="site/img/kunde_home.webp" alt="Customer home page"> | <img src="site/img/admin_overview.webp" alt="Admin overview"> |
| **Design studio** | **On the phone** |
| <img src="site/img/admin_design.webp" alt="Design studio"> | <img src="site/img/kunde_mobile.webp" alt="Phone view" width="260"> |

## Compared with Pterodactyl and Pelican

Pterodactyl and Pelican are great projects with large communities. NexoraGamePanel takes a different approach:

| | NexoraGamePanel | Pterodactyl | Pelican |
|---|---|---|---|
| Panel / daemon | Rust + React / Rust | PHP (Laravel) + React / Go (Wings) | PHP (Laravel, Filament) / Go (Wings) |
| Game servers run with | `crun` directly, **no Docker** | Docker | Docker |
| Installation | **one command**, setup in the browser | several manual steps | several manual steps |
| Games included | 70+ gems, eggs can be imported | eggs (large community collection) | eggs (large community collection) |
| Branding / design | **built-in design studio** | themes via code changes or addons | themes and plugins |
| Billing | WHMCS module included | community modules | community modules |
| Community size | new and growing | **very large** | large |
| Licence | AGPL-3.0 | MIT | AGPL-3.0 |

Coming from one of them? Follow the [migration guide](https://nexoragamepanel.com/docs/en/pterodactyl.html).

## What's inside

| Component | Runs on | Purpose |
|---|---|---|
| `nexo-panel` | panel server | web interface, REST API, users, billing integration (WHMCS module) |
| `nexo-node` | game server machines | runs servers with crun, network isolation, backups, SFTP |
| `gems/` | built into the panel | 70+ ready-made games (Minecraft, ARK, Rust, Palworld, Valheim …) |
| `themes/` | built into the panel | ready-made designs for the design studio |

- **Customer area:** console, file manager, SFTP, subusers, databases, schedules, mods, game switching.
- **Backups:** zstd, local or S3, plus daily panel database backups.
- **Integrations:** REST API, webhooks, login links, embeddable console and file manager, WHMCS module.

## Installation

You need a server with Debian 12+ or Ubuntu 22.04+, root access, and a domain whose A record points to the server.

```bash
# Panel: installs everything, then finish the setup in your browser
curl -fsSL https://github.com/nexorahost/nexoragamepanel/releases/latest/download/install.sh | bash
```

Add a node with the command shown in the panel under **Nodes → Add node**. Details: [installation](https://nexoragamepanel.com/docs/en/installation.html), [nodes](https://nexoragamepanel.com/docs/en/nodes.html).

## Updates

In the panel under **Settings → Updates**, or as root on a server: `nexora-update`. Releases are signed with Ed25519; the installer verifies the signature and checksums before installing. See the [changelog](https://nexoragamepanel.com/docs/en/changelog.html).

## Contributing

New games, designs, translations and fixes are welcome – see [CONTRIBUTING.md](CONTRIBUTING.md). Questions go to [Discussions](https://github.com/NexoraHost/nexoragamepanel/discussions), bugs to [Issues](https://github.com/NexoraHost/nexoragamepanel/issues).

```bash
cargo build && cargo test -p nexo-common -p nexo-panel -p nexo-node
cd web && pnpm install && pnpm dev     # frontend with proxy to 127.0.0.1:8080
```

## Releases

1. Bump the version in `Cargo.toml`.
2. Tag and push, e.g. `git tag v0.2.4 && git push origin v0.2.4`.
3. GitHub Actions builds static binaries (musl), signs the manifest, writes release notes from the commits and updates the website.

Requires the repository secret `RELEASE_SIGNING_KEY` (the Ed25519 private key matching `scripts/release_public.pem`). Forks use `NEXO_RELEASES_URL` and their own key.

## Security

Please report vulnerabilities privately via **Security → Report a vulnerability** – see [SECURITY.md](SECURITY.md).
