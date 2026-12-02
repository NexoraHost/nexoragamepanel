-- Datenschutz (DSGVO): Aufbewahrungsfristen, Altlasten entfernen.
ALTER TABLE panel_settings
    -- Aktivitätsprotokoll nach so vielen Tagen löschen.
    ADD COLUMN audit_days INTEGER NOT NULL DEFAULT 180,
    -- IP-Adressen im Protokoll schon nach so vielen Tagen entfernen (Datensparsamkeit).
    ADD COLUMN ip_days    INTEGER NOT NULL DEFAULT 30;
-- Alte, nie genutzte Klartext-Spalte (2FA nutzt totp_secret_enc, verschlüsselt).
ALTER TABLE users DROP COLUMN IF EXISTS totp_secret;
CREATE INDEX IF NOT EXISTS audit_log_created_idx ON audit_log (created_at);
