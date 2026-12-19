-- Ein Port gehört auf einem Node immer nur einem Server. Bisher galt die Eindeutigkeit nur für
-- (Node, IP, Port): Derselbe Port als „0.0.0.0“ (alle Adressen) und als öffentliche IP konnte
-- zweimal im Vorrat stehen und an zwei Server gehen – einer davon war dann unerreichbar.
-- Diese Sperre prüft bei jeder Zuweisung, auch wenn zwei Bestellungen gleichzeitig kommen
-- (Sperre je Node bis zum Ende der Transaktion).
CREATE FUNCTION allocations_no_conflict() RETURNS trigger AS $$
BEGIN
    IF NEW.server_id IS NULL THEN
        RETURN NEW;
    END IF;
    PERFORM pg_advisory_xact_lock(hashtext('allocations:' || NEW.node_id::text));
    IF EXISTS (
        SELECT 1 FROM allocations b
        WHERE b.node_id = NEW.node_id AND b.port = NEW.port AND b.id <> NEW.id
          AND b.server_id IS NOT NULL AND b.server_id <> NEW.server_id
          AND (b.ip = NEW.ip OR b.ip IN ('0.0.0.0', '', '::') OR NEW.ip IN ('0.0.0.0', '', '::'))
    ) THEN
        RAISE EXCEPTION 'Port % ist auf diesem Node schon an einen anderen Server vergeben', NEW.port
            USING ERRCODE = 'NXPRT';
    END IF;
    RETURN NEW;
END
$$ LANGUAGE plpgsql;

CREATE TRIGGER allocations_no_conflict BEFORE INSERT OR UPDATE OF server_id, node_id, ip, port ON allocations
    FOR EACH ROW EXECUTE FUNCTION allocations_no_conflict();
