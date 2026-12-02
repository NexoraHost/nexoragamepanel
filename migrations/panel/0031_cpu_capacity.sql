-- CPU bei der Platzierung berücksichtigen (nicht nur RAM).
-- Kerne je Node (vom Node gemeldet, alle 5 Minuten aktualisiert).
ALTER TABLE nodes ADD COLUMN cpu_cores INTEGER NOT NULL DEFAULT 0;
-- Wie viel CPU (Summe der Server-Limits) höchstens vergeben werden darf, in % der Kerne × 100.
ALTER TABLE panel_settings ADD COLUMN cpu_overbook_max INTEGER NOT NULL DEFAULT 300;
-- Ab dieser echten CPU-Last (Mittel der letzten 30 Minuten) bekommt ein Node keine neuen Server.
ALTER TABLE panel_settings ADD COLUMN cpu_load_limit INTEGER NOT NULL DEFAULT 85;
