-- Herkunft eines Gems: selbst erstellt/hochgeladen (gem) oder aus einem Pterodactyl-/Pelican-Egg importiert.
ALTER TABLE templates ADD COLUMN source TEXT NOT NULL DEFAULT 'gem';
ALTER TABLE templates ADD COLUMN source_format TEXT;
