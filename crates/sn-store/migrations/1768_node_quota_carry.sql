ALTER TABLE node_quota_rules
    ADD COLUMN IF NOT EXISTS carry boolean NOT NULL DEFAULT false;
