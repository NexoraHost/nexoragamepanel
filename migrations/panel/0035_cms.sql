-- CMS: eigene Seiten des Hosters aus Bausteinen (Entwurf + veröffentlichte Fassung) und Bilder dazu.
CREATE TABLE cms_pages (
    id            UUID PRIMARY KEY,
    tenant_id     UUID NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    slug          TEXT NOT NULL CHECK (slug ~ '^[a-z0-9][a-z0-9-]{0,62}$'),
    title         TEXT NOT NULL,
    icon          TEXT NOT NULL DEFAULT 'file-text',
    -- public = auch ohne Anmeldung, customers = nur angemeldete Kunden
    visibility    TEXT NOT NULL DEFAULT 'customers' CHECK (visibility IN ('public', 'customers')),
    in_menu       BOOLEAN NOT NULL DEFAULT true,
    on_login      BOOLEAN NOT NULL DEFAULT false,
    sort          INTEGER NOT NULL DEFAULT 0,
    draft         JSONB NOT NULL DEFAULT '[]',
    published     JSONB,
    published_at  TIMESTAMPTZ,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (tenant_id, slug)
);
CREATE TABLE cms_assets (
    id            UUID PRIMARY KEY,
    tenant_id     UUID NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    name          TEXT NOT NULL DEFAULT '',
    content_type  TEXT NOT NULL,
    data          BYTEA NOT NULL,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX cms_assets_tenant ON cms_assets (tenant_id, created_at DESC);
