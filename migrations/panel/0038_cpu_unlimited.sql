-- CPU-Limit 0 heißt „unbegrenzt“: ein solcher Server kann den ganzen Node auslasten.
-- Standardmäßig gesperrt; Admins können es bewusst erlauben.
ALTER TABLE panel_settings ADD COLUMN cpu_allow_unlimited BOOLEAN NOT NULL DEFAULT false;
-- Ersatzwert, wenn ein Server ohne CPU-Limit übernommen wird (Pterodactyl-Umzug), in % (100 = 1 Kern).
ALTER TABLE panel_settings ADD COLUMN cpu_default_percent INTEGER NOT NULL DEFAULT 200;
