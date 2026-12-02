-- MariaDB auf den Nodes: Verbindungen übers Netz nur verschlüsselt.
-- tls_ca: CA-Zertifikat des Datenbank-Servers (PEM) – das Panel prüft damit das Zertifikat.
--         Gesetzt = Kunden-Konten für Zugriffe von außen haben REQUIRE SSL.
-- internal_host: MySQL-Host-Muster des internen Netzes der Gameserver auf demselben Node
--         (z. B. 10.88.0.0/255.255.0.0) – von dort zusätzlich ein Konto ohne TLS-Pflicht.
ALTER TABLE database_hosts ADD COLUMN tls_ca TEXT;
ALTER TABLE database_hosts ADD COLUMN internal_host TEXT;
