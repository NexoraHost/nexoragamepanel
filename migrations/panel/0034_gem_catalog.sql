-- Aus dem NexoForge-Gem-Katalog übernommene Gems: Kennung und Version (für „Update verfügbar“).
ALTER TABLE templates ADD COLUMN catalog_slug TEXT;
ALTER TABLE templates ADD COLUMN catalog_version INT;
CREATE UNIQUE INDEX templates_catalog_slug ON templates (tenant_id, catalog_slug) WHERE catalog_slug IS NOT NULL;
