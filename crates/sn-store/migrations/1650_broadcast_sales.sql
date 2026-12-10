CREATE TABLE broadcast_sales (
    broadcast_id bigint PRIMARY KEY REFERENCES broadcasts (id) ON DELETE CASCADE,
    reached bigint NOT NULL CHECK (reached >= 0),
    before_buyers bigint NOT NULL CHECK (before_buyers >= 0),
    first_at timestamptz,
    last_at timestamptz,
    settled boolean NOT NULL,
    counted_at timestamptz NOT NULL
);

CREATE TABLE broadcast_purchases (
    payment_id bigint PRIMARY KEY REFERENCES payments (id) ON DELETE CASCADE,
    broadcast_id bigint NOT NULL REFERENCES broadcasts (id) ON DELETE CASCADE,
    client_id bigint NOT NULL REFERENCES clients (id) ON DELETE CASCADE,
    touched_at timestamptz NOT NULL
);
CREATE INDEX broadcast_purchases_broadcast_idx ON broadcast_purchases (broadcast_id, client_id);
CREATE INDEX broadcast_purchases_client_idx ON broadcast_purchases (client_id);
