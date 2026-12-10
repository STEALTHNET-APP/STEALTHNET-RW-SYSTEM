CREATE TABLE leaving_batches (
    broadcast_id bigint PRIMARY KEY REFERENCES broadcasts (id) ON DELETE CASCADE,
    day date NOT NULL,
    locale text NOT NULL CHECK (locale IN ('ru', 'en')),
    stamp text NOT NULL,
    since timestamptz NOT NULL,
    answers jsonb NOT NULL,
    CONSTRAINT leaving_batches_key UNIQUE (day, locale, stamp, since)
);

CREATE TABLE leaving_asks (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    client_id bigint NOT NULL REFERENCES clients (id) ON DELETE CASCADE,
    subscription_id bigint NOT NULL REFERENCES subscriptions (id) ON DELETE CASCADE,
    tariff_id bigint REFERENCES tariffs (id) ON DELETE SET NULL,
    broadcast_id bigint NOT NULL REFERENCES leaving_batches (broadcast_id) ON DELETE CASCADE,
    ended_at timestamptz NOT NULL,
    queued_at timestamptz NOT NULL,
    answer text,
    answer_title text,
    answered_at timestamptz,
    words text,
    CONSTRAINT leaving_asks_subscription_key UNIQUE (subscription_id, ended_at),
    CONSTRAINT leaving_asks_broadcast_key UNIQUE (broadcast_id, client_id),
    CHECK ((answer IS NULL) = (answered_at IS NULL)),
    CHECK (words IS NULL OR answer IS NOT NULL)
);
CREATE INDEX leaving_asks_client_idx ON leaving_asks (client_id, queued_at);
CREATE INDEX leaving_asks_queued_idx ON leaving_asks (queued_at);

CREATE TABLE leaving_catch_up (
    one boolean PRIMARY KEY DEFAULT true CHECK (one),
    state text NOT NULL CHECK (state IN ('running', 'done', 'stopped')),
    after timestamptz NOT NULL,
    last_client_id bigint NOT NULL,
    total bigint NOT NULL CHECK (total > 0),
    queued bigint NOT NULL DEFAULT 0 CHECK (queued >= 0),
    started_at timestamptz NOT NULL,
    finished_at timestamptz,
    CHECK ((state = 'running') = (finished_at IS NULL))
);
