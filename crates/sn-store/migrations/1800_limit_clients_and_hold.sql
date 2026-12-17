ALTER TABLE traffic_limit_rules ADD COLUMN hold_hours integer
    CONSTRAINT traffic_limit_rules_hold_hours_check CHECK (hold_hours BETWEEN 1 AND 720);
ALTER TABLE traffic_limit_rules DROP CONSTRAINT traffic_limit_rules_audience_check;
ALTER TABLE traffic_limit_rules ADD CONSTRAINT traffic_limit_rules_audience_check
    CHECK (audience IN ('all', 'trial', 'paid', 'clients'));

CREATE TABLE traffic_limit_rule_clients (
    rule_id bigint NOT NULL REFERENCES traffic_limit_rules (id) ON DELETE CASCADE,
    client_id bigint NOT NULL REFERENCES clients (id) ON DELETE CASCADE,
    added_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (rule_id, client_id)
);
CREATE INDEX traffic_limit_rule_clients_client_idx ON traffic_limit_rule_clients (client_id);

ALTER TABLE traffic_exceeds ADD COLUMN hold_hours integer;
