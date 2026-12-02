---
title: Häufige Fragen
slug: faq
---
# Häufige Fragen

**Brauche ich Docker?**
Nein. Die Gameserver laufen direkt mit `crun` (OCI-Runtime) und cgroups v2 – mit weniger Overhead und eigener Netzwerk-Isolation pro Kunde.

**Kostet NexoraGamePanel etwas?**
Nein. Es steht unter der AGPL-3.0: frei nutzen, verändern und weitergeben. Wer eine veränderte Version für andere betreibt, muss deren Quellcode ebenfalls offenlegen.

**Gibt es Limits bei Nodes oder Servern?**
Nein, keine Lizenzschlüssel und keine Limits.

**Mein Minecraft-Server startet nicht – „You need to agree to the EULA“.**
Auf der Server-Seite erscheint ein Hinweis mit dem Knopf *EULA akzeptieren*. Alternativ unter *Startparameter* die EULA-Option einschalten.

**Ein Spiel lädt nicht – „Steam-Anmeldung nötig“.**
Siehe [Spiele mit Steam-Konto](nodes.html#spiele-mit-steam-konto).

**Das Panel bekommt kein SSL-Zertifikat.**
Prüfen, ob der A-Eintrag der Domain auf den Server zeigt und Port 80 und 443 von außen erreichbar sind. Protokoll: `journalctl -u caddy -n 50`.

**Kann ich das Panel hinter Cloudflare betreiben?**
Ja, auch mit Proxy. Das Panel übernimmt die echte Besucher-IP nur von Cloudflare-Adressen.

**Wo melde ich eine Sicherheitslücke?**
Bitte nicht öffentlich, sondern privat über *Security → Report a vulnerability* im [GitHub-Repo](https://github.com/NexoraHost/nexoragamepanel/security).
