ALTER TABLE node_quota_rules
    ADD COLUMN IF NOT EXISTS sell boolean NOT NULL DEFAULT false,
    ADD COLUMN IF NOT EXISTS show_client boolean NOT NULL DEFAULT false,
    ADD COLUMN IF NOT EXISTS early_percent integer CHECK (early_percent BETWEEN 1 AND 99),
    ADD COLUMN IF NOT EXISTS early_message text,
    ADD COLUMN IF NOT EXISTS early_message_en text;

ALTER TABLE node_quota_counters
    ADD COLUMN IF NOT EXISTS early_at timestamptz;

CREATE TABLE IF NOT EXISTS node_quota_orders (
    order_id bigint NOT NULL REFERENCES orders (id),
    rule_id bigint NOT NULL REFERENCES node_quota_rules (id),
    subscription_id bigint NOT NULL REFERENCES subscriptions (id) ON DELETE CASCADE,
    bytes bigint NOT NULL CHECK (bytes > 0),
    applied_at timestamptz NOT NULL,
    settled_at timestamptz,
    revoked_at timestamptz,
    PRIMARY KEY (order_id, rule_id)
);
CREATE INDEX IF NOT EXISTS node_quota_orders_subscription_idx ON node_quota_orders (subscription_id);
CREATE INDEX IF NOT EXISTS node_quota_orders_open_idx ON node_quota_orders (rule_id, applied_at)
    WHERE settled_at IS NULL AND revoked_at IS NULL;
