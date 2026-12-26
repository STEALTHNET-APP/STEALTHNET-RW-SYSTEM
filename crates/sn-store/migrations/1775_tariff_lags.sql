CREATE TABLE tariff_lags (
    subscription_id bigint PRIMARY KEY REFERENCES subscriptions (id) ON DELETE CASCADE,
    tariff_id bigint NOT NULL REFERENCES tariffs (id) ON DELETE CASCADE,
    squads boolean NOT NULL,
    traffic boolean NOT NULL,
    reset boolean NOT NULL,
    devices boolean NOT NULL,
    external boolean NOT NULL,
    marked_at timestamptz NOT NULL
);

CREATE INDEX tariff_lags_tariff_idx ON tariff_lags (tariff_id);
