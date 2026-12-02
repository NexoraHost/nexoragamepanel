-- Fingerprint des selbst erzeugten Node-Zertifikats (Pinning). NULL nur bei http:// (Entwicklung).
ALTER TABLE nodes ADD COLUMN tls_fingerprint TEXT;

-- Zeitpunkt der letzten erfolgreichen Lizenzprüfung beim Lizenzserver.
ALTER TABLE license_state ADD COLUMN last_check_at TIMESTAMPTZ;
