# Contributing · Mitmachen

Thanks for helping! Contributions in English or German are both fine. · Danke fürs Mitmachen! Beiträge auf Deutsch oder Englisch sind willkommen.

## Ways to help

- **Games (gems):** add or fix a file in [`gems/`](gems). Increase `version` with every change so existing panels offer the update. See the [gem docs](https://nexoragamepanel.com/docs/en/gems.html).
- **Designs:** export your design in the panel (*Settings → Design → Designs → Export*) and add it to [`themes/`](themes).
- **Translations:** UI texts live in `web/src/locales/`. German is the source language; English is in `en.*.ts`.
- **Docs:** pages in `site/docs/de` and `site/docs/en` (Markdown). Every page has an "Edit on GitHub" link.
- **Bugs and features:** open an [issue](https://github.com/NexoraHost/nexoragamepanel/issues/new/choose) first for larger changes, so we can agree on the approach.

## Development

```bash
cargo build && cargo test -p nexo-common -p nexo-panel -p nexo-node
cd web && pnpm install && pnpm exec tsc --noEmit && pnpm dev
python3 site/build.py _site    # website (needs: pip install markdown)
```

The panel needs PostgreSQL (`PANEL_DATABASE_URL`) and an app key (`PANEL_APP_KEY`); see `.env.example`.

## Pull requests

- One topic per pull request, with a short description of what and why.
- CI must pass (Rust tests, TypeScript check, web build, installer syntax).
- Security first: customers must never reach other customers' data, files or networks. Changes to authentication, file access, node communication or the installer get extra review.
- Commit messages: a short summary line; they become the release notes.

By contributing you agree that your contribution is licensed under the [AGPL-3.0](LICENSE).
