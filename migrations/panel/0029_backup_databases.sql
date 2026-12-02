-- Datenbanken werden bei jedem Backup mitgesichert (verschlüsselte Abzüge, Format NXBK1).
-- Die Zugangsdaten werden mitgespeichert (Passwort verschlüsselt), damit eine inzwischen
-- gelöschte Datenbank beim Wiederherstellen mit denselben Daten neu angelegt werden kann.
CREATE TABLE backup_databases (
    id           UUID PRIMARY KEY,
    backup_id    UUID NOT NULL REFERENCES backups(id) ON DELETE CASCADE,
    server_id    UUID NOT NULL,
    database_id  UUID,
    host_id      UUID NOT NULL,
    engine       TEXT NOT NULL,
    label        TEXT NOT NULL,
    db_name      TEXT NOT NULL,
    username     TEXT NOT NULL,
    password_enc TEXT NOT NULL,
    remote       TEXT NOT NULL,
    -- running | ok | failed
    state        TEXT NOT NULL DEFAULT 'running',
    error        TEXT,
    size_bytes   BIGINT NOT NULL DEFAULT 0,
    local        BOOLEAN NOT NULL DEFAULT false,
    remote_key   TEXT,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX backup_databases_backup ON backup_databases (backup_id);
CREATE INDEX backup_databases_server ON backup_databases (server_id);
