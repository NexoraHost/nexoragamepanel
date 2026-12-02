-- Schlafmodus entfernt: funktionierte nur bei Spielen mit abfragbarer Spielerzahl.
-- Beim nächsten Start schaltet das Panel ihn auf allen Nodes für alle Server ab (einmalig).
UPDATE panel_settings SET sleep_allowed = false;
ALTER TABLE panel_settings ADD COLUMN sleep_cleanup_done BOOLEAN NOT NULL DEFAULT false;
