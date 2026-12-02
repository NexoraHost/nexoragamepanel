-- Backup-Speicher pro Server, Zwei-Faktor-Anmeldung, E-Mail, Passwort vergessen.

-- Gesamtgröße aller Backups eines Servers in MB (0 = unbegrenzt).
ALTER TABLE servers ADD COLUMN backup_size_mb BIGINT NOT NULL DEFAULT 0 CHECK (backup_size_mb >= 0);

-- Zwei-Faktor-Anmeldung (TOTP, z. B. Google Authenticator, Aegis, 1Password).
ALTER TABLE users
    ADD COLUMN totp_secret_enc TEXT,
    ADD COLUMN totp_enabled    BOOLEAN NOT NULL DEFAULT false,
    -- SHA-256 der noch unbenutzten Wiederherstellungscodes
    ADD COLUMN totp_recovery   TEXT[] NOT NULL DEFAULT '{}',
    -- zuletzt akzeptierter Zeitschritt (jeder Code nur einmal)
    ADD COLUMN totp_last_step  BIGINT NOT NULL DEFAULT 0;

-- Zweiter Schritt der Anmeldung (Passwort ok, Code fehlt noch). id = SHA-256 des Tickets.
CREATE TABLE login_challenges (
    id         TEXT PRIMARY KEY,
    user_id    UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    attempts   INT NOT NULL DEFAULT 0,
    expires_at TIMESTAMPTZ NOT NULL
);

-- Passwort vergessen / Passwort festlegen (z. B. nach Umzug). id = SHA-256 des Tokens.
CREATE TABLE password_resets (
    id         TEXT PRIMARY KEY,
    user_id    UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    expires_at TIMESTAMPTZ NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

ALTER TABLE panel_settings ADD COLUMN require_2fa_admin BOOLEAN NOT NULL DEFAULT false;

-- Versand von E-Mails (Passwort vergessen, Einladungen, Hinweise).
CREATE TABLE mail_settings (
    tenant_id    UUID PRIMARY KEY REFERENCES tenants(id) ON DELETE CASCADE,
    host         TEXT NOT NULL,
    port         INT NOT NULL CHECK (port BETWEEN 1 AND 65535),
    -- starttls | tls | none
    security     TEXT NOT NULL CHECK (security IN ('starttls', 'tls', 'none')),
    username     TEXT NOT NULL DEFAULT '',
    password_enc TEXT,
    from_address TEXT NOT NULL,
    from_name    TEXT NOT NULL DEFAULT '',
    updated_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);
