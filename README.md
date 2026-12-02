# NexoraGamePanel

**English** · [Deutsch](README.de.md)

A free game server panel for hosting companies and communities: web interface and API in Rust and React, with its own node daemon. No Docker needed – game servers run with `crun`, their own network and resource limits.

A project by [NexoraHost](https://nexorahost.com), where it also runs in production. Website: [nexoragamepanel.com](https://nexoragamepanel.com) · Live demo: [demo.nexoragamepanel.com](https://demo.nexoragamepanel.com) · Docs: [nexoragamepanel.com/docs](https://nexoragamepanel.com/docs/en/index.html)

Licence: [AGPL-3.0](LICENSE). Use, modify and share it freely. If you run a modified version for others (e.g. as a hosting company), you must publish its source code under the AGPL as well.

| Component | Runs on | Purpose |
|---|---|---|
| `nexo-panel` | panel server | web interface, REST API, users, billing integration (WHMCS module) |
| `nexo-node` | game server machines | runs servers with crun, network isolation, backups, SFTP |
| `gems/` | built into the panel | 70+ ready-made games (Minecraft, ARK, Rust, Palworld, Valheim …) |
| `themes/` | built into the panel | ready-made designs for the design studio |

## Features

- **70+ games included**, plus import of Pterodactyl/Pelican eggs
- **Migration from Pterodactyl and Pelican**: users, eggs, servers and files ([guide](https://nexoragamepanel.com/docs/en/pterodactyl.html))
- **Customer area**: console, file manager, SFTP, subusers, databases, schedules, mods, game switching
- **Design studio** with live preview, ready-made designs and a home page built from blocks
- **Backups** with zstd, local or S3, plus daily panel database backups
- **REST API**, webhooks, login links, embeddable console and file manager, WHMCS module
- **Signed one-click updates** for panel and nodes – running servers stay online
- English and German

## Installation

You need a server with Debian 12+ or Ubuntu 22.04+, root access, and a domain whose A record points to the server.

```bash
# Panel: installs everything, then finish the setup in your browser
curl -fsSL https://github.com/nexorahost/nexoragamepanel/releases/latest/download/install.sh | bash
```

Add a node with the command shown in the panel under **Nodes → Add node**. Details: [installation](https://nexoragamepanel.com/docs/en/installation.html), [nodes](https://nexoragamepanel.com/docs/en/nodes.html).

## Updates

In the panel under **Settings → Updates**, or as root on a server: `nexoforge-update`. Releases are signed with Ed25519; the installer verifies the signature and checksums before installing. See the [changelog](https://nexoragamepanel.com/docs/en/changelog.html).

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
