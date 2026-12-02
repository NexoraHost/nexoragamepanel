-- Aufräumjobs bei vielen Servern: Löschen alter Messwerte/Zustellungen ohne Durchsuchen der ganzen Tabelle.
CREATE INDEX IF NOT EXISTS server_usage_at_idx ON server_usage (at);
CREATE INDEX IF NOT EXISTS webhook_deliveries_created_idx ON webhook_deliveries (created_at);
-- Nur Protokolleinträge, bei denen die IP noch entfernt werden muss (bereits bereinigte fallen heraus).
CREATE INDEX IF NOT EXISTS audit_log_ip_pending_idx ON audit_log (created_at)
    WHERE ip IS NOT NULL OR details ? 'ip' OR details ? 'user_agent';
