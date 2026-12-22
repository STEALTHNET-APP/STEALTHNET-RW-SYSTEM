CREATE TABLE subscription_traffic (
    subscription_id bigint PRIMARY KEY REFERENCES subscriptions (id) ON DELETE CASCADE,
    remna_user_id bigint NOT NULL,
    lifetime bigint NOT NULL CHECK (lifetime >= 0),
    earlier bigint NOT NULL DEFAULT 0 CHECK (earlier >= 0),
    counted bigint NOT NULL DEFAULT 0 CHECK (counted >= 0),
    since timestamptz NOT NULL,
    read_at timestamptz NOT NULL,
    day date NOT NULL,
    marks bigint[] NOT NULL DEFAULT '{0}' CHECK (cardinality(marks) BETWEEN 1 AND 30)
) WITH (fillfactor = 70);
