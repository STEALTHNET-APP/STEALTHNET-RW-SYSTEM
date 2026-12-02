CREATE FUNCTION support_live_inserted() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    payload text;
BEGIN
    FOR payload IN
        SELECT json_agg(json_build_array(r.id, r.client_id, 'new') ORDER BY r.id)::text
        FROM (SELECT id, client_id, (row_number() OVER (ORDER BY id) - 1) / 100 AS part FROM live_new) r
        GROUP BY r.part
    LOOP
        PERFORM pg_notify('sn_support_' || to_hex(hashtext(TG_TABLE_SCHEMA::text)), payload);
    END LOOP;
    RETURN NULL;
EXCEPTION WHEN OTHERS THEN
    RAISE WARNING 'support live: %', SQLERRM;
    RETURN NULL;
END;
$$;

CREATE FUNCTION support_live_updated() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    payload text;
BEGIN
    FOR payload IN
        WITH changed AS (
            SELECT n.id, n.client_id,
                   CASE WHEN n.last_message_id IS DISTINCT FROM o.last_message_id THEN 'message'
                        WHEN n.status IS DISTINCT FROM o.status THEN 'status'
                        ELSE 'state' END AS kind
            FROM live_new n JOIN live_old o ON o.id = n.id
            WHERE n.last_message_id IS DISTINCT FROM o.last_message_id
               OR n.status IS DISTINCT FROM o.status
               OR n.last_author IS DISTINCT FROM o.last_author
               OR n.ai_state IS DISTINCT FROM o.ai_state
               OR n.ai_reason IS DISTINCT FROM o.ai_reason
               OR n.subject IS DISTINCT FROM o.subject
               OR n.client_id IS DISTINCT FROM o.client_id
            UNION ALL
            SELECT o.id, o.client_id, 'deleted'
            FROM live_new n JOIN live_old o ON o.id = n.id
            WHERE n.client_id IS DISTINCT FROM o.client_id
        )
        SELECT json_agg(json_build_array(c.id, c.client_id, c.kind) ORDER BY c.id)::text
        FROM (SELECT changed.*, (row_number() OVER (ORDER BY changed.id) - 1) / 100 AS part FROM changed) c
        GROUP BY c.part
    LOOP
        PERFORM pg_notify('sn_support_' || to_hex(hashtext(TG_TABLE_SCHEMA::text)), payload);
    END LOOP;
    RETURN NULL;
EXCEPTION WHEN OTHERS THEN
    RAISE WARNING 'support live: %', SQLERRM;
    RETURN NULL;
END;
$$;

CREATE FUNCTION support_live_deleted() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    payload text;
BEGIN
    FOR payload IN
        SELECT json_agg(json_build_array(r.id, r.client_id, 'deleted') ORDER BY r.id)::text
        FROM (SELECT id, client_id, (row_number() OVER (ORDER BY id) - 1) / 100 AS part FROM live_old) r
        GROUP BY r.part
    LOOP
        PERFORM pg_notify('sn_support_' || to_hex(hashtext(TG_TABLE_SCHEMA::text)), payload);
    END LOOP;
    RETURN NULL;
EXCEPTION WHEN OTHERS THEN
    RAISE WARNING 'support live: %', SQLERRM;
    RETURN NULL;
END;
$$;

CREATE TRIGGER tickets_live_insert AFTER INSERT ON tickets
    REFERENCING NEW TABLE AS live_new
    FOR EACH STATEMENT EXECUTE FUNCTION support_live_inserted();

CREATE TRIGGER tickets_live_update AFTER UPDATE ON tickets
    REFERENCING OLD TABLE AS live_old NEW TABLE AS live_new
    FOR EACH STATEMENT EXECUTE FUNCTION support_live_updated();

CREATE TRIGGER tickets_live_delete AFTER DELETE ON tickets
    REFERENCING OLD TABLE AS live_old
    FOR EACH STATEMENT EXECUTE FUNCTION support_live_deleted();
