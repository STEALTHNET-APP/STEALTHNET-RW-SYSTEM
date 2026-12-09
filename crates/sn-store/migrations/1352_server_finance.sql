CREATE TABLE IF NOT EXISTS server_finance_terms (
    billing_uuid uuid PRIMARY KEY,
    node_uuid uuid,
    months smallint NOT NULL DEFAULT 1 CHECK (months BETWEEN 1 AND 36),
    amount_minor bigint CHECK (amount_minor IS NULL OR amount_minor > 0),
    anchor_day smallint CHECK (anchor_day IS NULL OR anchor_day BETWEEN 1 AND 31),
    updated_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS server_finance_expenses (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    title text NOT NULL CHECK (length(title) BETWEEN 1 AND 120),
    payee text CHECK (payee IS NULL OR length(payee) <= 120),
    amount_minor bigint NOT NULL CHECK (amount_minor > 0),
    currency text NOT NULL CHECK (currency ~ '^[A-Z]{3}$'),
    months smallint CHECK (months IS NULL OR months BETWEEN 1 AND 36),
    due_at timestamptz,
    anchor_day smallint CHECK (anchor_day IS NULL OR anchor_day BETWEEN 1 AND 31),
    created_at timestamptz NOT NULL DEFAULT now(),
    closed_at timestamptz
);

CREATE INDEX IF NOT EXISTS server_finance_expenses_open_idx ON server_finance_expenses (due_at)
    WHERE closed_at IS NULL;

CREATE TABLE IF NOT EXISTS server_finance_payments (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    expense_id bigint REFERENCES server_finance_expenses (id) ON DELETE SET NULL,
    title text NOT NULL,
    payee text,
    amount_minor bigint NOT NULL CHECK (amount_minor > 0),
    currency text NOT NULL CHECK (currency ~ '^[A-Z]{3}$'),
    rate_micro bigint CHECK (rate_micro IS NULL OR rate_micro > 0),
    panel_minor bigint,
    panel_currency text NOT NULL CHECK (panel_currency ~ '^[A-Z]{3}$'),
    paid_at timestamptz NOT NULL,
    admin_id bigint
);

CREATE INDEX IF NOT EXISTS server_finance_payments_time_idx ON server_finance_payments (paid_at DESC, id DESC);

CREATE TABLE IF NOT EXISTS server_finance_accounts (
    provider_uuid uuid PRIMARY KEY,
    provider text NOT NULL,
    hoster text NOT NULL CHECK (hoster IN ('aeza', 'aeza_ru', 'timeweb', 'fourvps', 'vultr')),
    threshold_minor bigint CHECK (threshold_minor IS NULL OR threshold_minor >= 0),
    balance_minor bigint,
    pending_minor bigint,
    currency text CHECK (currency IS NULL OR currency ~ '^[A-Z]{3}$'),
    hours_left integer,
    checked_at timestamptz,
    problem text,
    alerted_on date,
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS server_finance_balance_days (
    provider_uuid uuid NOT NULL REFERENCES server_finance_accounts (provider_uuid) ON DELETE CASCADE,
    day date NOT NULL,
    balance_minor bigint NOT NULL,
    currency text NOT NULL CHECK (currency ~ '^[A-Z]{3}$'),
    PRIMARY KEY (provider_uuid, day)
);

CREATE TABLE IF NOT EXISTS server_finance_rates (
    currency text PRIMARY KEY CHECK (currency ~ '^[A-Z]{3}$'),
    rub_micro bigint NOT NULL CHECK (rub_micro > 0),
    manual boolean NOT NULL DEFAULT false,
    rate_date date,
    updated_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS server_finance_notices (
    key text PRIMARY KEY,
    body jsonb NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    taken_at timestamptz
);

CREATE INDEX IF NOT EXISTS server_finance_notices_waiting_idx ON server_finance_notices (created_at)
    WHERE taken_at IS NULL;
