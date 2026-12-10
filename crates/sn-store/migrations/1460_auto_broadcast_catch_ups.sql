CREATE TABLE auto_broadcast_catch_ups (
    rule_id bigint PRIMARY KEY REFERENCES auto_broadcasts (id) ON DELETE CASCADE,
    state text NOT NULL DEFAULT 'running' CHECK (state IN ('running', 'done', 'stopped')),
    last_client_id bigint NOT NULL,
    total bigint NOT NULL CHECK (total > 0),
    queued bigint NOT NULL DEFAULT 0 CHECK (queued >= 0),
    started_at timestamptz NOT NULL,
    finished_at timestamptz,
    CHECK ((state = 'running') = (finished_at IS NULL))
);
