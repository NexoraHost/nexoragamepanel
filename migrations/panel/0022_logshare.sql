-- Geteilte Konsolen-Logs (Link 7 Tage gültig, IP-/E-Mail-Adressen entfernt). id = SHA-256 des Tokens.
CREATE TABLE log_shares (
    id         TEXT PRIMARY KEY,
    server_id  UUID NOT NULL REFERENCES servers(id) ON DELETE CASCADE,
    created_by UUID REFERENCES users(id) ON DELETE SET NULL,
    content    TEXT NOT NULL,
    expires_at TIMESTAMPTZ NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
