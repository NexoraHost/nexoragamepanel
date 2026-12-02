-- Endgültiges Löschen, das nicht vollständig geklappt hat (z. B. Datenbank-Server oder externer
-- Speicher nicht erreichbar): Der Server bleibt im Papierkorb und wird stündlich erneut gelöscht,
-- unabhängig von der Frist – so bleiben keine Kundendaten unbemerkt irgendwo liegen.
ALTER TABLE servers_all ADD COLUMN purge_pending BOOLEAN NOT NULL DEFAULT false;

-- Server, die auf einer Node liegen, dem Panel aber unbekannt sind (z. B. nach dem Zurückspielen
-- einer älteren Panel-Sicherung). Sie werden erst nach der Papierkorb-Frist von der Node gelöscht,
-- damit ein Admin sie vorher noch bemerken kann.
CREATE TABLE node_orphans (
    node_id    UUID NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
    server_id  UUID NOT NULL,
    name       TEXT NOT NULL DEFAULT '',
    first_seen TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (node_id, server_id)
);
