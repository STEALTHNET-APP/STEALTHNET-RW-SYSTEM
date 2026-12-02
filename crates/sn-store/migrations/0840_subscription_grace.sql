-- Grace days after a paid subscription ends (settings billing.autorenew.grace_days).
CREATE TABLE IF NOT EXISTS subscription_grace (
    subscription_id bigint PRIMARY KEY REFERENCES subscriptions(id) ON DELETE CASCADE,
    original_expire_at timestamptz NOT NULL,
    grace_until timestamptz NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);
