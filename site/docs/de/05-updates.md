---
title: Updates
slug: updates
---
# Updates

Neue Versionen erscheinen als [GitHub-Release](https://github.com/NexoraHost/nexoragamepanel/releases). Was sich geändert hat, steht im [Changelog](changelog.html).

## Im Panel

Unter **Einstellungen → Updates** zeigt das Panel neue Versionen an. Ein Klick aktualisiert das Panel; die Nodes aktualisierst du auf derselben Seite einzeln. **Laufende Gameserver laufen während eines Updates weiter.**

## Auf dem Server

```bash
nexoforge-update
```

aktualisiert alles, was auf diesem Server installiert ist (Panel und/oder Node).

## Sicherheit

Jedes Release ist mit einem Ed25519-Schlüssel signiert. Der Installer prüft die Signatur des Manifests und die SHA-256-Prüfsummen aller Pakete, bevor er etwas installiert. Ein verändertes oder beschädigtes Paket wird abgelehnt.

## Eigene Builds

Für einen Fork mit eigenen Releases: `NEXO_RELEASES_URL=https://github.com/<konto>/<repo>/releases` für Panel und Installer setzen und einen eigenen öffentlichen Schlüssel in `scripts/release_public.pem` hinterlegen.
