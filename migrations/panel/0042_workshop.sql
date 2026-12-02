-- Steam Workshop: Workshop-Mods stehen in server_addons (source = 'workshop'). Für die Suche im
-- Workshop braucht das Panel einen Steam-Web-API-Schlüssel des Hosters (optional).
ALTER TABLE panel_settings ADD COLUMN steam_key_enc TEXT;
