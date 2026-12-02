-- Gesundheitsübersicht: weitere Messwerte der Nodes (alle 5 Minuten).
ALTER TABLE node_usage
    ADD COLUMN cpu_percent   REAL,
    ADD COLUMN disk_used_mb  BIGINT,
    ADD COLUMN disk_total_mb BIGINT,
    -- Zählerstände der Netzwerkschnittstelle; Durchsatz = Differenz zweier Messungen.
    ADD COLUMN net_rx_bytes  BIGINT,
    ADD COLUMN net_tx_bytes  BIGINT;
