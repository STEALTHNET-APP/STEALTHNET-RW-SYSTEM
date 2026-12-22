ALTER TABLE balance_entries DROP CONSTRAINT balance_entries_kind_check;
ALTER TABLE balance_entries ADD CONSTRAINT balance_entries_kind_check CHECK (kind IN ('topup', 'purchase', 'autorenew', 'refund', 'referral_credit', 'referral_reversal', 'withdrawal_hold', 'withdrawal_release', 'contest', 'roulette', 'admin_adjust', 'migration_opening', 'refund_hold', 'refund_release', 'topup_bonus', 'topup_bonus_reversal', 'referral_transfer_out', 'referral_transfer_in', 'email_bonus', 'channel_bonus', 'telegram_bonus', 'main_to_referral_out', 'main_to_referral_in', 'referral_welcome', 'referral_welcome_reversal'));

ALTER TABLE referral_terms ADD COLUMN first jsonb;
ALTER TABLE referral_terms ADD COLUMN friend jsonb;

CREATE TABLE referral_payment_numbers (
    payment_id bigint PRIMARY KEY REFERENCES payments (id),
    client_id bigint NOT NULL REFERENCES clients (id),
    number integer NOT NULL CHECK (number > 0),
    created_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT referral_payment_numbers_client_key UNIQUE (client_id, number)
);

CREATE TABLE referral_welcome_payments (
    payment_id bigint PRIMARY KEY REFERENCES payments (id),
    processed_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE referral_welcomes (
    payment_id bigint PRIMARY KEY REFERENCES payments (id),
    client_id bigint NOT NULL REFERENCES clients (id),
    referrer_id bigint NOT NULL REFERENCES clients (id),
    number integer NOT NULL CHECK (number > 0),
    percent integer NOT NULL CHECK (percent BETWEEN 1 AND 100),
    base_minor bigint NOT NULL CHECK (base_minor > 0),
    amount_minor bigint NOT NULL CHECK (amount_minor > 0),
    currency text NOT NULL,
    reversal_target_minor bigint NOT NULL DEFAULT 0 CHECK (reversal_target_minor >= 0),
    reversed_minor bigint NOT NULL DEFAULT 0 CHECK (reversed_minor >= 0),
    created_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT referral_welcomes_reversal_check CHECK (reversed_minor <= reversal_target_minor AND reversal_target_minor <= amount_minor)
);
CREATE INDEX referral_welcomes_client_idx ON referral_welcomes (client_id);

ALTER TABLE referral_rewards ADD COLUMN for_friend boolean NOT NULL DEFAULT false;
ALTER TABLE referral_rewards DROP CONSTRAINT referral_rewards_referral_key;
ALTER TABLE referral_rewards ADD CONSTRAINT referral_rewards_referral_key UNIQUE (referral_id, for_friend);
