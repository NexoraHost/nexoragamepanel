-- Backups im externen Speicher werden verschlüsselt hochgeladen (Format NXBK1).
-- Ältere Uploads bleiben unverschlüsselt lesbar.
ALTER TABLE backups ADD COLUMN remote_encrypted BOOLEAN NOT NULL DEFAULT false;
