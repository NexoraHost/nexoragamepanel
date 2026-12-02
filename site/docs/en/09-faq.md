---
title: FAQ
slug: faq
---
# Frequently asked questions

**Do I need Docker?**
No. Game servers run directly with `crun` (OCI runtime) and cgroups v2 – less overhead and network isolation per customer.

**Does NexoraGamePanel cost anything?**
No. It is licensed under the AGPL-3.0: use, modify and share it freely. If you run a modified version for others, you must publish its source code too.

**Are there limits on nodes or servers?**
No licence keys and no limits.

**My Minecraft server won't start – "You need to agree to the EULA".**
The server page shows a hint with an *Accept EULA* button. Alternatively enable the EULA option under *Startup*.

**A game won't download – "Steam login required".**
See [Games that need a Steam account](nodes.html#games-that-need-a-steam-account).

**The panel doesn't get an SSL certificate.**
Check that the domain's A record points to the server and that ports 80 and 443 are reachable from outside. Log: `journalctl -u caddy -n 50`.

**Can I run the panel behind Cloudflare?**
Yes, including the proxy. The panel only trusts the real visitor IP from Cloudflare addresses.

**Where do I report a security issue?**
Please not publicly – use *Security → Report a vulnerability* in the [GitHub repository](https://github.com/NexoraHost/nexoragamepanel/security).
