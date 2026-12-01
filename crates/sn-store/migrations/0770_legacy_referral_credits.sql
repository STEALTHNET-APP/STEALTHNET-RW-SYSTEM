CREATE TABLE legacy_referral_credits (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    source text NOT NULL,
    old_id text NOT NULL,
    referrer_id bigint NOT NULL REFERENCES clients (id),
    referral_id bigint REFERENCES clients (id),
    level integer NOT NULL DEFAULT 1 CHECK (level >= 1),
    amount_minor bigint NOT NULL CHECK (amount_minor > 0),
    currency text NOT NULL CHECK (currency IN ('USD', 'RUB')),
    earned_at timestamptz NOT NULL,
    run_id bigint REFERENCES import_runs (id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT legacy_referral_credits_old_key UNIQUE (source, old_id)
);
CREATE INDEX legacy_referral_credits_referrer_idx ON legacy_referral_credits (referrer_id, referral_id);
