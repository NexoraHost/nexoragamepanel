---
title: Migrating from Pterodactyl
slug: pterodactyl
---
# Migrating from Pterodactyl and Pelican

NexoraGamePanel imports **users, eggs (as gems), servers and their files** directly from a running Pterodactyl or Pelican panel. Pterodactyl stays unchanged. You can test the migration and run it again as often as you like – users and servers already imported are skipped.

## Preparation

1. [Install](installation.html) NexoraGamePanel and connect at least one [node](nodes.html).
2. Create two keys in Pterodactyl:
    - an **Application API key** (`ptla_…`) under *Admin → Application API*. Read access is enough for users, nodes, eggs and servers.
    - a **Client API key** (`ptlc_…`) of a root admin under *Account → API Credentials*. Only needed if server files should be copied too.

## Steps

In NexoraGamePanel, go to **Administration → Migration**:

1. **Connection:** enter the Pterodactyl panel address and the keys, click *Check*.
2. **Map nodes:** assign every Pterodactyl node to a NexoraGamePanel node – or "don't import".
3. **Pick servers:** all of them or a selection, filterable by node, game or owner.
4. **Options:** copy files, email customers a link to set their password.
5. **Start migration** – progress is shown live.

## Good to know

- **Passwords** cannot be taken over from Pterodactyl. Customers set a new password via the emailed link (configure email under *Settings → Email* first).
- **New addresses:** servers get ports from your nodes' range. Tell your customers their new addresses.
- **Servers stay stopped** until you start them, so you can check everything before shutting down the old panel.
- **Eggs** become gems and can be edited under *Gems*. Many games also have ready-made bundled gems.
- **Files** are packed by Pterodactyl into an archive that NexoraGamePanel streams straight to the node. Large worlds can take a while.
