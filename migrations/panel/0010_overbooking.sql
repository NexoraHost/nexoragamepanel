-- Überbuchung + Verteilung der Server auf die Nodes.

-- Wie viel RAM eines Nodes vergeben werden darf, in Prozent (100 = keine Überbuchung).
ALTER TABLE nodes ADD COLUMN overbook_percent INTEGER NOT NULL DEFAULT 100 CHECK (overbook_percent BETWEEN 100 AND 400);
-- Letzte automatische Änderung (Erhöhungen höchstens einmal pro Tag).
ALTER TABLE nodes ADD COLUMN overbook_changed_at TIMESTAMPTZ;

-- Verteilung: 'fill' = nacheinander auffüllen, 'balance' = ausgleichend (gleiche Belegung).
ALTER TABLE panel_settings ADD COLUMN placement TEXT NOT NULL DEFAULT 'balance' CHECK (placement IN ('fill', 'balance'));
-- Überbuchung automatisch anhand der echten Auslastung anpassen (zwischen 100 % und overbook_max).
ALTER TABLE panel_settings ADD COLUMN overbook_auto BOOLEAN NOT NULL DEFAULT false;
ALTER TABLE panel_settings ADD COLUMN overbook_max INTEGER NOT NULL DEFAULT 150 CHECK (overbook_max BETWEEN 100 AND 400);
-- Ziel: so viel echter RAM-Verbrauch (in % des Hosts), wenn der Node voll gebucht ist.
ALTER TABLE panel_settings ADD COLUMN overbook_target INTEGER NOT NULL DEFAULT 75 CHECK (overbook_target BETWEEN 30 AND 95);

-- Messwerte der Nodes (alle 5 Minuten, 14 Tage aufbewahrt).
CREATE TABLE node_usage (
    node_id      UUID NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
    at           TIMESTAMPTZ NOT NULL DEFAULT now(),
    mem_used_mb  INTEGER NOT NULL,
    mem_total_mb INTEGER NOT NULL,
    booked_mb    BIGINT NOT NULL,
    -- Last der letzten Minute je Kern in Prozent.
    load_percent REAL NOT NULL,
    PRIMARY KEY (node_id, at)
);
