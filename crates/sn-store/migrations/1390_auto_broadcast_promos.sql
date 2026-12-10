ALTER TABLE auto_broadcasts DROP CONSTRAINT auto_broadcasts_trigger_check;
ALTER TABLE auto_broadcasts ADD CONSTRAINT auto_broadcasts_trigger_check CHECK (
    trigger IN ('expiring', 'expired', 'trial_ended', 'no_purchase', 'not_connected', 'no_subscription',
                'trial_expiring', 'traffic_low', 'unpaid_order', 'first_purchase', 'idle', 'devices_full',
                'trial_not_connected', 'lapsed')
);
ALTER TABLE auto_broadcasts DROP CONSTRAINT auto_broadcasts_amount_check;
ALTER TABLE auto_broadcasts ADD CONSTRAINT auto_broadcasts_amount_check CHECK (
    amount >= 0 AND amount <= CASE WHEN unit = 'hours' THEN 168 WHEN trigger = 'lapsed' THEN 365 ELSE 90 END
);

CREATE TABLE auto_broadcast_promos (
    rule_id bigint PRIMARY KEY REFERENCES auto_broadcasts (id) ON DELETE CASCADE,
    percent smallint NOT NULL CHECK (percent BETWEEN 1 AND 90),
    days smallint NOT NULL CHECK (days BETWEEN 1 AND 90),
    repeat_days smallint NOT NULL CHECK (repeat_days BETWEEN 1 AND 365)
);

CREATE TABLE auto_broadcast_codes (
    broadcast_id bigint NOT NULL REFERENCES broadcasts (id) ON DELETE CASCADE,
    client_id bigint NOT NULL REFERENCES clients (id) ON DELETE CASCADE,
    rule_id bigint NOT NULL REFERENCES auto_broadcasts (id) ON DELETE CASCADE,
    percent smallint NOT NULL CHECK (percent BETWEEN 1 AND 90),
    days smallint NOT NULL CHECK (days BETWEEN 1 AND 90),
    state text NOT NULL DEFAULT 'waiting' CHECK (state IN ('waiting', 'issued', 'sent', 'dropped')),
    promo_id bigint REFERENCES promo_codes (id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    issued_at timestamptz,
    PRIMARY KEY (broadcast_id, client_id)
);
CREATE UNIQUE INDEX auto_broadcast_codes_waiting_key ON auto_broadcast_codes (client_id) WHERE state = 'waiting';
CREATE INDEX auto_broadcast_codes_client_idx ON auto_broadcast_codes (client_id);
CREATE INDEX auto_broadcast_codes_rule_idx ON auto_broadcast_codes (rule_id);
CREATE INDEX auto_broadcast_codes_open_idx ON auto_broadcast_codes (broadcast_id) WHERE state IN ('waiting', 'issued');
CREATE UNIQUE INDEX auto_broadcast_codes_promo_key ON auto_broadcast_codes (promo_id) WHERE promo_id IS NOT NULL;
