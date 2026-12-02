-- Umzug aus Pterodactyl/Pelican: was schon übernommen wurde (erneutes Ausführen überspringt es).
CREATE TABLE migration_items (
    tenant_id  UUID NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    -- egg | user | server
    kind       TEXT NOT NULL,
    foreign_id TEXT NOT NULL,
    local_id   UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (tenant_id, kind, foreign_id)
);
