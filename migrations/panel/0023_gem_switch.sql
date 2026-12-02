-- Kunden dürfen selbst auf dieses Gem wechseln (Hoster entscheidet pro Gem).
ALTER TABLE templates ADD COLUMN customer_selectable BOOLEAN NOT NULL DEFAULT false;
