-- Datei-Zwischenspeicher des Nodes (freigebbar) getrennt vom belegten RAM, in MB.
-- Belegt + Zwischenspeicher entspricht der RAM-Anzeige von Proxmox & Co.
ALTER TABLE node_usage ADD COLUMN mem_cache_mb INTEGER;
