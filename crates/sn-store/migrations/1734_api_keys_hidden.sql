ALTER TABLE api_keys ADD COLUMN hidden_at timestamptz;
ALTER TABLE api_keys ADD CONSTRAINT api_keys_hidden_revoked CHECK (hidden_at IS NULL OR revoked_at IS NOT NULL);
