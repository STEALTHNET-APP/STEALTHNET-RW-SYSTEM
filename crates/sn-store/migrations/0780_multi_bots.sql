CREATE TABLE IF NOT EXISTS multi_bots (
    bot_id bigint PRIMARY KEY CHECK (bot_id > 0),
    name text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 60),
    username text,
    enabled boolean NOT NULL DEFAULT true,
    status jsonb NOT NULL DEFAULT '{"state":"starting"}'::jsonb,
    last_error text,
    created_by bigint REFERENCES admins (id) ON DELETE SET NULL,
    updated_by bigint REFERENCES admins (id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS multi_bots_enabled_idx ON multi_bots (bot_id) WHERE enabled;

DROP TRIGGER IF EXISTS multi_bots_touch ON multi_bots;
CREATE TRIGGER multi_bots_touch BEFORE UPDATE ON multi_bots
    FOR EACH ROW EXECUTE FUNCTION touch_updated_at();

ALTER TABLE client_sessions ADD COLUMN IF NOT EXISTS bot_id bigint CHECK (bot_id > 0);

CREATE INDEX IF NOT EXISTS client_sessions_bot_id_idx
    ON client_sessions (bot_id) WHERE bot_id IS NOT NULL;

CREATE TABLE IF NOT EXISTS multi_bot_dialogs (
    bot_id bigint NOT NULL REFERENCES multi_bots (bot_id) ON DELETE CASCADE,
    chat_id bigint NOT NULL,
    state jsonb NOT NULL,
    expires_at timestamptz NOT NULL,
    PRIMARY KEY (bot_id, chat_id)
);

CREATE INDEX IF NOT EXISTS multi_bot_dialogs_expiry_idx ON multi_bot_dialogs (expires_at);

CREATE TABLE IF NOT EXISTS multi_bot_broadcast_delivery (
    broadcast_id bigint NOT NULL,
    client_id bigint NOT NULL,
    channel text NOT NULL DEFAULT 'bot' CHECK (channel = 'bot'),
    bot_id bigint NOT NULL CHECK (bot_id > 0),
    state text NOT NULL DEFAULT 'pending'
        CHECK (state IN ('pending', 'sending', 'sent', 'blocked', 'failed', 'unknown', 'skipped')),
    error text,
    updated_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (broadcast_id, client_id, bot_id),
    FOREIGN KEY (broadcast_id, channel, client_id)
        REFERENCES broadcast_recipients (broadcast_id, channel, client_id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS multi_bot_broadcast_delivery_status_idx
    ON multi_bot_broadcast_delivery (broadcast_id, bot_id, state);

CREATE OR REPLACE FUNCTION multi_bot_broadcast_close_children() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    UPDATE multi_bot_broadcast_delivery
    SET state = CASE WHEN state = 'sending' THEN 'unknown' ELSE 'skipped' END,
        error = CASE WHEN state = 'sending' THEN 'Доставка не подтверждена' ELSE 'Очередь завершена' END,
        updated_at = now()
    WHERE broadcast_id = NEW.broadcast_id AND client_id = NEW.client_id
      AND state IN ('pending', 'sending');
    RETURN NEW;
END;
$$;

DROP TRIGGER IF EXISTS multi_bot_broadcast_close_children_trigger ON broadcast_recipients;
CREATE TRIGGER multi_bot_broadcast_close_children_trigger
    AFTER UPDATE OF state ON broadcast_recipients
    FOR EACH ROW
    WHEN (OLD.state IS DISTINCT FROM NEW.state AND NEW.channel = 'bot'
          AND NEW.state IN ('sent', 'failed', 'blocked', 'skipped'))
    EXECUTE FUNCTION multi_bot_broadcast_close_children();

CREATE TABLE IF NOT EXISTS client_bots (
    client_id bigint NOT NULL REFERENCES clients (id) ON DELETE CASCADE,
    bot_id bigint NOT NULL CHECK (bot_id > 0),
    seen_at timestamptz NOT NULL DEFAULT now(),
    unreachable boolean NOT NULL DEFAULT false,
    PRIMARY KEY (client_id, bot_id)
);

CREATE INDEX IF NOT EXISTS client_bots_bot_idx ON client_bots (bot_id);

INSERT INTO client_bots (client_id, bot_id, seen_at, unreachable)
SELECT i.client_id,
       b.bot_id,
       now() - make_interval(secs => b.age::double precision),
       COALESCE(jsonb_typeof(i.meta -> 'bot_unreachable_ids') = 'array'
                AND i.meta -> 'bot_unreachable_ids' @> to_jsonb(b.bot_id), false)
FROM client_identities i
CROSS JOIN LATERAL (
    SELECT x.bot_id, max(x.pos) OVER () - x.pos AS age
    FROM (
        SELECT e.value::bigint AS bot_id, max(e.ord) AS pos
        FROM jsonb_array_elements_text(
                 CASE WHEN jsonb_typeof(i.meta -> 'bot_ids') = 'array'
                      THEN i.meta -> 'bot_ids' ELSE '[]'::jsonb END
             ) WITH ORDINALITY AS e (value, ord)
        WHERE e.value ~ '^[1-9][0-9]{0,17}$'
        GROUP BY e.value::bigint
    ) x
) b
WHERE i.kind = 'telegram' AND jsonb_typeof(i.meta -> 'bot_ids') = 'array'
ON CONFLICT (client_id, bot_id) DO NOTHING;
