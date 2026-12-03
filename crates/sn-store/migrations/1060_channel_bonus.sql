CREATE TABLE channel_bonuses (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    client_id bigint REFERENCES clients (id) ON DELETE SET NULL,
    telegram_id bigint NOT NULL,
    chat_id bigint NOT NULL,
    amount_minor bigint NOT NULL CHECK (amount_minor > 0),
    currency text NOT NULL CHECK (currency IN ('USD', 'RUB')),
    created_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT channel_bonuses_client_key UNIQUE (client_id),
    CONSTRAINT channel_bonuses_telegram_key UNIQUE (telegram_id)
);

CREATE TABLE channel_bonus_hidden (
    client_id bigint PRIMARY KEY REFERENCES clients (id) ON DELETE CASCADE,
    hidden_until timestamptz NOT NULL
);

ALTER TABLE balance_entries DROP CONSTRAINT balance_entries_kind_check;
ALTER TABLE balance_entries ADD CONSTRAINT balance_entries_kind_check CHECK (kind IN ('topup', 'purchase', 'autorenew', 'refund', 'referral_credit', 'referral_reversal', 'withdrawal_hold', 'withdrawal_release', 'contest', 'roulette', 'admin_adjust', 'migration_opening', 'refund_hold', 'refund_release', 'topup_bonus', 'topup_bonus_reversal', 'referral_transfer_out', 'referral_transfer_in', 'email_bonus', 'channel_bonus'));
