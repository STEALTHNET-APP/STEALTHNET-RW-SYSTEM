CREATE TABLE device_links (
    token_hash bytea PRIMARY KEY,
    client_id bigint NOT NULL REFERENCES clients (id) ON DELETE CASCADE,
    subscription_id bigint NOT NULL REFERENCES subscriptions (id) ON DELETE CASCADE,
    source text NOT NULL CHECK (source IN ('cabinet', 'miniapp', 'bot', 'email', 'checkout')),
    key_hash bytea,
    created_at timestamptz NOT NULL,
    expires_at timestamptz NOT NULL,
    CHECK (expires_at > created_at)
);
CREATE INDEX device_links_subscription_idx ON device_links (subscription_id);
CREATE INDEX device_links_client_idx ON device_links (client_id);
CREATE INDEX device_links_expires_idx ON device_links (expires_at);
