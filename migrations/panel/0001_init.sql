-- Grundschema des Panels. Mandantenfähig von Anfang an (SaaS + Self-hosted).

CREATE TABLE tenants (
    id          UUID PRIMARY KEY,
    name        TEXT NOT NULL,
    slug        TEXT NOT NULL UNIQUE,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE users (
    id             UUID PRIMARY KEY,
    tenant_id      UUID NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    email          TEXT NOT NULL,
    username       TEXT NOT NULL,
    password_hash  TEXT NOT NULL,
    is_admin       BOOLEAN NOT NULL DEFAULT false,
    totp_secret    TEXT,
    created_at     TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (tenant_id, email),
    UNIQUE (tenant_id, username)
);

CREATE TABLE nodes (
    id           UUID PRIMARY KEY,
    tenant_id    UUID NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    name         TEXT NOT NULL,
    fqdn         TEXT NOT NULL,
    token_hash   TEXT NOT NULL,
    memory_mb    BIGINT NOT NULL,
    disk_mb      BIGINT NOT NULL,
    last_seen_at TIMESTAMPTZ,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX nodes_tenant_idx ON nodes(tenant_id);

-- Lokaler Zustand der Lizenz (nur Self-hosted relevant).
CREATE TABLE license_state (
    id           SMALLINT PRIMARY KEY DEFAULT 1 CHECK (id = 1),
    license_key  TEXT,
    instance_id  UUID NOT NULL,
    token        TEXT,
    updated_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);
