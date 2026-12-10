CREATE TABLE IF NOT EXISTS torrent_reports (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    client_id bigint NOT NULL REFERENCES clients (id) ON DELETE CASCADE,
    subscription_id bigint NOT NULL REFERENCES subscriptions (id) ON DELETE CASCADE,
    remna_user_id bigint NOT NULL,
    node_uuid uuid NOT NULL,
    node_name text NOT NULL,
    address text NOT NULL,
    blocked boolean NOT NULL,
    blocked_until timestamptz,
    happened_at timestamptz NOT NULL,
    lifted_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT torrent_reports_event_key UNIQUE (remna_user_id, node_uuid, happened_at, address)
);
CREATE INDEX IF NOT EXISTS torrent_reports_time_idx ON torrent_reports (happened_at, client_id);
CREATE INDEX IF NOT EXISTS torrent_reports_client_idx ON torrent_reports (client_id, happened_at DESC);
CREATE INDEX IF NOT EXISTS torrent_reports_subscription_idx ON torrent_reports (subscription_id, happened_at DESC);
CREATE INDEX IF NOT EXISTS torrent_reports_address_idx ON torrent_reports (address);

CREATE TABLE IF NOT EXISTS torrent_measures (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    kind text NOT NULL CHECK (kind IN ('warn', 'restrict')),
    client_id bigint NOT NULL REFERENCES clients (id) ON DELETE CASCADE,
    subscription_id bigint NOT NULL REFERENCES subscriptions (id) ON DELETE CASCADE,
    reports integer NOT NULL,
    hours integer,
    created_at timestamptz NOT NULL,
    tries integer NOT NULL DEFAULT 0,
    done_at timestamptz,
    told boolean NOT NULL DEFAULT false,
    note text,
    lift_due_at timestamptz,
    lifted_at timestamptz,
    lift_reason text
);
CREATE UNIQUE INDEX IF NOT EXISTS torrent_measures_open_key ON torrent_measures (subscription_id)
    WHERE kind = 'restrict' AND lifted_at IS NULL;
CREATE INDEX IF NOT EXISTS torrent_measures_client_idx ON torrent_measures (client_id, created_at DESC);
CREATE INDEX IF NOT EXISTS torrent_measures_subscription_idx ON torrent_measures (subscription_id, kind, created_at DESC);
