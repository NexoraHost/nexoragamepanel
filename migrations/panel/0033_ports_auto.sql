-- Ports automatisch vergeben: neue Nodes bekommen einen Block, knappe Nodes werden nachgefüllt.
ALTER TABLE panel_settings ADD COLUMN ports_auto BOOLEAN NOT NULL DEFAULT true;
ALTER TABLE panel_settings ADD COLUMN ports_from INTEGER NOT NULL DEFAULT 25565;
ALTER TABLE panel_settings ADD COLUMN ports_to INTEGER NOT NULL DEFAULT 26565;
ALTER TABLE panel_settings ADD COLUMN ports_block INTEGER NOT NULL DEFAULT 100;
-- Bestehende Installationen, die ihre Ports schon von Hand pflegen, bleiben bei „von Hand“.
INSERT INTO panel_settings (tenant_id, ports_auto)
SELECT DISTINCT n.tenant_id, false FROM nodes n WHERE EXISTS (SELECT 1 FROM allocations a WHERE a.node_id = n.id)
ON CONFLICT (tenant_id) DO UPDATE SET ports_auto = false;
