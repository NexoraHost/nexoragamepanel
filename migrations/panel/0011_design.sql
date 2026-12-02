-- Mehr Gestaltung: Spiel-Symbole je Vorlage, weitere Logos und Ankündigungen für Kunden.

-- Weitere Bilder: Logo für helle Darstellung, kleines Symbol, Login-Logo, Startseiten-Banner.
ALTER TABLE branding_assets DROP CONSTRAINT IF EXISTS branding_assets_kind_check;
ALTER TABLE branding_assets ADD CONSTRAINT branding_assets_kind_check
    CHECK (kind IN ('logo', 'logo_light', 'icon', 'login_logo', 'welcome', 'favicon', 'background'));

-- Symbol einer Vorlage: 'builtin:<name>:<#farbe>' (mitgelieferte Symbole) oder
-- 'upload:<version>' (eigenes Bild in template_icons). NULL = Standardsymbol.
ALTER TABLE templates ADD COLUMN icon TEXT;

CREATE TABLE template_icons (
    template_id  UUID PRIMARY KEY REFERENCES templates(id) ON DELETE CASCADE,
    tenant_id    UUID NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    content_type TEXT NOT NULL,
    data         BYTEA NOT NULL,
    updated_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Ankündigungen (Wartung, Neuigkeiten) als Banner im Panel.
CREATE TABLE announcements (
    id         UUID PRIMARY KEY,
    tenant_id  UUID NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    title      TEXT NOT NULL,
    body       TEXT NOT NULL DEFAULT '',
    -- info | success | warning | maintenance
    level      TEXT NOT NULL DEFAULT 'info' CHECK (level IN ('info', 'success', 'warning', 'maintenance')),
    -- all | customers | admins
    audience   TEXT NOT NULL DEFAULT 'all' CHECK (audience IN ('all', 'customers', 'admins')),
    starts_at  TIMESTAMPTZ,
    ends_at    TIMESTAMPTZ,
    -- Kunden dürfen das Banner wegklicken (Wartungshinweise z. B. nicht).
    dismissible BOOLEAN NOT NULL DEFAULT true,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX announcements_tenant ON announcements (tenant_id, created_at DESC);

-- Vorhandene Vorlagen einmalig mit passenden Standardsymbolen versehen (wie beim Import).
UPDATE templates SET icon = CASE
    WHEN lower(name) ~ '(minecraft|paper|spigot|bukkit|forge|fabric|bungee|velocity|purpur|sponge|bedrock|nukkit|pocketmine)' THEN 'builtin:pickaxe:#4ade80'
    WHEN lower(name) ~ 'rust' THEN 'builtin:axe:#f97316'
    WHEN lower(name) ~ '(^| )ark' THEN 'builtin:mountain:#a3e635'
    WHEN lower(name) ~ '(valheim|conan|mordhau|chivalry)' THEN 'builtin:swords:#60a5fa'
    WHEN lower(name) ~ '(counter|cs2|csgo|insurgency|squad|arma)' THEN 'builtin:crosshair:#facc15'
    WHEN lower(name) ~ '(7 days|dayz|zomboid|unturned|scum)' THEN 'builtin:skull:#f87171'
    WHEN lower(name) ~ '(terraria|starbound|core keeper|stardew)' THEN 'builtin:trees:#34d399'
    WHEN lower(name) ~ '(factorio|satisfactory|space engineers)' THEN 'builtin:factory:#fb923c'
    WHEN lower(name) ~ 'palworld' THEN 'builtin:ghost:#c084fc'
    WHEN lower(name) ~ '(garry|gmod)' THEN 'builtin:cog:#38bdf8'
    WHEN lower(name) ~ '(fivem|redm|gta|beamng|assetto)' THEN 'builtin:car:#f472b6'
    WHEN lower(name) ~ '(teamspeak|mumble)' THEN 'builtin:radio:#94a3b8'
    ELSE NULL END
WHERE icon IS NULL;
