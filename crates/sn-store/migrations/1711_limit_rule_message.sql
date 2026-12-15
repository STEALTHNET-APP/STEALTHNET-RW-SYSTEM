ALTER TABLE traffic_limit_rules ADD COLUMN tariff_ids bigint[] NOT NULL DEFAULT '{}';
ALTER TABLE traffic_limit_rules ADD COLUMN message text;
ALTER TABLE traffic_limit_rules ADD COLUMN message_en text;
