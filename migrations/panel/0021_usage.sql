-- Verlauf pro Server (alle 5 Minuten, 8 Tage) und Upgrade-Link des Hosters.
CREATE TABLE server_usage (
    server_id  UUID NOT NULL REFERENCES servers(id) ON DELETE CASCADE,
    at         TIMESTAMPTZ NOT NULL,
    mem_mb     INT NOT NULL,
    cpu        REAL NOT NULL,
    disk_mb    INT NOT NULL,
    PRIMARY KEY (server_id, at)
);
-- {server_id} und {external_id} werden ersetzt, z. B. https://shop.example.com/upgrade?vertrag={external_id}
ALTER TABLE panel_settings ADD COLUMN upgrade_url TEXT;
