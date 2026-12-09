CREATE TABLE IF NOT EXISTS support_claims (
    ticket_id bigint PRIMARY KEY REFERENCES tickets (id) ON DELETE CASCADE,
    admin_id bigint NOT NULL REFERENCES admins (id) ON DELETE CASCADE,
    claimed_at timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS support_claims_admin_idx ON support_claims (admin_id);

CREATE TABLE IF NOT EXISTS support_sla_alerts (
    ticket_id bigint PRIMARY KEY REFERENCES tickets (id) ON DELETE CASCADE,
    waiting_message_id bigint NOT NULL,
    alerted boolean NOT NULL DEFAULT false,
    marked_at timestamptz NOT NULL DEFAULT now()
);

CREATE FUNCTION support_claims_live() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    payload text;
BEGIN
    FOR payload IN
        SELECT json_agg(json_build_array(r.id, r.client_id, 'state') ORDER BY r.id)::text
        FROM (SELECT t.id, t.client_id, (row_number() OVER (ORDER BY t.id) - 1) / 100 AS part
              FROM tickets t WHERE t.id IN (SELECT ticket_id FROM live_rows)) r
        GROUP BY r.part
    LOOP
        PERFORM pg_notify('sn_support_' || to_hex(hashtext(TG_TABLE_SCHEMA::text)), payload);
    END LOOP;
    RETURN NULL;
EXCEPTION WHEN OTHERS THEN
    RAISE WARNING 'support claims live: %', SQLERRM;
    RETURN NULL;
END;
$$;

CREATE TRIGGER support_claims_live_insert AFTER INSERT ON support_claims
    REFERENCING NEW TABLE AS live_rows
    FOR EACH STATEMENT EXECUTE FUNCTION support_claims_live();

CREATE TRIGGER support_claims_live_update AFTER UPDATE ON support_claims
    REFERENCING NEW TABLE AS live_rows
    FOR EACH STATEMENT EXECUTE FUNCTION support_claims_live();

CREATE TRIGGER support_claims_live_delete AFTER DELETE ON support_claims
    REFERENCING OLD TABLE AS live_rows
    FOR EACH STATEMENT EXECUTE FUNCTION support_claims_live();
