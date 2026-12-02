#!/usr/bin/env bash
# Baut ein signiertes NexoraGamePanel-Release (lokal oder in GitHub Actions).
#
#   RELEASE_KEY=/pfad/release_ed25519.pem scripts/build-release.sh [AUSGABEORDNER]
#
# Ergebnis (Standard: ./dist-release/), so wie es als GitHub-Release hochgeladen wird:
#   ngp-panel-<v>-linux-amd64.tar.gz             Panel (statisch) + Weboberfläche
#   ngp-node-<v>-linux-amd64.tar.gz              Node-Daemon (statisch)
#   manifest.json / manifest.sig                   Prüfsummen + Ed25519-Signatur
#   install.sh                                     Installer mit eingebettetem öffentlichem Schlüssel
#
# Ohne RELEASE_KEY wird unsigniert gebaut (nur zum Testen – der Installer lehnt das ab).
set -euo pipefail
# Feste Rechte für alles, was ins Paket kommt (unabhängig von der Umgebung, z. B. GitHub Actions).
umask 022

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="$(mkdir -p "${1:-$ROOT/dist-release}" && cd "${1:-$ROOT/dist-release}" && pwd)"
KEY="${RELEASE_KEY:-}"
PUB="$ROOT/scripts/release_public.pem"
TARGET="x86_64-unknown-linux-musl"
VERSION="$(grep -m1 '^version' "$ROOT/Cargo.toml" | cut -d'"' -f2)"
STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT

log() { printf '\033[1;34m==>\033[0m %s\n' "$*"; }
source "$HOME/.cargo/env" 2>/dev/null || true

if [ -n "$KEY" ]; then
  [ -f "$KEY" ] || { echo "Release-Schlüssel fehlt: $KEY" >&2; exit 1; }
  # Passt der private Schlüssel zum öffentlichen im Repo? Sonst würden alle Installationen das Release ablehnen.
  cmp -s <(openssl pkey -in "$KEY" -pubout 2>/dev/null) "$PUB" || { echo "RELEASE_KEY passt nicht zu scripts/release_public.pem" >&2; exit 1; }
fi

log "WHMCS-Modul packen (Download im Panel: /downloads/nexoragamepanel-whmcs.zip)"
python3 "$ROOT/scripts/pack-whmcs.py" "$ROOT/integrations/whmcs" "$ROOT/web/public/downloads/nexoragamepanel-whmcs.zip"

log "Version $VERSION – Weboberfläche bauen"
(cd "$ROOT/web" && CI=1 pnpm install --frozen-lockfile --silent && pnpm build >/dev/null)

log "Rust-Binaries statisch bauen ($TARGET)"
# Build-Fehler dürfen NIE übergangen werden (sonst würden alte Binärdateien verpackt).
if ! (cd "$ROOT" && cargo build --release --locked --target "$TARGET" -p nexo-panel -p nexo-node 2>&1 | grep -E '^(warning|error)|Finished'; exit "${PIPESTATUS[0]}"); then
  echo "Build fehlgeschlagen – Release abgebrochen." >&2; exit 1
fi
BIN="$ROOT/target/$TARGET/release"
for b in nexo-panel nexo-node; do
  [ -x "$BIN/$b" ] || { echo "Build von $b fehlgeschlagen" >&2; exit 1; }
  grep -aq "$VERSION" "$BIN/$b" || { echo "$b enthält nicht Version $VERSION – Release abgebrochen." >&2; exit 1; }
  file "$BIN/$b" | grep -q 'static' || { echo "$b ist nicht statisch gelinkt" >&2; exit 1; }
done

log "Pakete schnüren"
mkdir -p "$STAGE/panel" "$STAGE/node"
# Installer mit eingebettetem Release-Schlüssel – liegt auch in jedem Paket (signiert über das
# Manifest), damit Panel und Nodes sich später per Knopfdruck selbst aktualisieren können.
python3 - "$ROOT/scripts/install.sh" "$PUB" "$STAGE/install.sh" <<'PY'
import sys
script, pub, out = (open(sys.argv[1]).read(), open(sys.argv[2]).read().strip(), sys.argv[3])
assert "__NEXO_RELEASE_PUBKEY__" in script
open(out, "w").write(script.replace("__NEXO_RELEASE_PUBKEY__", pub))
PY
install -m 0755 "$STAGE/install.sh" "$STAGE/panel/install.sh"
install -m 0755 "$STAGE/install.sh" "$STAGE/node/install.sh"
cp "$BIN/nexo-panel" "$STAGE/panel/"
cp -r "$ROOT/web/dist" "$STAGE/panel/web"
# Vorkomprimieren (das Panel liefert .zst/.gz direkt aus, statt bei jedem Abruf zu komprimieren).
find "$STAGE/panel/web" -type f ! -name index.html \( -name '*.js' -o -name '*.css' -o -name '*.svg' -o -name '*.json' -o -name '*.md' -o -name '*.txt' \) -size +1k \
  -exec gzip -9 -k -n {} \; -exec zstd -19 -q -k {} \;
cp "$BIN/nexo-node" "$STAGE/node/"
# Lesbar für alle, ausführbar wo nötig – das Panel läuft als eigener Benutzer, nicht als root.
chmod -R u+rwX,go+rX,go-w "$STAGE/panel" "$STAGE/node"
PANEL_TGZ="ngp-panel-$VERSION-linux-amd64.tar.gz"
NODE_TGZ="ngp-node-$VERSION-linux-amd64.tar.gz"
rm -f "$OUT"/ngp-*.tar.gz "$OUT"/manifest.* "$OUT"/install.sh
tar -C "$STAGE/panel" --owner=0 --group=0 -czf "$OUT/$PANEL_TGZ" .
tar -C "$STAGE/node" --owner=0 --group=0 -czf "$OUT/$NODE_TGZ" .
install -m 0644 "$STAGE/install.sh" "$OUT/install.sh"

entry() { printf '{"file":"%s","sha256":"%s","size":%s}' "$1" "$(sha256sum "$OUT/$1" | cut -d' ' -f1)" "$(stat -c %s "$OUT/$1")"; }
cat > "$OUT/manifest.json" <<EOF
{"product":"nexoragamepanel","version":"$VERSION","created_at":"$(date -u +%Y-%m-%dT%H:%M:%SZ)","arch":"amd64","files":{"panel":$(entry "$PANEL_TGZ"),"node":$(entry "$NODE_TGZ")}}
EOF

if [ -n "$KEY" ]; then
  log "Manifest signieren"
  openssl pkeyutl -sign -inkey "$KEY" -rawin -in "$OUT/manifest.json" | base64 -w0 > "$OUT/manifest.sig"
  openssl pkeyutl -verify -pubin -inkey "$PUB" -rawin -in "$OUT/manifest.json" -sigfile <(base64 -d "$OUT/manifest.sig") >/dev/null
else
  log "Kein RELEASE_KEY – Manifest bleibt unsigniert (nicht installierbar)"
fi

log "Fertig: $OUT"
ls -lh "$OUT"
