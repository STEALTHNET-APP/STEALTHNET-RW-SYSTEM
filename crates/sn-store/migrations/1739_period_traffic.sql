ALTER TABLE tariff_periods ADD COLUMN traffic_limit_bytes bigint CHECK (traffic_limit_bytes > 0);

ALTER TABLE tariff_periods DROP CONSTRAINT tariff_periods_tariff_days_key;

CREATE UNIQUE INDEX tariff_periods_active_term_key ON tariff_periods (tariff_id, days, traffic_limit_bytes) NULLS NOT DISTINCT WHERE active;

CREATE INDEX tariff_periods_tariff_idx ON tariff_periods (tariff_id);
