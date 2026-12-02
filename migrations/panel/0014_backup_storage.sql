-- Externer Backup-Speicher (S3-kompatibel). Zugangsdaten kennt nur das Panel.
CREATE TABLE backup_storage (
    tenant_id   UUID PRIMARY KEY REFERENCES tenants(id) ON DELETE CASCADE,
    endpoint    TEXT NOT NULL,
    region      TEXT NOT NULL,
    bucket      TEXT NOT NULL,
    prefix      TEXT NOT NULL DEFAULT '',
    access_key  TEXT NOT NULL,
    secret_enc  TEXT NOT NULL,
    path_style  BOOLEAN NOT NULL DEFAULT true,
    -- lokale Kopie auf dem Node behalten (schnelles Wiederherstellen) oder nur extern
    keep_local  BOOLEAN NOT NULL DEFAULT true,
    enabled     BOOLEAN NOT NULL DEFAULT true,
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);

ALTER TABLE backups
    -- none | pending | uploading | ok | failed
    ADD COLUMN remote_state TEXT NOT NULL DEFAULT 'none' CHECK (remote_state IN ('none', 'pending', 'uploading', 'ok', 'failed')),
    ADD COLUMN remote_key   TEXT,
    ADD COLUMN upload_id    TEXT,
    ADD COLUMN remote_error TEXT,
    -- liegt (noch) auf dem Node
    ADD COLUMN local        BOOLEAN NOT NULL DEFAULT true;
