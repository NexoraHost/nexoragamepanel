-- Server aufteilen: Ein Kunde teilt die Ressourcen seines Servers (RAM, CPU, Speicher, Backups,
-- Datenbanken) selbst auf weitere Server auf. Das Paket ist die Summe aus Hauptserver und
-- Unterservern; `split_limit` legt fest, wie viele Unterserver erlaubt sind (0 = aus).
ALTER TABLE servers_all ADD COLUMN parent_id UUID REFERENCES servers_all(id) ON DELETE SET NULL;
ALTER TABLE servers_all ADD COLUMN split_limit INT NOT NULL DEFAULT 0 CHECK (split_limit BETWEEN 0 AND 50);
CREATE INDEX servers_all_parent ON servers_all (parent_id) WHERE parent_id IS NOT NULL;

-- Die Sicht übernimmt neue Spalten nicht von selbst (siehe 0028).
DROP VIEW servers;
CREATE VIEW servers AS SELECT * FROM servers_all WHERE deleted_at IS NULL;
