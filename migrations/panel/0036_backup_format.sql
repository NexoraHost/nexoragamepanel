-- Kompression der Backups: zstd (ab 0.1.15, deutlich schneller) oder gzip (ältere Backups).
ALTER TABLE backups ADD COLUMN format TEXT NOT NULL DEFAULT 'gzip' CHECK (format IN ('gzip', 'zstd'));
