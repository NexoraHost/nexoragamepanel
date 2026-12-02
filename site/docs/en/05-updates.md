---
title: Updates
slug: updates
---
# Updates

New versions are published as [GitHub releases](https://github.com/NexoraHost/nexoragamepanel/releases). See the [changelog](changelog.html) for what changed.

## In the panel

**Settings → Updates** shows new versions. One click updates the panel; update the nodes individually on the same page. **Running game servers keep running during an update.**

## On the server

```bash
nexoforge-update
```

updates everything installed on that server (panel and/or node).

## Security

Every release is signed with an Ed25519 key. Before installing anything, the installer verifies the manifest signature and the SHA-256 checksums of all packages. A modified or damaged package is rejected.

## Your own builds

For a fork with its own releases, set `NEXO_RELEASES_URL=https://github.com/<account>/<repo>/releases` for panel and installer and put your own public key into `scripts/release_public.pem`.
