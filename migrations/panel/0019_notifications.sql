-- Benachrichtigungen: jeder Benutzer wählt Kanäle (E-Mail, Discord) und Ereignisse, Server einzeln stumm.
CREATE TABLE notification_settings (
    user_id         UUID PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    email           BOOLEAN NOT NULL DEFAULT true,
    discord_url_enc TEXT,
    events          TEXT[] NOT NULL DEFAULT '{}',
    muted_servers   UUID[] NOT NULL DEFAULT '{}',
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT now()
);
