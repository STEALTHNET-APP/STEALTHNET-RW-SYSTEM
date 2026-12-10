ALTER TABLE auto_broadcast_promos
    ADD COLUMN amount_minor bigint CHECK (amount_minor > 0),
    ADD COLUMN currency text CHECK (currency IN ('USD', 'RUB')),
    ADD CONSTRAINT auto_broadcast_promos_amount_check CHECK ((amount_minor IS NULL) = (currency IS NULL));

ALTER TABLE auto_broadcast_codes
    ADD COLUMN amount_minor bigint CHECK (amount_minor > 0),
    ADD COLUMN currency text CHECK (currency IN ('USD', 'RUB')),
    ADD CONSTRAINT auto_broadcast_codes_amount_check CHECK ((amount_minor IS NULL) = (currency IS NULL));
