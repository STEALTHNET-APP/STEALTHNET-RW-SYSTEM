ALTER TABLE clients ADD COLUMN IF NOT EXISTS purged_at timestamptz;

CREATE INDEX IF NOT EXISTS clients_unpurged_idx ON clients (id)
    WHERE deleted_at IS NOT NULL AND purged_at IS NULL;

CREATE INDEX IF NOT EXISTS subscriptions_remna_leftover_idx ON subscriptions (id)
    WHERE remna_user_id IS NOT NULL AND ended_at IS NOT NULL;

CREATE INDEX IF NOT EXISTS broadcast_recipients_client_idx ON broadcast_recipients (client_id);
