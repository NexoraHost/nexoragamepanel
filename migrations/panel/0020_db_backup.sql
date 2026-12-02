-- Automatisches Backup der Panel-Datenbank (lokal + externer Speicher, falls eingerichtet).
ALTER TABLE panel_settings
    ADD COLUMN dbbackup_enabled    BOOLEAN NOT NULL DEFAULT true,
    ADD COLUMN dbbackup_hour       INT NOT NULL DEFAULT 3 CHECK (dbbackup_hour BETWEEN 0 AND 23),
    ADD COLUMN dbbackup_keep       INT NOT NULL DEFAULT 7 CHECK (dbbackup_keep BETWEEN 1 AND 90),
    ADD COLUMN dbbackup_last_at    TIMESTAMPTZ,
    ADD COLUMN dbbackup_last_error TEXT;
