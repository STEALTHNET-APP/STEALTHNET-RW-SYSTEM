ALTER TABLE subscriptions
    ADD COLUMN device_price_minor bigint,
    ADD COLUMN device_price_currency text,
    ADD CONSTRAINT subscriptions_device_price_check
        CHECK ((device_price_minor IS NULL) = (device_price_currency IS NULL) AND device_price_minor >= 0);
