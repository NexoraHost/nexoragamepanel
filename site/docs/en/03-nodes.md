---
title: Nodes
slug: nodes
---
# Nodes

A node is a machine that runs game servers. Every customer gets their own network, user namespace and resource limits.

## Requirements

- Debian 12+ or Ubuntu 22.04+ with **cgroups v2** (default on current releases)
- root access
- port **8443** reachable from the panel
- port **2022** for SFTP, if customers use SFTP
- the **game ports** (TCP and UDP) for players – default range 25565–26565, configurable under *Settings → Servers & nodes*

## Add a node

1. In the panel, open **Nodes → Add node**.
2. Copy the command shown – it contains a one-time link valid for one hour.
3. Run it as root on the game server:

```bash
curl -fsSL https://github.com/nexorahost/nexoragamepanel/releases/latest/download/install.sh | bash -s -- node --join https://panel.example.com/api/join/…
```

The node sets itself up, creates a certificate and registers with the panel. Panel-to-node traffic is protected by certificate pinning.

## Firewall

If `ufw` is active, the installer opens 8443 and 2022. Open the game ports yourself, for example:

```bash
ufw allow 25565:26565/tcp
ufw allow 25565:26565/udp
```

## Customer databases

Customer databases (MariaDB) run directly on the node. Set them up in the panel under **Nodes → Database**, or pass `--database` when installing the node.

## Games that need a Steam account

Some games can only be downloaded with a Steam account. A free account without purchases is enough for e.g. Arma 3: add it under *Settings → Servers & nodes → Steam account for downloads* – ideally a separate account without Steam Guard. Games that must be owned (e.g. DayZ) ask the customer for their own account.

Some newer games (e.g. Palworld, Sons of the Forest) require a CPU with **AVX**. Check with `grep -o avx /proc/cpuinfo | head -1`.
