ALTER TABLE referral_codes
    ADD COLUMN friend_percent smallint CHECK (friend_percent BETWEEN 1 AND 90),
    ADD COLUMN friend_payments integer CHECK (friend_payments BETWEEN 1 AND 100),
    ADD COLUMN friend_days integer CHECK (friend_days BETWEEN 1 AND 3650),
    ADD COLUMN friend_until timestamptz,
    ADD CONSTRAINT referral_codes_friend_check CHECK (
        (friend_percent IS NOT NULL OR (friend_payments IS NULL AND friend_days IS NULL AND friend_until IS NULL))
        AND (friend_days IS NULL OR friend_until IS NULL)
    );
CREATE INDEX referral_codes_friend_idx ON referral_codes (client_id) WHERE friend_percent IS NOT NULL;

ALTER TABLE client_discounts
    ADD COLUMN payments integer CHECK (payments BETWEEN 2 AND 100),
    ADD COLUMN invited_by bigint REFERENCES clients (id) ON DELETE SET NULL,
    ADD CONSTRAINT client_discounts_payments_once_check CHECK (payments IS NULL OR NOT once);
CREATE UNIQUE INDEX client_discounts_invited_key ON client_discounts (client_id)
    WHERE invited_by IS NOT NULL AND revoked_at IS NULL;
CREATE INDEX client_discounts_invited_by_idx ON client_discounts (invited_by) WHERE invited_by IS NOT NULL;
