-- Kernfunktionen des Panels: Sessions, Nodes, Vorlagen, Ports, Server.

-- Der Node-Token wird verschlüsselt gespeichert (das Panel muss ihn zum Aufruf kennen).
ALTER TABLE nodes DROP COLUMN fqdn;
ALTER TABLE nodes DROP COLUMN token_hash;
ALTER TABLE nodes ADD COLUMN url TEXT NOT NULL DEFAULT '';
ALTER TABLE nodes ADD COLUMN token_enc TEXT NOT NULL DEFAULT '';
ALTER TABLE nodes ADD COLUMN public_ip TEXT NOT NULL DEFAULT '0.0.0.0';
ALTER TABLE nodes ADD COLUMN maintenance BOOLEAN NOT NULL DEFAULT false;
ALTER TABLE nodes ALTER COLUMN url DROP DEFAULT;
ALTER TABLE nodes ALTER COLUMN token_enc DROP DEFAULT;
CREATE UNIQUE INDEX nodes_tenant_name_idx ON nodes(tenant_id, lower(name));

ALTER TABLE users ADD COLUMN disabled BOOLEAN NOT NULL DEFAULT false;
ALTER TABLE users ADD COLUMN last_login_at TIMESTAMPTZ;

CREATE TABLE sessions (
    -- SHA-256 des Session-Tokens; der Token selbst liegt nur im Cookie.
    id          TEXT PRIMARY KEY,
    user_id     UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    ip          TEXT,
    user_agent  TEXT,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_seen_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at  TIMESTAMPTZ NOT NULL
);
CREATE INDEX sessions_user_idx ON sessions(user_id);

CREATE TABLE templates (
    id          UUID PRIMARY KEY,
    tenant_id   UUID NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    name        TEXT NOT NULL,
    category    TEXT NOT NULL DEFAULT 'Allgemein',
    data        JSONB NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX templates_tenant_idx ON templates(tenant_id);

CREATE TABLE servers (
    id           UUID PRIMARY KEY,
    tenant_id    UUID NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    owner_id     UUID NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
    node_id      UUID NOT NULL REFERENCES nodes(id) ON DELETE RESTRICT,
    template_id  UUID REFERENCES templates(id) ON DELETE SET NULL,
    name         TEXT NOT NULL,
    description  TEXT NOT NULL DEFAULT '',
    image        TEXT NOT NULL,
    env          JSONB NOT NULL DEFAULT '{}',
    memory_mb    BIGINT NOT NULL,
    cpu_percent  INTEGER NOT NULL DEFAULT 0,
    disk_mb      BIGINT NOT NULL DEFAULT 0,
    suspended    BOOLEAN NOT NULL DEFAULT false,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX servers_tenant_idx ON servers(tenant_id);
CREATE INDEX servers_owner_idx ON servers(owner_id);
CREATE INDEX servers_node_idx ON servers(node_id);

CREATE TABLE allocations (
    id         UUID PRIMARY KEY,
    node_id    UUID NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
    ip         TEXT NOT NULL,
    port       INTEGER NOT NULL CHECK (port BETWEEN 1 AND 65535),
    server_id  UUID REFERENCES servers(id) ON DELETE SET NULL,
    is_primary BOOLEAN NOT NULL DEFAULT false,
    UNIQUE (node_id, ip, port)
);
CREATE INDEX allocations_free_idx ON allocations(node_id) WHERE server_id IS NULL;
CREATE INDEX allocations_server_idx ON allocations(server_id);

CREATE TABLE audit_log (
    id          BIGSERIAL PRIMARY KEY,
    tenant_id   UUID NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    user_id     UUID REFERENCES users(id) ON DELETE SET NULL,
    server_id   UUID REFERENCES servers(id) ON DELETE SET NULL,
    action      TEXT NOT NULL,
    details     JSONB NOT NULL DEFAULT '{}',
    ip          TEXT,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX audit_log_server_idx ON audit_log(server_id, created_at DESC);
