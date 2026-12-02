-- CPU-Klassen: Nodes nach Prozessortakt einteilen (Standard / Performance / High-End) und
-- Gameserver passend zuweisen. Abschaltbar in den Einstellungen.

-- Vom Node erkannt (aktualisiert bei jeder Live-Abfrage).
ALTER TABLE nodes ADD COLUMN cpu_model TEXT NOT NULL DEFAULT '';
ALTER TABLE nodes ADD COLUMN cpu_mhz INTEGER NOT NULL DEFAULT 0;
-- NULL = automatisch nach Takt, sonst vom Admin festgelegt.
ALTER TABLE nodes ADD COLUMN cpu_class TEXT CHECK (cpu_class IN ('standard', 'performance', 'highend'));

-- Gebuchte Klasse eines Servers (z. B. aus dem Shop); NULL = beliebig.
ALTER TABLE servers ADD COLUMN cpu_class TEXT CHECK (cpu_class IN ('standard', 'performance', 'highend'));

ALTER TABLE panel_settings ADD COLUMN cpu_classes BOOLEAN NOT NULL DEFAULT true;
-- Takt-Grenzen (MHz): ab mid → Performance, ab high → High-End.
ALTER TABLE panel_settings ADD COLUMN cpu_mid_mhz INTEGER NOT NULL DEFAULT 3500;
ALTER TABLE panel_settings ADD COLUMN cpu_high_mhz INTEGER NOT NULL DEFAULT 4500;
-- Ist die gebuchte Klasse voll: auf eine stärkere ausweichen statt abzulehnen.
ALTER TABLE panel_settings ADD COLUMN cpu_upgrade BOOLEAN NOT NULL DEFAULT false;
