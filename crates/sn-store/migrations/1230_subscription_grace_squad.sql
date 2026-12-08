ALTER TABLE subscription_grace ADD COLUMN IF NOT EXISTS squad uuid;
ALTER TABLE subscription_grace ADD COLUMN IF NOT EXISTS held_squads uuid[];
ALTER TABLE subscription_grace ADD COLUMN IF NOT EXISTS restored_at timestamptz;
ALTER TABLE subscription_grace ADD COLUMN IF NOT EXISTS reminded_at timestamptz;

CREATE INDEX IF NOT EXISTS subscription_grace_squad_idx
    ON subscription_grace (grace_until, id) WHERE squad IS NOT NULL AND restored_at IS NULL;
