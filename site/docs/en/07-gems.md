---
title: Gems (games)
slug: gems
---
# Gems: bringing games into the panel

A **gem** tells the panel how a game works: which image it needs, how it is installed and started, and which settings customers may change. It is the NexoraGamePanel equivalent of a Pterodactyl egg.

## Three ways to get a gem

1. **Bundled gems:** over 70 games ship with the panel. Add them under **Gems → Included gems**. Updated versions arrive with panel updates.
2. **Import an egg:** paste or upload any Pterodactyl or Pelican egg under **Gems → Import gem or egg**. The largest collection is [Pelican Eggs](https://github.com/pelican-eggs) (MIT licence).
3. **Write your own:** start from the example gem in the panel (*Gems → Example Gem*) and adjust image, install script, startup command and variables.

## Contributing a bundled gem

Every file in [`gems/`](https://github.com/NexoraHost/nexoragamepanel/tree/main/gems) is one game:

```json
{
  "slug": "palworld",
  "category": "Survival",
  "description": "Short description for the catalog",
  "icon": "builtin:ghost:#38bdf8",
  "version": 3,
  "updated_at": "2026-11-29T21:23:17Z",
  "gem": { "format": "nexoforge/v1", "name": "Palworld", "…": "…" }
}
```

- The file name must match `slug`.
- Increase `version` with every change, otherwise existing panels won't offer the update.
- `cargo test -p nexo-panel` validates all gems.

The full field reference is currently available [in German](../de/gems.html); an English version is planned.
