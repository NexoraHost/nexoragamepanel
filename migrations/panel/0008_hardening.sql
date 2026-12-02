-- Härtung + Leistung (Sicherheits- und Performance-Prüfung November 2026).

-- Lizenz: späteste je gesehene Uhrzeit (Schutz gegen Zurückstellen der Systemuhr).
ALTER TABLE license_state ADD COLUMN IF NOT EXISTS max_seen_at TIMESTAMPTZ;

-- Benutzername/E-Mail ohne Rücksicht auf Groß-/Kleinschreibung eindeutig (Anmeldung ist es auch)
-- und schnell auffindbar (Login, SFTP-Anmeldung).
CREATE UNIQUE INDEX IF NOT EXISTS users_tenant_lower_username ON users (tenant_id, lower(username));
CREATE UNIQUE INDEX IF NOT EXISTS users_tenant_lower_email ON users (tenant_id, lower(email));

-- Fremdschlüssel, die beim Löschen sonst ganze Tabellen durchsuchen.
CREATE INDEX IF NOT EXISTS webhook_deliveries_hook ON webhook_deliveries (webhook_id, id DESC);
CREATE INDEX IF NOT EXISTS audit_log_user ON audit_log (user_id);
CREATE INDEX IF NOT EXISTS sso_tokens_user ON sso_tokens (user_id);
CREATE INDEX IF NOT EXISTS sessions_expires ON sessions (expires_at);
CREATE INDEX IF NOT EXISTS servers_tenant_created ON servers (tenant_id, created_at DESC);
CREATE INDEX IF NOT EXISTS servers_owner ON servers (tenant_id, owner_id);
CREATE INDEX IF NOT EXISTS servers_node ON servers (node_id);
