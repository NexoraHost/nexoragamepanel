---
title: Overview
slug: index
---
# Documentation

NexoraGamePanel is a free game server panel for hosting companies and communities. It has two parts:

- **Panel** – web interface and API for you and your customers. Runs on its own server with a domain.
- **Node** – runs on every game server machine and starts games with `crun` and cgroups v2, no Docker needed.

Panel and node can share one server. For many customers, separate machines are recommended.

## Quick start

1. [Install the panel](installation.html) – one command, then finish the setup in your browser.
2. [Add a node](nodes.html) – run the command from the panel on your game server.
3. Under **Gems → Included gems**, add games, create customers and servers.

Coming from Pterodactyl or Pelican? Read [Migrating from Pterodactyl](pterodactyl.html) – users, eggs, servers and files can be imported.

## Help and contributing

- Bugs and feature requests: [GitHub Issues](https://github.com/NexoraHost/nexoragamepanel/issues)
- Questions and discussion: [GitHub Discussions](https://github.com/NexoraHost/nexoragamepanel/discussions)
- New games and designs via pull request – see [Gems](gems.html) and [Design](design.html).
