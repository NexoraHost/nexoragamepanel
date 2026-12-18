-- Auto-Update-Schalter bei Gems ohne eigene AUTO_UPDATE-Variable (Minecraft, Rust, Factorio …):
-- interne Einstellung statt Server-Variable. NULL = nie umgeschaltet (Standard: an).
ALTER TABLE servers_all ADD COLUMN auto_update BOOLEAN;
DROP VIEW servers;
CREATE VIEW servers AS SELECT * FROM servers_all WHERE deleted_at IS NULL;

-- Aufräumen: Bisher landete AUTO_UPDATE beim Umschalten auch bei diesen Gems in den Variablen und
-- blockierte dann Startparameter/Versionswechsel („unbekannte Variable“). Stellung übernehmen,
-- Variable entfernen. Gems, die AUTO_UPDATE selbst definieren (Steam-Spiele), bleiben unverändert.
UPDATE servers_all s
SET auto_update = lower(trim(s.env->>'AUTO_UPDATE')) NOT IN ('0', 'false'),
    env = s.env - 'AUTO_UPDATE'
FROM templates t
WHERE t.id = s.template_id
  AND s.env ? 'AUTO_UPDATE'
  AND NOT EXISTS (
    SELECT 1 FROM jsonb_array_elements(COALESCE(t.data->'variables', '[]'::jsonb)) v
    WHERE v->>'env' = 'AUTO_UPDATE'
  );
