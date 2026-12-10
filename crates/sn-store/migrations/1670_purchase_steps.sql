CREATE TABLE purchase_steps (
    client_id  bigint      NOT NULL REFERENCES clients (id) ON DELETE CASCADE,
    channel    text        NOT NULL CHECK (channel IN ('bot', 'miniapp', 'cabinet')),
    step       smallint    NOT NULL CHECK (step BETWEEN 1 AND 3),
    day        date        NOT NULL,
    at         timestamptz NOT NULL,
    tariff_id  bigint,
    PRIMARY KEY (client_id, channel, step, day)
);

CREATE INDEX purchase_steps_at ON purchase_steps (at);

CREATE TABLE analytics_terms (
    client_id  bigint      NOT NULL,
    number     integer     NOT NULL,
    order_id   bigint      NOT NULL,
    tariff_id  bigint,
    paid_at    timestamptz NOT NULL,
    ends_at    timestamptz NOT NULL,
    PRIMARY KEY (client_id, number)
);

CREATE INDEX analytics_terms_paid ON analytics_terms (number, paid_at);

ALTER TABLE analytics_attempts
    ADD COLUMN kind text NOT NULL DEFAULT '',
    ADD COLUMN tariff_id bigint;
