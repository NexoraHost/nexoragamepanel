-- Webseiten, auf denen die Bausteine (Konsole, Dateimanager) eingebettet werden dürfen (CORS).
ALTER TABLE panel_settings ADD COLUMN embed_origins TEXT[] NOT NULL DEFAULT '{}';
