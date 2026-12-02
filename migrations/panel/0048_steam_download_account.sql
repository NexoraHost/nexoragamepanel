-- Steam-Konto des Hosters nur für Downloads (z. B. Arma 3: kostenloses Konto reicht, anonym geht nicht).
-- Passwort verschlüsselt (wie Node-Tokens); der Node holt es nur für die Installation.
ALTER TABLE panel_settings ADD COLUMN steam_user TEXT, ADD COLUMN steam_pass_enc TEXT;
