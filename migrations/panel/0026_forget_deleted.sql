-- DSGVO: Namen/E-Mails bereits gelöschter Benutzer aus alten Protokolleinträgen entfernen.
UPDATE audit_log SET details = details - 'username' - 'email' - 'name'
WHERE (details ? 'user' AND NOT EXISTS (SELECT 1 FROM users u WHERE u.id::text = audit_log.details->>'user'))
   OR (details ? 'user_id' AND NOT EXISTS (SELECT 1 FROM users u WHERE u.id::text = audit_log.details->>'user_id'));
UPDATE audit_log SET ip = NULL, details = details - 'ip' - 'username' - 'email' - 'user_agent' WHERE user_id IS NULL AND (details ? 'ip' OR ip IS NOT NULL) AND action IN ('auth.login', 'user.register');
