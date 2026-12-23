ALTER TABLE subscriptions
    ADD COLUMN client_name text,
    ADD COLUMN archived_at timestamptz,
    ADD COLUMN deleted_by_client_at timestamptz,
    ADD CONSTRAINT subscriptions_client_name_check
        CHECK (char_length(client_name) BETWEEN 1 AND 30);
