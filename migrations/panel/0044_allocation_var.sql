-- Wofür ein Zusatzport des Servers da ist: Name der Port-Variable des Gems (z. B. RELIABLE_PORT).
-- NULL = Hauptport oder vom Kunden gebuchter Zusatzport.
ALTER TABLE allocations ADD COLUMN var TEXT;

-- Wechselt der Server eines Ports (frei, neu vergeben, Umzug), gilt die alte Zuordnung nicht mehr.
CREATE FUNCTION allocations_clear_var() RETURNS trigger AS $$
BEGIN
    IF NEW.server_id IS DISTINCT FROM OLD.server_id AND NEW.var IS NOT DISTINCT FROM OLD.var THEN
        NEW.var := NULL;
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER allocations_clear_var BEFORE UPDATE ON allocations
    FOR EACH ROW EXECUTE FUNCTION allocations_clear_var();
