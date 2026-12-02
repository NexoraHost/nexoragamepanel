-- Gem-Gesundheit: Ergebnisse von Installationen und Starts pro Katalog-Gem und Tag. Nur Zähler –
-- keine Server, Kunden oder Logs. Wird an den Lizenzserver gemeldet (bemerkt kaputte Gems nach Spiele-Updates).
CREATE TABLE gem_health (
    slug          TEXT NOT NULL,
    version       INT NOT NULL,
    day           DATE NOT NULL DEFAULT current_date,
    install_ok    INT NOT NULL DEFAULT 0,
    install_fail  INT NOT NULL DEFAULT 0,
    start_ok      INT NOT NULL DEFAULT 0,
    start_fail    INT NOT NULL DEFAULT 0,
    start_timeout INT NOT NULL DEFAULT 0,
    crash         INT NOT NULL DEFAULT 0,
    PRIMARY KEY (slug, version, day)
);
