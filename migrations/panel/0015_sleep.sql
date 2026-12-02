-- Schlafmodus: leere Server schlafen und starten beim ersten Verbindungsversuch.
ALTER TABLE panel_settings
    ADD COLUMN sleep_allowed BOOLEAN NOT NULL DEFAULT true,
    ADD COLUMN sleep_minutes INT NOT NULL DEFAULT 15 CHECK (sleep_minutes BETWEEN 5 AND 1440),
    -- für neue/unveränderte Server standardmäßig an?
    ADD COLUMN sleep_default BOOLEAN NOT NULL DEFAULT false;

-- NULL = Standard des Hosters
ALTER TABLE servers ADD COLUMN sleep_enabled BOOLEAN;
