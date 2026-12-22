ALTER TABLE clients ADD COLUMN IF NOT EXISTS awaiting_payment boolean NOT NULL DEFAULT false;

CREATE TABLE IF NOT EXISTS guest_purchases (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    public_id uuid NOT NULL DEFAULT gen_random_uuid(),
    secret_hash bytea,
    client_id bigint NOT NULL REFERENCES clients (id) ON DELETE CASCADE,
    order_id bigint REFERENCES orders (id) ON DELETE SET NULL,
    email text,
    start_param text,
    referral text,
    accepted jsonb NOT NULL DEFAULT '[]'::jsonb,
    created_at timestamptz NOT NULL DEFAULT now(),
    paid_at timestamptz,
    delivered_at timestamptz,
    email_changes integer NOT NULL DEFAULT 0 CHECK (email_changes >= 0),
    letter_sent_at timestamptz,
    letter_error text,
    login_hash bytea,
    login_expires_at timestamptz,
    entered_at timestamptz,
    owner_id bigint REFERENCES clients (id) ON DELETE SET NULL,
    joined_at timestamptz,
    joined_days integer CHECK (joined_days > 0),
    days_added_at timestamptz,
    CONSTRAINT guest_purchases_public_key UNIQUE (public_id),
    CONSTRAINT guest_purchases_client_key UNIQUE (client_id)
);

CREATE UNIQUE INDEX IF NOT EXISTS guest_purchases_order_key ON guest_purchases (order_id)
    WHERE order_id IS NOT NULL;

CREATE INDEX IF NOT EXISTS guest_purchases_secret_idx ON guest_purchases (secret_hash, id DESC)
    WHERE secret_hash IS NOT NULL;

CREATE INDEX IF NOT EXISTS guest_purchases_email_idx ON guest_purchases (email)
    WHERE paid_at IS NOT NULL AND entered_at IS NULL;

CREATE UNIQUE INDEX IF NOT EXISTS guest_purchases_login_key ON guest_purchases (login_hash)
    WHERE login_hash IS NOT NULL;

CREATE INDEX IF NOT EXISTS guest_purchases_owner_idx ON guest_purchases (owner_id)
    WHERE owner_id IS NOT NULL;

CREATE INDEX IF NOT EXISTS guest_purchases_stale_idx ON guest_purchases (created_at)
    WHERE paid_at IS NULL;
