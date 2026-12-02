-- Papierkorb: gelöschte Server bleiben eine einstellbare Frist lang wiederherstellbar
-- (Dateien, Backups, Datenbanken und Ports bleiben bis dahin erhalten).
--
-- „servers“ ist ab jetzt eine Sicht auf „servers_all“ ohne gelöschte Server. Alle Abfragen des
-- Panels (Kunden-, Admin- und Hintergrundaufgaben) sehen Server im Papierkorb damit
-- automatisch nicht mehr. Die Sicht ist automatisch beschreibbar (INSERT/UPDATE/DELETE).
--
-- WICHTIG für spätere Migrationen: Spalten an „servers_all“ ändern, danach die Sicht neu
-- anlegen (DROP VIEW servers; CREATE VIEW servers AS …), und Fremdschlüssel auf
-- „servers_all(id)“ setzen.
ALTER TABLE servers ADD COLUMN deleted_at TIMESTAMPTZ;
ALTER TABLE servers ADD COLUMN deleted_by UUID REFERENCES users(id) ON DELETE SET NULL;
ALTER TABLE servers RENAME TO servers_all;
CREATE VIEW servers AS SELECT * FROM servers_all WHERE deleted_at IS NULL;
CREATE INDEX servers_all_deleted_idx ON servers_all (deleted_at) WHERE deleted_at IS NOT NULL;

-- Tage im Papierkorb, 0 = sofort endgültig löschen.
ALTER TABLE panel_settings ADD COLUMN trash_days INT NOT NULL DEFAULT 14;
