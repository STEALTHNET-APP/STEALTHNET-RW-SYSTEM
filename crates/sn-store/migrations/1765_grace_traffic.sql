ALTER TABLE subscription_grace ADD COLUMN IF NOT EXISTS traffic_limit_bytes bigint;
ALTER TABLE subscription_grace ADD COLUMN IF NOT EXISTS traffic_used_bytes bigint NOT NULL DEFAULT 0;
ALTER TABLE subscription_grace ADD COLUMN IF NOT EXISTS traffic_day date;
ALTER TABLE subscription_grace ADD COLUMN IF NOT EXISTS traffic_day_bytes bigint NOT NULL DEFAULT 0;
ALTER TABLE subscription_grace ADD COLUMN IF NOT EXISTS traffic_checked_at timestamptz;
ALTER TABLE subscription_grace ADD COLUMN IF NOT EXISTS cut_at timestamptz;
ALTER TABLE subscription_grace ADD COLUMN IF NOT EXISTS exhausted_at timestamptz;
ALTER TABLE subscription_grace ADD COLUMN IF NOT EXISTS dropped_at timestamptz;

CREATE INDEX IF NOT EXISTS subscription_grace_traffic_idx
    ON subscription_grace (id) WHERE status = 'granted' AND traffic_limit_bytes IS NOT NULL;
CREATE INDEX IF NOT EXISTS subscription_grace_cut_idx
    ON subscription_grace (id) WHERE cut_at IS NOT NULL AND dropped_at IS NULL;
