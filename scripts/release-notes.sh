#!/usr/bin/env bash
# Release-Notizen aus den Commits seit dem vorigen Tag (zweisprachiger Rahmen, Commit-Texte wie geschrieben).
#   scripts/release-notes.sh v0.2.4
set -euo pipefail
tag="${1:?Tag angeben, z. B. v0.2.4}"
prev="$(git describe --tags --abbrev=0 "$tag^" 2>/dev/null || true)"
range="${prev:+$prev..}$tag"
echo "## Änderungen · Changes"
echo
git log --no-merges --pretty='- %s' "$range" | grep -vE '^- (Merge |Bump |Release )' || echo "- Wartung · maintenance"
echo
echo "**Update:** im Panel unter *Einstellungen → Updates* oder auf dem Server mit \`nexoforge-update\`."
echo "**Update:** in the panel under *Settings → Updates* or on the server with \`nexoforge-update\`."
echo
if [ -n "$prev" ]; then
  echo "Alle Änderungen · Full diff: https://github.com/NexoraHost/nexoragamepanel/compare/$prev...$tag"
fi
