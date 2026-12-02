-- Plugin-/Mod-Installer: installierte Erweiterungen pro Server und CurseForge-Schlüssel des Hosters.
CREATE TABLE server_addons (
    id           UUID PRIMARY KEY,
    server_id    UUID NOT NULL REFERENCES servers(id) ON DELETE CASCADE,
    -- modrinth | hangar | curseforge
    source       TEXT NOT NULL,
    project_id   TEXT NOT NULL,
    name         TEXT NOT NULL,
    version_id   TEXT NOT NULL,
    version_name TEXT NOT NULL,
    filename     TEXT NOT NULL,
    folder       TEXT NOT NULL,
    loader       TEXT NOT NULL,
    game_version TEXT NOT NULL DEFAULT '',
    installed_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (server_id, source, project_id)
);

ALTER TABLE panel_settings ADD COLUMN curseforge_key_enc TEXT;
