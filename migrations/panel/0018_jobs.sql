-- Länger laufende Aufträge (Umzug, Import, Modpack) überleben einen Neustart des Panels.
CREATE TABLE jobs (
    id         UUID PRIMARY KEY,
    tenant_id  UUID NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    -- transfer | migrate | modpack
    kind       TEXT NOT NULL,
    server_id  UUID REFERENCES servers(id) ON DELETE SET NULL,
    -- running | ok | failed
    state      TEXT NOT NULL DEFAULT 'running',
    step       TEXT NOT NULL DEFAULT '',
    error      TEXT,
    -- Fortschritt/Zustand zum Weitermachen bzw. sauberen Zurücksetzen
    data       JSONB NOT NULL DEFAULT '{}',
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX jobs_lookup ON jobs (tenant_id, kind, server_id, created_at DESC);

-- Zeitpläne: unterbrochene Aufgabenfolge nach einem Neustart fortsetzen.
ALTER TABLE schedules ADD COLUMN resume_task INT, ADD COLUMN resume_at TIMESTAMPTZ;
