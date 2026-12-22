CREATE TABLE client_first_bots (
    client_id bigint PRIMARY KEY,
    bot_id bigint NOT NULL CHECK (bot_id >= 0),
    recorded boolean NOT NULL DEFAULT true
);

CREATE INDEX client_first_bots_extra_idx ON client_first_bots (bot_id) WHERE bot_id > 0;

CREATE TABLE multi_bot_removed (
    bot_id bigint PRIMARY KEY,
    name text NOT NULL,
    username text,
    removed_at timestamptz NOT NULL DEFAULT now()
);

INSERT INTO multi_bot_removed (bot_id, name, removed_at)
SELECT DISTINCT ON (a.entity_id) a.entity_id, COALESCE(NULLIF(a.details ->> 'name', ''), 'Бот ' || a.entity_id), a.created_at
FROM audit_log a
WHERE a.entity_kind = 'multi_bot' AND a.action = 'multi_bot.deleted' AND a.entity_id > 0
  AND NOT EXISTS (SELECT 1 FROM multi_bots b WHERE b.bot_id = a.entity_id)
ORDER BY a.entity_id, a.id DESC;

WITH seen AS MATERIALIZED (
    SELECT client_id, min(bot_id) AS bot_id, count(*) AS bots FROM client_bots GROUP BY client_id
), extra AS MATERIALIZED (
    SELECT LEAST(
        (SELECT min(created_at) FROM multi_bots),
        (SELECT min(created_at) FROM audit_log WHERE entity_kind = 'multi_bot'),
        (SELECT min(seen_at) FROM client_bots HAVING count(DISTINCT bot_id) > 1)
    ) AS since
)
INSERT INTO client_first_bots (client_id, bot_id, recorded)
SELECT c.id, CASE WHEN extra.since IS NULL OR c.created_at < extra.since THEN 0 ELSE seen.bot_id END, false
FROM clients c
CROSS JOIN extra
LEFT JOIN seen ON seen.client_id = c.id
WHERE c.registration_source IN ('bot', 'miniapp')
  AND (extra.since IS NULL OR c.created_at < extra.since OR seen.bots = 1);

ALTER TABLE client_first_bots
    ADD CONSTRAINT client_first_bots_client_fkey FOREIGN KEY (client_id) REFERENCES clients (id) ON DELETE CASCADE;
