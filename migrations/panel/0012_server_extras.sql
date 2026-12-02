-- Unterbenutzer, Backups, Zeitpläne und Datenbanken pro Server.

-- Unterbenutzer: weitere Konten mit ausgewählten Rechten auf einem Server.
-- Rechte: console, power, files, backups, schedules, databases, settings
CREATE TABLE server_users (
    server_id   UUID NOT NULL REFERENCES servers(id) ON DELETE CASCADE,
    user_id     UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    permissions TEXT[] NOT NULL DEFAULT '{}',
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (server_id, user_id)
);
CREATE INDEX server_users_user ON server_users (user_id);

-- Einladungen per Link (kein Nachschlagen fremder Konten möglich). id = SHA-256 des Tokens.
CREATE TABLE server_invites (
    id          TEXT PRIMARY KEY,
    server_id   UUID NOT NULL REFERENCES servers(id) ON DELETE CASCADE,
    created_by  UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    permissions TEXT[] NOT NULL,
    note        TEXT NOT NULL DEFAULT '',
    expires_at  TIMESTAMPTZ NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX server_invites_server ON server_invites (server_id);

-- Wie viele Backups/Datenbanken ein Server haben darf (Paket des Hosters).
ALTER TABLE servers
    ADD COLUMN backup_limit   INT NOT NULL DEFAULT 3 CHECK (backup_limit BETWEEN 0 AND 1000),
    ADD COLUMN database_limit INT NOT NULL DEFAULT 1 CHECK (database_limit BETWEEN 0 AND 1000);

CREATE TABLE backups (
    id          UUID PRIMARY KEY,
    server_id   UUID NOT NULL REFERENCES servers(id) ON DELETE CASCADE,
    name        TEXT NOT NULL,
    -- running | ok | failed
    state       TEXT NOT NULL DEFAULT 'running' CHECK (state IN ('running', 'ok', 'failed')),
    size_bytes  BIGINT NOT NULL DEFAULT 0,
    error       TEXT,
    -- automatisch (Zeitplan, vor Versionswechsel) – wird bei vollem Limit zuerst ersetzt
    automatic   BOOLEAN NOT NULL DEFAULT false,
    -- gesperrt = wird nie automatisch gelöscht
    locked      BOOLEAN NOT NULL DEFAULT false,
    ignore      TEXT[] NOT NULL DEFAULT '{}',
    created_by  UUID REFERENCES users(id) ON DELETE SET NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    finished_at TIMESTAMPTZ
);
CREATE INDEX backups_server ON backups (server_id, created_at);

-- Zeitpläne: Cron-Ausdruck (Minute Stunde Tag Monat Wochentag) + Aufgaben nacheinander.
CREATE TABLE schedules (
    id          UUID PRIMARY KEY,
    server_id   UUID NOT NULL REFERENCES servers(id) ON DELETE CASCADE,
    name        TEXT NOT NULL,
    cron        TEXT NOT NULL,
    enabled     BOOLEAN NOT NULL DEFAULT true,
    -- nur ausführen, wenn der Server läuft
    only_online BOOLEAN NOT NULL DEFAULT false,
    -- [{ "action": "command"|"power"|"backup", "payload": "...", "delay_secs": 0 }]
    tasks       JSONB NOT NULL DEFAULT '[]',
    next_run    TIMESTAMPTZ,
    last_run    TIMESTAMPTZ,
    last_result TEXT,
    running     BOOLEAN NOT NULL DEFAULT false,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX schedules_due ON schedules (next_run) WHERE enabled;

-- Datenbank-Server des Hosters (MySQL/MariaDB, PostgreSQL, MongoDB).
CREATE TABLE database_hosts (
    id            UUID PRIMARY KEY,
    tenant_id     UUID NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    name          TEXT NOT NULL,
    engine        TEXT NOT NULL CHECK (engine IN ('mysql', 'postgres', 'mongodb')),
    -- Verbindung des Panels (Verwaltungskonto)
    host          TEXT NOT NULL,
    port          INT NOT NULL CHECK (port BETWEEN 1 AND 65535),
    username      TEXT NOT NULL,
    password_enc  TEXT NOT NULL,
    -- Adresse, die Kunden angezeigt wird
    public_host   TEXT NOT NULL,
    public_port   INT NOT NULL CHECK (public_port BETWEEN 1 AND 65535),
    -- z. B. phpMyAdmin / Adminer
    web_url       TEXT,
    -- 0 = unbegrenzt
    max_databases INT NOT NULL DEFAULT 0,
    -- bevorzugt für Server auf diesem Node
    node_id       UUID REFERENCES nodes(id) ON DELETE SET NULL,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE server_databases (
    id           UUID PRIMARY KEY,
    server_id    UUID NOT NULL REFERENCES servers(id) ON DELETE CASCADE,
    host_id      UUID NOT NULL REFERENCES database_hosts(id) ON DELETE RESTRICT,
    label        TEXT NOT NULL,
    db_name      TEXT NOT NULL,
    username     TEXT NOT NULL,
    password_enc TEXT NOT NULL,
    -- erlaubte Herkunft (MySQL-Host-Muster), '%' = überall
    remote       TEXT NOT NULL DEFAULT '%',
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (host_id, db_name),
    UNIQUE (host_id, username)
);
CREATE INDEX server_databases_server ON server_databases (server_id);
