#!/usr/bin/env bash
# ============================================================================
#  NexoraGamePanel Installer
#
#  Panel:   curl -fsSL https://github.com/nexorahost/nexoragamepanel/releases/latest/download/install.sh | bash
#           → installiert alles; Domain und Admin danach im Browser einrichten
#  Node:    curl -fsSL https://github.com/nexorahost/nexoragamepanel/releases/latest/download/install.sh | bash -s -- node --join <Link aus dem Panel>
#  Panel + Gameserver auf EINEM Server: zusätzlich --node (nur mit --domain/--email)
#  Kunden-Datenbanken (MariaDB) auf einem Node nachträglich: im Panel unter Nodes → „Datenbank“
#           (oder auf dem Node: bash …/install.sh mariadb --panel-ip <IP des Panels>)
#  Update:  curl -fsSL https://github.com/nexorahost/nexoragamepanel/releases/latest/download/install.sh | bash -s -- update
#           (nach der Installation kürzer: nexora-update – oder im Panel unter „Updates“)
#
#  Automatisch (ohne Browser, inkl. SSL-Zertifikat mit automatischer Erneuerung):
#           … | bash -s -- panel --domain panel.example.com --email admin@example.com
#
#  Releases kommen von GitHub (nexorahost/nexoragamepanel) und sind mit dem Release-Schlüssel
#  signiert; geprüft wird gegen den hier eingebetteten öffentlichen Schlüssel.
#  Eigene Builds/Forks: NEXO_RELEASES_URL=https://github.com/<konto>/<repo>/releases
# ============================================================================
set -euo pipefail
cd /

RELEASES_URL="${NEXO_RELEASES_URL:-https://github.com/nexorahost/nexoragamepanel/releases}"
RELEASES_URL="${RELEASES_URL%/}"
RELEASE_PUBKEY="__NEXO_RELEASE_PUBKEY__"
PREFIX=/usr/local/lib/nexoforge
ETC=/etc/nexoforge
BIN=/usr/local/bin
PANEL_STATE=/var/lib/nexoforge-panel

MODE="panel"
case "${1:-}" in panel|node|update|mariadb) MODE="$1"; shift ;; esac
DOMAIN=""; EMAIL=""; JOIN=""; NO_HTTPS=0; WITH_NODE=0; LOCAL_NODE=0; PANEL_SUMMARY=""; WITH_DB=""; PANEL_IP=""; TLS_HOST=""
while [ $# -gt 0 ]; do
  case "$1" in
    --license) shift 2 ;;               # Kompatibilität: Lizenzschlüssel gibt es nicht mehr
    --domain) DOMAIN="${2:-}"; shift 2 ;;
    --email) EMAIL="${2:-}"; shift 2 ;;
    --join) JOIN="${2:-}"; shift 2 ;;
    --node) WITH_NODE=1; shift ;;       # Panel + Gameserver-Node auf demselben Server
    --database) WITH_DB=1; shift ;;     # Node: MariaDB für Kunden-Datenbanken ohne Rückfrage einrichten
    --no-database) WITH_DB=0; shift ;;
    --panel-ip) PANEL_IP="${2:-}"; shift 2 ;;
    --tls-host) TLS_HOST="${2:-}"; shift 2 ;;
    --no-https) NO_HTTPS=1; shift ;;   # nur für Tests: Panel ohne Caddy, nur lokal
    --yes|-y) shift ;;                  # Kompatibilität (es gibt keine Rückfragen mehr)
    *) echo "Unbekannte Option: $1" >&2; exit 2 ;;
  esac
done

# ---------------------------------------------------------------- Ausgabe ---
if [ -t 1 ]; then B=$'\033[1m'; G=$'\033[32m'; Y=$'\033[33m'; R=$'\033[31m'; C=$'\033[36m'; N=$'\033[0m'; M=$'\033[1;95m'; else B='' G='' Y='' R='' C='' N='' M=''; fi
step() { printf '\n%s==>%s %s%s%s\n' "$C" "$N" "$B" "$*" "$N"; }
ok()   { printf '  %s✓%s %s\n' "$G" "$N" "$*"; }
warn() { printf '  %s!%s %s\n' "$Y" "$N" "$*"; }
die()  { printf '\n%sFehler:%s %s\n' "$R" "$N" "$*" >&2; exit 1; }

banner() {
  printf '\n%s' "${B}"
  printf '%s\n' '   _   _                                  '
  printf '%s\n' '  | \ | |  ___  __  __  ___   _ __   __ _ '
  printf '%s\n' '  |  \| | / _ \ \ \/ / / _ \ | '\''__| / _` |'
  printf '%s\n' '  | |\  ||  __/  >  < | (_) || |   | (_| |'
  printf '%s%s  GamePanel%s\n\n' '  |_| \_| \___| /_/\_\ \___/ |_|    \__,_|' "${M}" "${N}"
}

# --------------------------------------------------------------- Prüfungen ---
preflight() {
  [ "$(id -u)" = 0 ] || die "Bitte als root ausführen (sudo -i)."
  [ -r /etc/os-release ] || die "Unbekanntes Betriebssystem."
  . /etc/os-release
  case "${ID}:${VERSION_ID}" in
    debian:12|debian:13|ubuntu:22.04|ubuntu:24.04) ok "System: $PRETTY_NAME" ;;
    *) warn "System $PRETTY_NAME ist nicht offiziell unterstützt (Debian 12/13, Ubuntu 22.04/24.04)." ;;
  esac
  [ "$(uname -m)" = x86_64 ] || die "Nur x86_64 wird unterstützt."
  command -v systemctl >/dev/null || die "systemd wird benötigt."
}

apt_install() {
  export DEBIAN_FRONTEND=noninteractive
  apt-get update -qq >/dev/null
  apt-get install -y -qq --no-install-recommends "$@" >/dev/null
}

# Öffentliche IPs dieses Servers (für DNS-Prüfung und Anzeige).
public_ipv4() {
  local ip
  ip="$(curl -fsS4 --max-time 5 https://api.ipify.org 2>/dev/null || hostname -I | awk '{print $1}')"
  printf '%s\n' "$ip"   # Antwort kommt ohne Zeilenumbruch
}
public_ips() { # öffentliche IP + globale Adressen der Netzwerkkarten (ohne die interne Gameserver-Bridge)
  { public_ipv4; ip -o addr show scope global 2>/dev/null | awk '$2 != "nexo0" {print $4}' | cut -d/ -f1; } | grep -v '^$' | sort -u | paste -sd, -
}

# ----------------------------------------------------------------- Release ---
TMP="$(mktemp -d)"; trap 'rm -rf "$TMP"' EXIT

dl() { # dl URL ZIEL → HTTP-Status (GitHub leitet Release-Dateien weiter, daher -L)
  curl -sSL --proto '=https' --tlsv1.2 -o "$2" -w '%{http_code}' "$1"
}

fetch_manifest() {
  local code
  code=$(dl "$RELEASES_URL/latest/download/manifest.json" "$TMP/manifest.json") || die "$RELEASES_URL nicht erreichbar."
  case "$code" in
    200) ;;
    404) die "Kein Release gefunden ($RELEASES_URL)." ;;
    403|429) die "GitHub begrenzt gerade die Abrufe – bitte später erneut versuchen." ;;
    *) die "GitHub antwortet mit HTTP $code." ;;
  esac
  [ "$(dl "$RELEASES_URL/latest/download/manifest.sig" "$TMP/manifest.sig")" = 200 ] || die "Signatur nicht abrufbar."
  printf '%s\n' "$RELEASE_PUBKEY" > "$TMP/release.pub"
  base64 -d "$TMP/manifest.sig" > "$TMP/manifest.sig.bin" 2>/dev/null || die "Signatur beschädigt."
  openssl pkeyutl -verify -pubin -inkey "$TMP/release.pub" -rawin -in "$TMP/manifest.json" -sigfile "$TMP/manifest.sig.bin" >/dev/null 2>&1 \
    || die "Signaturprüfung fehlgeschlagen – Download wurde manipuliert oder ist beschädigt!"
  RELEASE_VERSION="$(jq -r .version "$TMP/manifest.json")"
  [[ "$RELEASE_VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+([.+-][A-Za-z0-9.+-]*)?$ ]] || die "Ungültige Version im Manifest."
  ok "Release $RELEASE_VERSION (Signatur geprüft)"
}

install_component() { # install_component panel|node → setzt $PREFIX/<comp>/current
  local comp="$1" file sha dest
  file="$(jq -r ".files.$comp.file" "$TMP/manifest.json")"
  sha="$(jq -r ".files.$comp.sha256" "$TMP/manifest.json")"
  [[ "$file" =~ ^[A-Za-z0-9._-]+$ ]] || die "Ungültiger Dateiname im Manifest."
  local code; code="$(dl "$RELEASES_URL/download/v$RELEASE_VERSION/$file" "$TMP/$file")" || code=000
  [ "$code" = 200 ] || die "Download von $file fehlgeschlagen (HTTP $code)."
  echo "$sha  $TMP/$file" | sha256sum -c --quiet - || die "Prüfsumme von $file stimmt nicht!"
  dest="$PREFIX/$comp/$RELEASE_VERSION"
  rm -rf "$dest.new"; mkdir -p "$dest.new"
  tar -xzf "$TMP/$file" -C "$dest.new"
  # Rechte vereinheitlichen (Panel läuft als eigener Benutzer und muss Programm und Weboberfläche lesen können).
  chmod -R u+rwX,go+rX,go-w "$dest.new"
  rm -rf "$dest"; mv "$dest.new" "$dest"
  ln -sfn "$dest" "$PREFIX/$comp/current"
  ln -sfn "$PREFIX/$comp/current/nexo-$comp" "$BIN/nexo-$comp"
  # Nur die letzten 3 Versionen behalten (neueste zuerst).
  local n=0 d
  while IFS= read -r d; do
    n=$((n + 1)); [ "$n" -gt 3 ] && rm -rf "$d"
  done < <(find "$PREFIX/$comp" -mindepth 1 -maxdepth 1 -type d -printf '%T@ %p\n' | sort -rn | cut -d' ' -f2-)
  ok "nexo-$comp $RELEASE_VERSION installiert"
}

wait_for() { # wait_for "Beschreibung" befehl…
  local what="$1"; shift
  for _ in $(seq 1 60); do "$@" >/dev/null 2>&1 && { ok "$what"; return 0; }; sleep 1; done
  die "$what – Zeitüberschreitung. Log: journalctl -u nexoforge-* -n 50"
}

check_ssl() { # check_ssl DOMAIN – wartet auf das Let's-Encrypt-Zertifikat (Caddy holt und erneuert es selbst)
  local domain="$1" end
  step "SSL-Zertifikat (Let's Encrypt)"
  systemctl start nexoforge-domain.service >/dev/null 2>&1 || true
  for _ in $(seq 1 90); do
    # Direkt beim eigenen Webserver prüfen (auch wenn die Domain über einen Proxy wie Cloudflare läuft).
    if curl -fsS --max-time 5 --resolve "$domain:443:127.0.0.1" "https://$domain/api/health" >/dev/null 2>&1; then
      end="$(echo | openssl s_client -connect 127.0.0.1:443 -servername "$domain" 2>/dev/null | openssl x509 -noout -enddate 2>/dev/null | cut -d= -f2)"
      ok "HTTPS aktiv für $domain${end:+ (gültig bis $end)}"
      ok "Das Zertifikat erneuert sich automatisch rechtzeitig vor Ablauf (Caddy, auch nach Neustarts)"
      return 0
    fi
    sleep 2
  done
  warn "Noch kein SSL-Zertifikat für $domain. Häufige Ursachen:"
  warn "  – Domain zeigt (noch) nicht auf diesen Server (DNS-Eintrag prüfen)"
  warn "  – Port 80 und 443 sind in einer Firewall gesperrt"
  warn "  – Cloudflare: SSL-Modus auf „Full“ stellen"
  warn "Caddy versucht es automatisch weiter. Protokoll: journalctl -u caddy -n 50"
}

panel_cli() { # Panel-Befehl mit seiner Konfiguration als Dienstbenutzer ausführen
  (set -a; . "$ETC/panel.env"; set +a; runuser -u nexoforge-panel -- "$BIN/nexo-panel" "$@")
}

# ------------------------------------------------------------------- Panel ---
# Fragt im Terminal nach (auch bei „curl … | bash“: gelesen wird von /dev/tty, nicht von der Pipe).
ask_tty() { # ask_tty VARIABLE "Frage" REGEX "Fehlermeldung"
  local var="$1" prompt="$2" re="$3" err="$4" val
  [ -r /dev/tty ] || die "$err (kein Terminal für die Eingabe – bitte als Option angeben)"
  while true; do
    printf '  %s%s%s ' "$B" "$prompt" "$N" > /dev/tty
    IFS= read -r val < /dev/tty || die "Eingabe abgebrochen."
    val="$(printf '%s' "$val" | tr -d '[:space:]' | tr 'A-Z' 'a-z')"
    if [[ "$val" =~ $re ]]; then printf -v "$var" '%s' "$val"; return; fi
    printf '  %s!%s %s\n' "$Y" "$N" "$err" > /dev/tty
  done
}

# Reste aus der Zeit mit Lizenzserver entfernen (ab 0.2.0 kommt alles von GitHub).
cleanup_license_leftovers() {
  rm -f "$ETC/license.key" "$ETC/base_url"
  if [ -w "$ETC/panel.env" ] && grep -qE '^PANEL_LICENSE_(SERVER|KEY)=' "$ETC/panel.env"; then
    sed -i -E '/^PANEL_LICENSE_(SERVER|KEY)=/d' "$ETC/panel.env" && ok "Lizenzserver-Einstellungen entfernt (nicht mehr nötig)"
  fi
  install_update_cmd
}

# Kurzer Befehl „nexora-update“ auf jedem Server (Panel und Node): nutzt das signiert geladene
# Installationsskript der installierten Version; ältere Installationen laden es vom Server.
install_update_cmd() {
  cat > /usr/local/sbin/nexora-update <<'EOF'
#!/usr/bin/env bash
# NexoraGamePanel auf diesem Server aktualisieren (Panel und/oder Node). Lädt nur signierte Releases,
# laufende Gameserver laufen weiter.   Aufruf als root:  nexora-update
set -euo pipefail
[ "$(id -u)" = 0 ] || { echo "Bitte als root ausführen (sudo nexora-update)." >&2; exit 1; }
for c in panel node; do
  s="/usr/local/lib/nexoforge/$c/current/install.sh"
  [ -r "$s" ] && exec bash "$s" update "$@"
done
curl -fsSL https://github.com/nexorahost/nexoragamepanel/releases/latest/download/install.sh | bash -s -- update "$@"
EOF
  chmod 0755 /usr/local/sbin/nexora-update
  # Alter Name aus früheren Versionen funktioniert weiter
  ln -sfn nexora-update /usr/local/sbin/nexoforge-update
}

# Root-Helfer für „Update“ im Panel: Das Panel (ohne Rechte) legt nur eine Anfrage-Datei ab,
# systemd startet daraufhin das mitgelieferte, signiert geladene Installationsskript als root.
setup_updater() {
  install -d -o nexoforge-panel -g nexoforge-panel -m 0750 "$PANEL_STATE/state"
  cat > /etc/systemd/system/nexoforge-update.service <<EOF
[Unit]
Description=NexoraGamePanel – Update per Knopfdruck aus dem Panel

[Service]
Type=oneshot
ExecStart=/bin/sh -c '/bin/bash $PREFIX/panel/current/install.sh update; echo "NEXOFORGE_UPDATE_DONE \$\$?"'
StandardOutput=truncate:$PANEL_STATE/state/update.log
StandardError=inherit
TimeoutStartSec=20min
EOF
  cat > /etc/systemd/system/nexoforge-update.path <<EOF
[Unit]
Description=NexoraGamePanel – auf Update-Anfragen aus dem Panel warten

[Path]
PathChanged=$PANEL_STATE/state/update.request

[Install]
WantedBy=multi-user.target
EOF
  systemctl daemon-reload
  systemctl enable --now nexoforge-update.path >/dev/null 2>&1 && ok "Updates per Knopfdruck im Panel aktiviert" || warn "Update-Helfer konnte nicht aktiviert werden"
}

install_panel() {
  banner; step "NexoraGamePanel Panel installieren"
  preflight
  cleanup_license_leftovers
  local auto=0
  # Platzhalter aus Anleitungen nicht als Domain verwenden.
  case "${DOMAIN,,}" in deine-domain|deine-domain.de|"<deine-domain>"|domain|your-domain) DOMAIN="" ;; esac
  # Automatische Einrichtung (Domain oder E-Mail angegeben): fehlende Angabe im Terminal abfragen.
  if [ -n "$EMAIL" ] && [ -z "$DOMAIN" ]; then
    step "Domain für dein Panel"
    printf '  Lege vorher einen DNS-Eintrag (A-Record) auf %s%s%s an, z. B. panel.deine-firma.de.\n' "$B" "$(public_ipv4)" "$N" > /dev/tty 2>/dev/null || true
    ask_tty DOMAIN "Domain des Panels:" '^([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]{2,}$' "Bitte eine Domain wie panel.deine-firma.de eingeben (ohne http://)."
  fi
  if [ -n "$DOMAIN" ] && [ -z "$EMAIL" ]; then
    ask_tty EMAIL "E-Mail des Administrators (auch für das SSL-Zertifikat):" '^[a-z0-9._%+-]+@[a-z0-9.-]+\.[a-z]{2,}$' "Bitte eine gültige E-Mail-Adresse eingeben."
  fi
  if [ -n "$DOMAIN$EMAIL" ]; then
    [ -n "$DOMAIN" ] && [ -n "$EMAIL" ] || die "Für die automatische Einrichtung bitte --domain und --email angeben (oder keins davon für den Browser-Assistenten)."
    auto=1
  fi

  step "Pakete installieren"
  # mariadb-client: mariadb-dump/mariadb zum Mitsichern der MySQL-/MariaDB-Datenbanken der Kunden
  apt_install ca-certificates curl openssl jq tar gzip iproute2 postgresql mariadb-client
  systemctl enable --now postgresql >/dev/null 2>&1
  ok "PostgreSQL bereit"

  step "Release laden"
  fetch_manifest
  install_component panel

  step "Konfiguration"
  id nexoforge-panel >/dev/null 2>&1 || useradd --system --home-dir "$PANEL_STATE" --no-create-home --shell /usr/sbin/nologin nexoforge-panel
  install -d -m 0750 -o nexoforge-panel -g nexoforge-panel "$PANEL_STATE" "$PANEL_STATE/state"
  local ips; ips="$(public_ips)"
  if [ ! -f "$ETC/panel.env" ]; then
    local dbpw; dbpw="$(openssl rand -hex 24)"
    runuser -u postgres -- psql -q -v ON_ERROR_STOP=1 <<SQL
DO \$\$ BEGIN
  IF NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'nxf_panel') THEN CREATE ROLE nxf_panel LOGIN PASSWORD '$dbpw';
  ELSE ALTER ROLE nxf_panel PASSWORD '$dbpw'; END IF;
END \$\$;
SQL
    runuser -u postgres -- psql -tAc "SELECT 1 FROM pg_database WHERE datname='nxf_panel'" | grep -q 1 \
      || runuser -u postgres -- createdb -O nxf_panel nxf_panel
    install -d -m 0755 "$ETC"
    umask 027
    cat > "$ETC/panel.env" <<EOF
# NexoraGamePanel Panel – erzeugt am $(date -u +%Y-%m-%d) vom Installer
PANEL_DATABASE_URL=postgres://nxf_panel:$dbpw@127.0.0.1:5432/nxf_panel
PANEL_APP_KEY=$(openssl rand -hex 32)
PANEL_BIND=127.0.0.1:8080
PANEL_WEB_DIR=$PREFIX/panel/current/web
PANEL_STATE_DIR=$PANEL_STATE
PANEL_PUBLIC_IPS=$ips
RUST_LOG=info
EOF
    [ "$NO_HTTPS" = 1 ] && echo "PANEL_PUBLIC_URL=http://127.0.0.1:8080" >> "$ETC/panel.env"
    umask 022
    chown root:nexoforge-panel "$ETC/panel.env"; chmod 0640 "$ETC/panel.env"
    ok "Datenbank und $ETC/panel.env angelegt"
  else
    sed -i "s|^PANEL_PUBLIC_IPS=.*|PANEL_PUBLIC_IPS=$ips|" "$ETC/panel.env"
    ok "Bestehende Konfiguration $ETC/panel.env wird weiterverwendet"
  fi

  cat > /etc/systemd/system/nexoforge-panel.service <<EOF
[Unit]
Description=NexoraGamePanel Panel
After=network-online.target postgresql.service
Wants=network-online.target
Requires=postgresql.service

[Service]
User=nexoforge-panel
Group=nexoforge-panel
EnvironmentFile=$ETC/panel.env
ExecStart=$BIN/nexo-panel
Restart=always
RestartSec=3
LimitNOFILE=65536
StateDirectory=nexoforge-panel
StateDirectoryMode=0750
NoNewPrivileges=yes
ProtectSystem=strict
ProtectHome=yes
PrivateTmp=yes
PrivateDevices=yes
ProtectKernelTunables=yes
ProtectKernelModules=yes
ProtectKernelLogs=yes
ProtectControlGroups=yes
ProtectClock=yes
ProtectHostname=yes
RestrictSUIDSGID=yes
RestrictNamespaces=yes
RestrictRealtime=yes
LockPersonality=yes
MemoryDenyWriteExecute=yes
RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX
CapabilityBoundingSet=
SystemCallArchitectures=native

[Install]
WantedBy=multi-user.target
EOF

  # Root-Helfer: setzt die im Panel gewählte Domain in Caddy um (Panel selbst bleibt ohne Rechte).
  cat > /etc/systemd/system/nexoforge-domain.service <<EOF
[Unit]
Description=NexoraGamePanel – Domain/HTTPS in Caddy anwenden

[Service]
Type=oneshot
Environment=PANEL_STATE_DIR=$PANEL_STATE
ExecStart=$BIN/nexo-panel apply-domain
EOF
  cat > /etc/systemd/system/nexoforge-domain.path <<EOF
[Unit]
Description=NexoraGamePanel – auf Domain-Änderungen im Panel warten

[Path]
PathChanged=$PANEL_STATE/state/domain.json

[Install]
WantedBy=multi-user.target
EOF
  cat > /usr/local/sbin/nexora-setup-code <<EOF
#!/usr/bin/env bash
# Neuen Einrichtungscode für den Web-Assistenten erzeugen (alter Code wird ungültig).
set -a; . $ETC/panel.env; set +a
exec runuser -u nexoforge-panel -- $BIN/nexo-panel setup-code
EOF
  chmod 0750 /usr/local/sbin/nexora-setup-code
  ln -sfn nexora-setup-code /usr/local/sbin/nexoforge-setup-code
  systemctl daemon-reload
  systemctl enable nexoforge-panel >/dev/null 2>&1
  systemctl restart nexoforge-panel
  setup_updater
  wait_for "Panel läuft" curl -fsS http://127.0.0.1:8080/api/health

  if [ "$NO_HTTPS" = 0 ]; then
    step "Webserver (Caddy)"
    if ! command -v caddy >/dev/null; then
      apt_install debian-keyring debian-archive-keyring apt-transport-https gnupg
      curl -fsSL https://dl.cloudsmith.io/public/caddy/stable/gpg.key | gpg --dearmor --yes -o /usr/share/keyrings/caddy-stable-archive-keyring.gpg
      curl -fsSL https://dl.cloudsmith.io/public/caddy/stable/debian.deb.txt > /etc/apt/sources.list.d/caddy-stable.list
      apt_install caddy
    fi
    if [ ! -f /etc/caddy/nexoforge.caddy ]; then
      # Bis zur Einrichtung: Assistent über die IP erreichbar (Port 80).
      # X-Real-IP immer überschreiben: Clients dürfen sich keine fremde IP geben.
      printf '# Von NexoraGamePanel verwaltet\n:80 {\n\treverse_proxy 127.0.0.1:8080 {\n\t\theader_up X-Real-IP {remote_host}\n\t}\n}\n' > /etc/caddy/nexoforge.caddy
    fi
    if grep -q '/usr/share/caddy' /etc/caddy/Caddyfile 2>/dev/null || [ ! -s /etc/caddy/Caddyfile ]; then
      echo 'import /etc/caddy/nexoforge.caddy' > /etc/caddy/Caddyfile
    elif ! grep -q 'nexoforge.caddy' /etc/caddy/Caddyfile; then
      echo 'import /etc/caddy/nexoforge.caddy' >> /etc/caddy/Caddyfile
    fi
    caddy validate --config /etc/caddy/Caddyfile >/dev/null 2>&1 || die "Caddy-Konfiguration ungültig."
    systemctl enable caddy >/dev/null 2>&1; systemctl reload-or-restart caddy
    systemctl enable --now nexoforge-domain.path >/dev/null 2>&1
    ok "Caddy aktiv – HTTPS wird nach der Einrichtung automatisch aktiviert"
    if command -v ufw >/dev/null && ufw status 2>/dev/null | grep -q 'Status: active'; then
      ufw allow 80/tcp >/dev/null && ufw allow 443/tcp >/dev/null && ok "Firewall (ufw): Ports 80 und 443 freigegeben"
    fi
  fi

  if [ "$auto" = 1 ]; then
    step "Automatische Einrichtung"
    local pw
    local out pw
    out="$(panel_cli setup-auto "$DOMAIN" "$EMAIL" 2>&1)" || die "Automatische Einrichtung fehlgeschlagen: $(printf '%s' "$out" | tail -1)"
    pw="$(printf '%s' "$out" | sed -n 's/.*Passwort: //p')"
    systemctl restart nexoforge-panel   # übernimmt die Domain
    wait_for "Panel mit Domain $DOMAIN gestartet" curl -fsS http://127.0.0.1:8080/api/health
    [ "$NO_HTTPS" = 0 ] && check_ssl "$DOMAIN"
    printf '\n%s%s Panel ist eingerichtet!%s\n\n' "$G" "$B" "$N"
    PANEL_SUMMARY="$(printf '  Panel:     https://%s\n  Benutzer:  admin\n  Passwort:  %s%s%s   ← jetzt notieren\n  Updates:   im Panel unter „Updates“ oder hier per  nexora-update\n' "$DOMAIN" "$B" "$pw" "$N")"
    printf '%s\n\n' "$PANEL_SUMMARY"
    return
  fi

  local code ip; code="$(/usr/local/sbin/nexora-setup-code 2>/dev/null | tail -1)"; ip="$(public_ipv4)"
  local url="http://$ip/"; [ "$NO_HTTPS" = 1 ] && url="http://127.0.0.1:8080/ (nur lokal, z. B. per SSH-Tunnel)"
  printf '\n%s%s Panel ist installiert!%s Richte es jetzt im Browser ein:\n\n' "$G" "$B" "$N"
  printf '  Adresse:            %s%s%s\n' "$B" "$url" "$N"
  printf '  Einrichtungscode:   %s%s%s\n\n' "$B" "$code" "$N"
  printf '  Du brauchst: eine Domain (A-Eintrag auf %s).\n' "$ip"
  printf '  Neuer Code (falls nötig):  nexora-setup-code\n'
  printf '  Updates später:            nexora-update\n\n'
}

# --------------------------------------------------------- Kunden-Datenbanken ---
# MariaDB direkt auf dem Node (gleicher Server wie die Gameserver: keine Latenz, kein Traffic
# übers Netz). Das Panel bekommt ein eigenes Verwaltungskonto, das NUR von seiner IP aus
# funktioniert, und legt damit pro Kunde eine Datenbank mit eigenem Benutzer an.
# Gameserver erreichen den Host nur auf Port 3306 (Firewall des Nodes), Kunden auch von außen.
# NEXO_MARIADB_DRYRUN=1 + NEXO_DATA_ROOT: nichts installieren, nur die Konfiguration schreiben (Tests).
#
# Verschlüsselung: MariaDB bekommt ein eigenes Zertifikat (eigene kleine CA, deren privater
# Schlüssel sofort wieder gelöscht wird). Alles, was übers Netz kommt – das Panel und Kunden von
# außen – MUSS TLS benutzen (REQUIRE SSL am Konto); nur Gameserver auf diesem Node (internes
# Netz nexo0, verlässt den Server nie) dürfen ohne, weil viele Plugins kein TLS können.
# Das CA-Zertifikat geht in mariadb.json – das Panel prüft damit das Zertifikat (kein MITM).
mariadb_tls() { # mariadb_tls DIR – erzeugt ca.crt/server.crt/server.key, falls nötig
  # Das Zertifikat gilt für alle Adressen, unter denen das Panel den Node erreichen kann
  # (öffentliche IPs, Hostname, die Adresse aus dem Panel per --tls-host, lokal) – das Panel
  # prüft Kette UND Adresse. Fehlt eine Adresse (z. B. neue IP), wird es neu ausgestellt.
  local dir="$1" tmp n names="" san="DNS:nexoragamepanel-mariadb" missing=0 fqdn
  fqdn="$(hostname -f 2>/dev/null || true)"
  for n in 127.0.0.1 ::1 localhost $(printf '%s' "${TLS_HOST:-}" | tr ',' ' ') $( [ "${NEXO_MARIADB_DRYRUN:-0}" = 1 ] || public_ips | tr ',' ' ') "$fqdn"; do
    [[ "$n" =~ ^[A-Za-z0-9.:-]{1,253}$ ]] || continue
    case " $names " in *" $n "*) continue ;; esac
    names="$names $n"
    if [[ "$n" =~ ^[0-9.]+$ || "$n" =~ : ]]; then san="$san,IP:$n"; else san="$san,DNS:$n"; fi
  done
  if [ -s "$dir/ca.crt" ] && [ -s "$dir/server.key" ] && openssl x509 -checkend $((60*86400)) -noout -in "$dir/server.crt" >/dev/null 2>&1 \
     && openssl verify -CAfile "$dir/ca.crt" "$dir/server.crt" >/dev/null 2>&1; then
    for n in $names; do
      if [[ "$n" =~ ^[0-9.]+$ || "$n" =~ : ]]; then
        openssl x509 -noout -in "$dir/server.crt" -checkip "$n" 2>/dev/null | grep -q 'does match' || missing=1
      else
        openssl x509 -noout -in "$dir/server.crt" -checkhost "$n" 2>/dev/null | grep -q 'does match' || missing=1
      fi
    done
    [ "$missing" = 0 ] && return 0
  fi
  install -d -m 0755 "$dir"
  tmp="$(mktemp -d)"
  ( umask 077
    openssl req -x509 -newkey rsa:3072 -nodes -days 3650 -sha256 -keyout "$tmp/ca.key" -out "$tmp/ca.crt" \
      -subj "/CN=NexoraGamePanel MariaDB CA $(hostname -s 2>/dev/null | tr -cd 'A-Za-z0-9.-' | cut -c1-40)" \
      -addext "basicConstraints=critical,CA:TRUE,pathlen:0" -addext "keyUsage=critical,keyCertSign,cRLSign" >/dev/null 2>&1
    openssl req -newkey rsa:2048 -nodes -sha256 -keyout "$tmp/server.key" -out "$tmp/server.csr" -subj "/CN=nexoragamepanel-mariadb" >/dev/null 2>&1
    printf 'basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature,keyEncipherment\nextendedKeyUsage=serverAuth\nsubjectAltName=%s\n' "$san" > "$tmp/ext"
    openssl x509 -req -in "$tmp/server.csr" -CA "$tmp/ca.crt" -CAkey "$tmp/ca.key" -CAcreateserial -days 3650 -sha256 -extfile "$tmp/ext" -out "$tmp/server.crt" >/dev/null 2>&1 )
  [ -s "$tmp/server.crt" ] || { rm -rf "$tmp"; die "Zertifikat für MariaDB konnte nicht erzeugt werden"; }
  install -m 0644 "$tmp/ca.crt" "$dir/ca.crt"
  install -m 0644 "$tmp/server.crt" "$dir/server.crt"
  install -m 0600 "$tmp/server.key" "$dir/server.key"
  if id mysql >/dev/null 2>&1; then chown mysql:mysql "$dir/server.key"; fi
  rm -rf "$tmp"   # inkl. ca.key: niemand kann weitere Zertifikate dieser CA ausstellen
  ok "TLS-Zertifikat für MariaDB erzeugt (gültig für:$names)"
}

setup_mariadb() { # setup_mariadb "IP[,IP…]" – IPs, von denen das Panel sich verbindet
  step "MariaDB für Kunden-Datenbanken einrichten"
  local ips="$1" data pw ip sql hosts tls dry="${NEXO_MARIADB_DRYRUN:-0}"
  [[ "$ips" =~ ^[0-9A-Fa-f.:,]{2,200}$ ]] || die "Ungültige Panel-Adresse: $ips"
  data="${NEXO_DATA_ROOT:-$( (set -a; . "$ETC/node.env" 2>/dev/null; set +a; printf '%s' "${NODE_DATA_ROOT:-/var/lib/nexoforge}") )}"
  [[ "$data" =~ ^/[A-Za-z0-9/._-]+$ ]] || die "Ungültiges Datenverzeichnis: $data"
  install -d -m 0755 "$data"
  # Vorhandenes Passwort behalten (erneutes Einrichten, z. B. neue Panel-IP).
  pw="$(jq -r '.password // empty' "$data/mariadb.json" 2>/dev/null || true)"
  [[ "$pw" =~ ^[A-Za-z0-9]{32,}$ ]] || pw="$(openssl rand -hex 24)"
  if [ "$dry" = 1 ]; then
    warn "Testmodus: MariaDB wird nicht installiert"
    tls="$data/mariadb-tls-test"
    mariadb_tls "$tls"
  else
    apt_install mariadb-server mariadb-client
    tls=/etc/mysql/nexoforge-tls
    mariadb_tls "$tls"
    install -d -m 0755 /etc/mysql/mariadb.conf.d
    cat > /etc/mysql/mariadb.conf.d/90-nexoforge.cnf <<'CNF'
# NexoraGamePanel: Kunden-Datenbanken auch für Gameserver und von außen erreichbar.
# Zugriff nur mit eigenem Benutzer pro Datenbank (legt das Panel an).
# Von außen nur verschlüsselt: die Konten dafür haben REQUIRE SSL (setzt das Panel).
[mysqld]
bind-address = 0.0.0.0
skip-name-resolve = ON
max_connections = 500
local-infile = 0
ssl_ca = /etc/mysql/nexoforge-tls/ca.crt
ssl_cert = /etc/mysql/nexoforge-tls/server.crt
ssl_key = /etc/mysql/nexoforge-tls/server.key
tls_version = TLSv1.2,TLSv1.3
CNF
    systemctl enable mariadb >/dev/null 2>&1 || true
    systemctl restart mariadb
    wait_for "MariaDB läuft" mariadb -u root -e 'SELECT 1'
    [ "$(mariadb -u root -N -B -e "SELECT @@have_ssl")" = YES ] || die "MariaDB hat TLS nicht aktiviert (siehe journalctl -u mariadb)"
    ok "MariaDB: Verbindungen von außen nur verschlüsselt (TLS)"
  fi
  # Verwaltungskonto des Panels: nur von den Panel-IPs; ältere Einträge (alte IP) entfernen.
  # Übers Netz nur mit TLS; ein Panel auf demselben Server (127.0.0.1) braucht es nicht.
  hosts="$(printf '%s' "$ips" | tr ',' '\n' | grep -v '^$' | sort -u)"
  sql=""
  for ip in $hosts; do
    local req="REQUIRE SSL"
    case "$ip" in 127.0.0.1|::1) req="REQUIRE NONE" ;; esac
    sql+="CREATE USER IF NOT EXISTS 'nexo_panel'@'$ip' IDENTIFIED BY '$pw';"
    sql+="ALTER USER 'nexo_panel'@'$ip' IDENTIFIED BY '$pw' $req;"
    sql+="GRANT ALL PRIVILEGES ON *.* TO 'nexo_panel'@'$ip' WITH GRANT OPTION;"
  done
  if [ "$dry" = 1 ]; then
    printf '  (Testmodus) Panel-Konto für: %s\n' "$(printf '%s' "$hosts" | paste -sd' ' -)"
  else
    local old
    old="$(mariadb -u root -N -B -e "SELECT Host FROM mysql.user WHERE User = 'nexo_panel'")"
    for ip in $old; do
      printf '%s\n' "$hosts" | grep -qxF "$ip" || sql+="DROP USER IF EXISTS 'nexo_panel'@'$ip';"
    done
    # Passwort über stdin statt Befehlszeile (sonst kurz in der Prozessliste sichtbar).
    printf '%s FLUSH PRIVILEGES;\n' "$sql" | mariadb -u root
    if command -v ufw >/dev/null && ufw status 2>/dev/null | grep -q 'Status: active'; then
      ufw allow 3306/tcp >/dev/null && ok "Firewall (ufw): Port 3306 (Datenbanken) freigegeben"
    fi
  fi
  local ver="test"
  [ "$dry" = 1 ] || ver="$(mariadb --version 2>/dev/null | head -1)"
  ( umask 077
    jq -n --arg pw "$pw" --arg ips "$ips" --arg v "$ver" --rawfile ca "$tls/ca.crt" \
      '{engine:"mysql", port:3306, username:"nexo_panel", password:$pw, panel_ips:($ips|split(",")|map(select(length>0))), version:$v, tls_ca:$ca}' > "$data/mariadb.json.new" )
  mv "$data/mariadb.json.new" "$data/mariadb.json"
  ok "MariaDB bereit (Port 3306) – das Panel trägt sie automatisch als Datenbank-Server dieses Nodes ein"
}

# Beim Update: MariaDB, die vor 0.1.16 eingerichtet wurde (ohne TLS), nachrüsten. Fehler brechen
# das Update nicht ab (Subshell) – die Datenbank läuft dann wie bisher weiter.
upgrade_mariadb_tls() {
  local data ips
  data="$( (set -a; . "$ETC/node.env" 2>/dev/null; set +a; printf '%s' "${NODE_DATA_ROOT:-/var/lib/nexoforge}") )"
  [ -f "$data/mariadb.json" ] || return 0
  [ -n "$(jq -r '.tls_ca // empty' "$data/mariadb.json" 2>/dev/null)" ] && return 0
  ips="$(jq -r '(.panel_ips // []) | join(",")' "$data/mariadb.json" 2>/dev/null)"
  [ -n "$ips" ] || { warn "MariaDB: Panel-Adresse unbekannt – bitte im Panel unter Nodes → Datenbank neu einrichten"; return 0; }
  ( setup_mariadb "$ips" ) || warn "MariaDB konnte nicht auf TLS umgestellt werden – bitte im Panel unter Nodes → Datenbank neu einrichten"
}

# Panel-IP aus dem Beitrittslink (für das Datenbank-Konto des Panels).
join_panel_ips() {
  local host
  host="$(printf '%s' "$JOIN" | sed -E 's#^https?://\[?([^]/:]+)\]?.*#\1#')"
  if [[ "$host" =~ ^[0-9.]+$ || "$host" =~ : ]]; then printf '%s' "$host"; return; fi
  getent ahosts "$host" 2>/dev/null | awk '{print $1}' | sort -u | paste -sd, -
}

ask_database() { # setzt WITH_DB=1/0
  [ -n "$WITH_DB" ] && return
  if [ ! -r /dev/tty ]; then WITH_DB=0; return; fi
  local a
  printf '  %sMariaDB für Kunden-Datenbanken auf diesem Node einrichten? [J/n]%s ' "$B" "$N" > /dev/tty
  IFS= read -r a < /dev/tty || a=n
  case "$(printf '%s' "$a" | tr 'A-Z' 'a-z')" in ""|j|ja|y|yes) WITH_DB=1 ;; *) WITH_DB=0 ;; esac
}

# -------------------------------------------------------------------- Node ---
install_local_node() {
  step "Gameserver-Node auf diesem Server einrichten"
  local tok
  tok="$(panel_cli join-token 2>/dev/null | tail -1)" || true
  [[ "$tok" =~ ^[A-Za-z0-9_-]{20,}$ ]] || die "Beitritts-Token für die lokale Node konnte nicht erzeugt werden."
  JOIN="http://127.0.0.1:8080/api/join/$tok"
  LOCAL_NODE=1
  install_node
}

install_node() {
  banner; step "NexoraGamePanel Node installieren"
  preflight
  cleanup_license_leftovers
  [ -f /sys/fs/cgroup/cgroup.controllers ] || die "cgroups v2 wird benötigt (Standard ab Debian 11 / Ubuntu 21.10)."
  if [ -n "$JOIN" ]; then
    [[ "$JOIN" =~ ^https?://[^[:space:]]+/api/join/[A-Za-z0-9_-]+$ ]] || die "Ungültiger Beitrittslink (bitte im Panel unter Nodes → 'Node hinzufügen' kopieren)."
    # Der Link überträgt das Node-Token: unverschlüsselt nur für lokale Tests.
    [[ "$JOIN" =~ ^https:// || "$JOIN" =~ ^http://(127\.0\.0\.1|localhost)[:/] ]] || die "Beitrittslink muss mit https:// beginnen (sonst ginge das Node-Token unverschlüsselt übers Netz)."
  fi

  step "Pakete installieren"
  apt_install ca-certificates curl openssl jq tar gzip zstd crun nftables iproute2 dbus apparmor
  ok "crun $(crun --version | head -1 | awk '{print $3}'), nftables, iproute2, AppArmor"

  step "Release laden"
  fetch_manifest
  install_component node

  step "Konfiguration"
  if [ ! -f "$ETC/node.env" ]; then
    install -d -m 0755 "$ETC"
    umask 077
    cat > "$ETC/node.env" <<EOF
# NexoraGamePanel Node – erzeugt am $(date -u +%Y-%m-%d) vom Installer
NODE_TOKEN=$(openssl rand -hex 32)
NODE_BIND=$([ "$LOCAL_NODE" = 1 ] && echo 127.0.0.1:8443 || echo 0.0.0.0:8443)
NODE_DATA_ROOT=/var/lib/nexoforge
NODE_TLS_DIR=$ETC/node-tls
NODE_NETWORK_MODE=bridge
NODE_SFTP_BIND=0.0.0.0:2022
# Optional: nur das Panel darf die Node-API nutzen, z. B. NODE_API_ALLOW=203.0.113.5
NODE_API_ALLOW=
RUST_LOG=info
EOF
    umask 022
    ok "$ETC/node.env angelegt"
  else
    ok "Bestehende Konfiguration $ETC/node.env wird weiterverwendet"
  fi

  # Kunden-Datenbanken direkt auf dem Node (vor dem Start, damit die Firewall Port 3306 kennt).
  local db_ips=""
  if [ "$LOCAL_NODE" = 1 ]; then db_ips="127.0.0.1"; elif [ -n "$PANEL_IP" ]; then db_ips="$PANEL_IP"; elif [ -n "$JOIN" ]; then db_ips="$(join_panel_ips)"; fi
  if [ -n "$db_ips" ]; then
    ask_database
    if [ "$WITH_DB" = 1 ]; then setup_mariadb "$db_ips"; fi
  elif [ "$WITH_DB" = 1 ]; then
    warn "MariaDB: Panel-Adresse unbekannt – später im Panel unter Nodes → „Datenbank“ einrichten (oder --panel-ip angeben)"
  fi

  cat > /etc/systemd/system/nexoforge-node.service <<EOF
[Unit]
Description=NexoraGamePanel Node
After=network-online.target dbus.service
Wants=network-online.target

[Service]
EnvironmentFile=$ETC/node.env
ExecStart=$BIN/nexo-node
Restart=always
RestartSec=3
LimitNOFILE=1048576
# Laufende Gameserver (eigene Shim-Units) bleiben bei Neustart/Update des Daemons erhalten.

[Install]
WantedBy=multi-user.target
EOF
  systemctl daemon-reload
  systemctl enable nexoforge-node >/dev/null 2>&1
  systemctl restart nexoforge-node
  wait_for "Node läuft (HTTPS)" curl -fsSk https://127.0.0.1:8443/health

  local token fp ip mem disk name
  token="$(grep '^NODE_TOKEN=' "$ETC/node.env" | cut -d= -f2)"
  fp="$(set -a; . "$ETC/node.env"; set +a; "$BIN/nexo-node" fingerprint 2>/dev/null)"
  ip="$(public_ipv4)"
  mem=$(( $(awk '/MemTotal/ {print $2}' /proc/meminfo) / 1024 * 9 / 10 ))
  disk=$(( $(df -Pm /var/lib | awk 'NR==2 {print $4}') * 9 / 10 ))
  name="$(hostname -s 2>/dev/null || echo node)"

  if command -v ufw >/dev/null && ufw status 2>/dev/null | grep -q 'Status: active'; then
    if [ "$LOCAL_NODE" = 1 ]; then
      ufw allow 2022/tcp >/dev/null && ok "Firewall (ufw): Port 2022 (SFTP) freigegeben – Spiel-Ports bitte ebenfalls freigeben"
    else
      ufw allow 8443/tcp >/dev/null && ufw allow 2022/tcp >/dev/null && ok "Firewall (ufw): Ports 8443 (Panel) und 2022 (SFTP) freigegeben – Spiel-Ports bitte ebenfalls freigeben"
    fi
  fi
  # Node auf dem Panel-Server: Node-API nur lokal (127.0.0.1), von außen gar nicht erreichbar.
  local node_url="https://$ip:8443"; [ "$LOCAL_NODE" = 1 ] && node_url="https://127.0.0.1:8443"

  if [ -n "$JOIN" ]; then
    step "Mit dem Panel verbinden"
    local body resp code
    body="$(jq -n --arg name "$name" --arg url "$node_url" --arg token "$token" --arg fp "$fp" --arg ip "$ip" \
      --argjson mem "$mem" --argjson disk "$disk" \
      '{name:$name, url:$url, token:$token, fingerprint:$fp, public_ip:$ip, memory_mb:$mem, disk_mb:$disk}')"
    code=$(curl -sS -o "$TMP/join.json" -w '%{http_code}' -H 'content-type: application/json' -H 'x-nexo-request: 1' -d "$body" "$JOIN") || code=000
    resp="$(jq -r '.name // .error // empty' "$TMP/join.json" 2>/dev/null || true)"
    if [ "$code" = 200 ]; then
      printf '\n%s%s Node „%s“ ist installiert und mit dem Panel verbunden!%s\n\n' "$G" "$B" "$resp" "$N"
      printf '  Im Panel unter Nodes → Ports noch die Spiel-Ports hinzufügen.\n'
      if [ "$LOCAL_NODE" = 1 ]; then
        printf '  Ports nach außen: 80/443 (Panel), 2022/tcp (SFTP), Spiel-Ports TCP+UDP für Spieler.\n\n'
        [ -n "$PANEL_SUMMARY" ] && printf '%s\n' "$PANEL_SUMMARY"
      else
        printf '  Ports: 8443/tcp (nur für das Panel), 2022/tcp (SFTP), Spiel-Ports TCP+UDP für Spieler.\n\n'
      fi
      return
    fi
    warn "Automatisches Verbinden fehlgeschlagen (HTTP $code): ${resp:-Panel nicht erreichbar}"
    warn "Der Node läuft – du kannst ihn im Panel manuell verbinden (Daten unten)."
  fi

  printf '\n%s%s Node ist installiert!%s Im Panel unter Nodes → „Manuell verbinden“ eintragen:\n\n' "$G" "$B" "$N"
  printf '  Daemon-URL:     https://%s:8443\n' "$ip"
  printf '  Daemon-Token:   %s\n' "$token"
  printf '  Fingerprint:    %s\n' "$fp"
  printf '  Öffentliche IP: %s\n\n' "$ip"
  printf '  Ports: 8443/tcp (nur für das Panel), 2022/tcp (SFTP), Spiel-Ports TCP+UDP für Spieler.\n\n'
}

# ------------------------------------------------------------------ Update ---
update() {
  banner; step "NexoraGamePanel aktualisieren"
  preflight
  # Nie zwei Updates gleichzeitig (Knopf im Panel + Node-Update + Befehl von Hand).
  exec 9>/run/nexoforge-update.lock
  flock -n 9 || die "Es läuft bereits ein Update."
  cleanup_license_leftovers
  local found=0
  fetch_manifest
  for comp in panel node; do
    [ -L "$PREFIX/$comp/current" ] || continue
    found=1
    local cur; cur="$(basename "$(readlink "$PREFIX/$comp/current")")"
    if [ "$cur" = "$RELEASE_VERSION" ]; then
      ok "$comp ist aktuell ($cur)"
      continue
    fi
    install_component "$comp"
    # Ab 0.1.15: Backups mit zstd (deutlich schneller) – auf älteren Nodes nachinstallieren.
    if [ "$comp" = node ] && ! command -v zstd >/dev/null; then apt_install zstd && ok "zstd installiert (schnellere Backups)"; fi
    # Ab 0.1.16: MariaDB des Nodes nur noch verschlüsselt von außen – ältere Einrichtungen nachrüsten.
    if [ "$comp" = node ]; then upgrade_mariadb_tls; fi
    systemctl restart "nexoforge-$comp"
    if [ "$comp" = panel ]; then
      wait_for "Panel läuft wieder" curl -fsS http://127.0.0.1:8080/api/health
    else
      wait_for "Node läuft wieder (Gameserver liefen durchgehend weiter)" curl -fsSk https://127.0.0.1:8443/health
    fi
    ok "$comp: $cur → $RELEASE_VERSION"
    if [ "$comp" = panel ] && [ -f "$PANEL_STATE/state/domain.json" ] && systemctl cat nexoforge-domain.service >/dev/null 2>&1; then
      # Webserver-Konfiguration mit der neuen Version neu schreiben (z. B. Sicherheits-Header).
      systemctl start nexoforge-domain.service && ok "Webserver-Konfiguration aktualisiert" || warn "Webserver-Konfiguration konnte nicht aktualisiert werden"
    fi
  done
  [ "$found" = 1 ] || die "Keine NexoraGamePanel-Installation gefunden."
  # Ältere Installationen bekommen den Helfer für Updates per Knopfdruck nachgerüstet.
  if [ -L "$PREFIX/panel/current" ] && [ ! -f /etc/systemd/system/nexoforge-update.path ]; then setup_updater; fi
  ok "Fertig – NexoraGamePanel ist auf Version $RELEASE_VERSION (nächstes Mal einfach: nexora-update)"
}

case "$MODE" in
  panel)
    if [ "$WITH_NODE" = 1 ] && { [ -z "$DOMAIN" ] || [ -z "$EMAIL" ]; }; then
      die "--node (Panel + Gameserver auf einem Server) braucht --domain und --email."
    fi
    install_panel
    if [ "$WITH_NODE" = 1 ]; then install_local_node; fi
    ;;
  node) install_node ;;
  update) update ;;
  mariadb)
    [ "${NEXO_MARIADB_DRYRUN:-0}" = 1 ] || preflight
    [ -n "$PANEL_IP" ] || die "--panel-ip <IP des Panels> angeben."
    exec 9>/run/nexoforge-mariadb.lock
    flock -n 9 || die "Die Einrichtung läuft bereits."
    setup_mariadb "$PANEL_IP"
    ;;
esac
