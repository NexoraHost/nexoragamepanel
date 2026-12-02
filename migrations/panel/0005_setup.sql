-- Web-Einrichtungsassistent und Node-Beitritt per Einmal-Link.

CREATE TABLE setup_state (
    id             SMALLINT PRIMARY KEY DEFAULT 1 CHECK (id = 1),
    completed      BOOLEAN NOT NULL DEFAULT false,
    -- SHA-256 des Einrichtungscodes (der Code selbst steht nur im Terminal).
    code_hash      TEXT,
    code_created_at TIMESTAMPTZ,
    domain         TEXT,
    email          TEXT,
    completed_at   TIMESTAMPTZ
);
-- Bestehende Installationen (mit Admin) gelten als eingerichtet.
INSERT INTO setup_state (id, completed) VALUES (1, EXISTS (SELECT 1 FROM users WHERE is_admin));

CREATE TABLE node_join_tokens (
    token_hash  TEXT PRIMARY KEY,
    tenant_id   UUID NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    created_by  UUID REFERENCES users(id) ON DELETE SET NULL,
    expires_at  TIMESTAMPTZ NOT NULL,
    used_at     TIMESTAMPTZ,
    node_id     UUID REFERENCES nodes(id) ON DELETE SET NULL
);
