-- Bekannte Anmeldeorte der Admins (Hash aus Browser + Netz): neue Orte lösen eine Warn-Mail aus.
CREATE TABLE IF NOT EXISTS known_logins (
    user_id     UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    fingerprint TEXT NOT NULL,
    last_seen   TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, fingerprint)
);
CREATE INDEX IF NOT EXISTS known_logins_seen_idx ON known_logins (last_seen);
