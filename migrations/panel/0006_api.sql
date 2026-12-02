-- API für Webseiten/Shops (Pakete Pro/Headless): Schlüssel, Login-Links, Webhooks, Einstellungen.

CREATE TABLE api_keys (
    id            UUID PRIMARY KEY,
    tenant_id     UUID NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    name          TEXT NOT NULL,
    -- Anfang des Schlüssels zur Anzeige; gespeichert wird nur der SHA-256.
    prefix        TEXT NOT NULL,
    key_hash      TEXT NOT NULL UNIQUE,
    read_only     BOOLEAN NOT NULL DEFAULT false,
    allowed_ips   TEXT[] NOT NULL DEFAULT '{}',
    created_by    UUID REFERENCES users(id) ON DELETE SET NULL,
    last_used_at  TIMESTAMPTZ,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX api_keys_tenant_idx ON api_keys(tenant_id);

-- Einmalige Login-Links („Zum Panel“-Button auf der Webseite).
CREATE TABLE sso_tokens (
    token_hash  TEXT PRIMARY KEY,
    user_id     UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    redirect_to TEXT NOT NULL DEFAULT '/',
    expires_at  TIMESTAMPTZ NOT NULL,
    used_at     TIMESTAMPTZ
);

CREATE TABLE webhooks (
    id          UUID PRIMARY KEY,
    tenant_id   UUID NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    url         TEXT NOT NULL,
    secret_enc  TEXT NOT NULL,
    events      TEXT[] NOT NULL DEFAULT '{}',
    enabled     BOOLEAN NOT NULL DEFAULT true,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE webhook_deliveries (
    id              BIGSERIAL PRIMARY KEY,
    webhook_id      UUID NOT NULL REFERENCES webhooks(id) ON DELETE CASCADE,
    event           TEXT NOT NULL,
    payload         JSONB NOT NULL,
    attempts        INTEGER NOT NULL DEFAULT 0,
    status          INTEGER,
    last_error      TEXT,
    next_attempt_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    delivered_at    TIMESTAMPTZ,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX webhook_deliveries_due_idx ON webhook_deliveries(next_attempt_at) WHERE delivered_at IS NULL;

CREATE TABLE panel_settings (
    tenant_id       UUID PRIMARY KEY REFERENCES tenants(id) ON DELETE CASCADE,
    -- Headless: Kunden melden sich nicht im Panel an, alles läuft über die Webseite.
    customer_login  BOOLEAN NOT NULL DEFAULT true
);

-- Verknüpfung mit Shop/Webseite (z. B. Kunden- oder Bestellnummer).
ALTER TABLE users ADD COLUMN external_id TEXT;
ALTER TABLE servers ADD COLUMN external_id TEXT;
CREATE UNIQUE INDEX users_external_idx ON users(tenant_id, external_id) WHERE external_id IS NOT NULL;
CREATE UNIQUE INDEX servers_external_idx ON servers(tenant_id, external_id) WHERE external_id IS NOT NULL;

-- Eigenes SFTP-Passwort pro Server (Headless: Kunden kennen kein Panel-Passwort).
ALTER TABLE servers ADD COLUMN sftp_password_hash TEXT;
