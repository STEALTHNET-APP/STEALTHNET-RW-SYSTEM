CREATE TABLE IF NOT EXISTS nalogo_receipts (
    payment_id bigint PRIMARY KEY REFERENCES payments(id) ON DELETE CASCADE,
    client_id bigint NOT NULL,
    amount_minor bigint NOT NULL CHECK (amount_minor > 0),
    operation_time timestamptz NOT NULL,
    name text,
    status text NOT NULL DEFAULT 'pending'
        CHECK (status IN ('pending', 'unknown', 'issued', 'done', 'review')),
    receipt_uuid text,
    attempts integer NOT NULL DEFAULT 0,
    next_try_at timestamptz NOT NULL DEFAULT now(),
    last_error text,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS nalogo_receipts_due_idx
    ON nalogo_receipts (next_try_at) WHERE status IN ('pending', 'unknown', 'issued');

CREATE TABLE IF NOT EXISTS nalogo_notices (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    payment_id bigint NOT NULL,
    client_id bigint NOT NULL,
    issued boolean NOT NULL,
    amount_minor bigint NOT NULL,
    text text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);
