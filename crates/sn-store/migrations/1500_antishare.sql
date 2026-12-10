CREATE TABLE IF NOT EXISTS antishare_state (
    id smallint PRIMARY KEY DEFAULT 1 CHECK (id = 1),
    since timestamptz,
    started_at timestamptz,
    finished_at timestamptz,
    nodes integer NOT NULL DEFAULT 0 CHECK (nodes >= 0),
    nodes_silent integer NOT NULL DEFAULT 0 CHECK (nodes_silent >= 0),
    online integer NOT NULL DEFAULT 0 CHECK (online >= 0),
    problem text,
    devices_at timestamptz,
    devices_problem text
);

CREATE TABLE IF NOT EXISTS antishare_watch (
    subscription_id bigint PRIMARY KEY REFERENCES subscriptions (id) ON DELETE CASCADE,
    state jsonb NOT NULL,
    seen_at timestamptz NOT NULL
) WITH (fillfactor = 70);

CREATE TABLE IF NOT EXISTS antishare_episodes (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    subscription_id bigint NOT NULL REFERENCES subscriptions (id) ON DELETE CASCADE,
    kind text NOT NULL CHECK (kind IN ('networks', 'countries', 'device', 'travel', 'hosting')),
    details jsonb NOT NULL DEFAULT '{}'::jsonb,
    started_at timestamptz NOT NULL,
    ended_at timestamptz NOT NULL,
    CONSTRAINT antishare_episodes_time_check CHECK (ended_at >= started_at)
) WITH (fillfactor = 85);
CREATE INDEX IF NOT EXISTS antishare_episodes_subscription_idx ON antishare_episodes (subscription_id, kind, ended_at DESC);

CREATE TABLE IF NOT EXISTS antishare_cases (
    subscription_id bigint PRIMARY KEY REFERENCES subscriptions (id) ON DELETE CASCADE,
    score integer NOT NULL CHECK (score BETWEEN 0 AND 100),
    reasons jsonb NOT NULL DEFAULT '[]'::jsonb,
    first_at timestamptz NOT NULL,
    last_at timestamptz NOT NULL,
    current_since timestamptz,
    times integer NOT NULL DEFAULT 0 CHECK (times >= 0),
    decision text CHECK (decision IN ('warned', 'dismissed', 'skipped')),
    decided_at timestamptz,
    decided_by bigint REFERENCES admins (id) ON DELETE SET NULL,
    quiet_until timestamptz,
    counted_from timestamptz,
    warned_at timestamptz,
    dropped_at timestamptz,
    notice_at timestamptz,
    CONSTRAINT antishare_cases_decided_check CHECK ((decision IS NULL) = (decided_at IS NULL))
);
CREATE INDEX IF NOT EXISTS antishare_cases_open_idx ON antishare_cases (score DESC, last_at DESC) WHERE decision IS NULL;
CREATE INDEX IF NOT EXISTS antishare_cases_notice_idx ON antishare_cases (subscription_id) WHERE notice_at IS NOT NULL;

CREATE TABLE IF NOT EXISTS antishare_seen (
    subscription_id bigint NOT NULL REFERENCES subscriptions (id) ON DELETE CASCADE,
    ip inet NOT NULL,
    started_at timestamptz NOT NULL,
    ended_at timestamptz NOT NULL,
    nodes uuid[] NOT NULL DEFAULT '{}',
    mark text NOT NULL DEFAULT 'counted' CHECK (mark IN ('counted', 'mobile', 'shared', 'hosting', 'cdn')),
    clients integer NOT NULL DEFAULT 1 CHECK (clients >= 0),
    PRIMARY KEY (subscription_id, ip, started_at),
    CONSTRAINT antishare_seen_time_check CHECK (ended_at >= started_at)
) WITH (fillfactor = 85);
CREATE INDEX IF NOT EXISTS antishare_seen_ended_idx ON antishare_seen (ended_at);

CREATE TABLE IF NOT EXISTS antishare_devices (
    device text NOT NULL,
    subscription_id bigint NOT NULL REFERENCES subscriptions (id) ON DELETE CASCADE,
    platform text,
    model text,
    PRIMARY KEY (device, subscription_id)
);
CREATE INDEX IF NOT EXISTS antishare_devices_subscription_idx ON antishare_devices (subscription_id);

CREATE TABLE IF NOT EXISTS antishare_skips (
    client_id bigint PRIMARY KEY REFERENCES clients (id) ON DELETE CASCADE,
    created_at timestamptz NOT NULL DEFAULT now(),
    created_by bigint REFERENCES admins (id) ON DELETE SET NULL
);
