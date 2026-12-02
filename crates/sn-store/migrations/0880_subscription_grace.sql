CREATE TABLE IF NOT EXISTS subscription_grace (
    id bigserial PRIMARY KEY,
    subscription_id bigint NOT NULL REFERENCES subscriptions(id) ON DELETE CASCADE,
    expired_at timestamptz NOT NULL,
    grace_until timestamptz NOT NULL,
    days integer NOT NULL CHECK (days BETWEEN 1 AND 7),
    status text NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'granted', 'dropped', 'settled', 'closed')),
    order_id bigint REFERENCES orders(id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    granted_at timestamptz,
    settled_at timestamptz,
    CONSTRAINT subscription_grace_lapse_key UNIQUE (subscription_id, expired_at),
    CHECK (grace_until > expired_at)
);

CREATE INDEX IF NOT EXISTS subscription_grace_open_idx
    ON subscription_grace (expired_at, subscription_id) WHERE status IN ('pending', 'granted');
