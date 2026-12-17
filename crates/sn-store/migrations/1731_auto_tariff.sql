ALTER TABLE broadcasts ADD COLUMN rule_part integer NOT NULL DEFAULT 0 CHECK (rule_part >= 0);
DROP INDEX broadcasts_rule_day_key;
CREATE UNIQUE INDEX broadcasts_rule_day_key
    ON broadcasts (rule_id, rule_day, rule_version, rule_locale, rule_part) WHERE rule_id IS NOT NULL;

CREATE TABLE auto_broadcast_tariffs (
    broadcast_id bigint NOT NULL REFERENCES broadcasts (id) ON DELETE CASCADE,
    client_id bigint NOT NULL REFERENCES clients (id) ON DELETE CASCADE,
    subscription_id bigint REFERENCES subscriptions (id) ON DELETE SET NULL,
    title text NOT NULL CHECK (btrim(title) <> ''),
    code_broadcast_id bigint REFERENCES broadcasts (id) ON DELETE CASCADE,
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (broadcast_id, client_id)
);
CREATE INDEX auto_broadcast_tariffs_client_idx ON auto_broadcast_tariffs (client_id);
CREATE INDEX auto_broadcast_tariffs_subscription_idx ON auto_broadcast_tariffs (subscription_id)
    WHERE subscription_id IS NOT NULL;
CREATE INDEX auto_broadcast_tariffs_code_idx ON auto_broadcast_tariffs (code_broadcast_id, client_id)
    WHERE code_broadcast_id IS NOT NULL;
