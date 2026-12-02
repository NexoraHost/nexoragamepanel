-- Individuelles Erscheinungsbild pro Betreiber (Mandant).
CREATE TABLE branding (
    tenant_id   UUID PRIMARY KEY REFERENCES tenants(id) ON DELETE CASCADE,
    settings    JSONB NOT NULL DEFAULT '{}',
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Hochgeladene Bilder (Logo, Favicon, Login-Hintergrund); klein, daher direkt in der DB.
CREATE TABLE branding_assets (
    tenant_id     UUID NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    kind          TEXT NOT NULL CHECK (kind IN ('logo', 'favicon', 'background')),
    content_type  TEXT NOT NULL,
    data          BYTEA NOT NULL,
    updated_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (tenant_id, kind)
);
