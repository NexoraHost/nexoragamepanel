-- Node-Verlauf: Gesundheitsseite (letzte 20 Minuten aller Nodes) und Löschen alter Werte.
CREATE INDEX IF NOT EXISTS node_usage_at_idx ON node_usage (at);
