CREATE TABLE alert_channels (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    kind text NOT NULL CHECK (kind IN ('discord', 'slack', 'email', 'webhook')),
    name text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 80),
    email text CHECK (email IS NULL OR char_length(email) BETWEEN 3 AND 320),
    endpoint_id bigint REFERENCES webhook_endpoints (id) ON DELETE SET NULL,
    kinds text[] NOT NULL DEFAULT '{}',
    quiet_from smallint CHECK (quiet_from BETWEEN 0 AND 23),
    quiet_to smallint CHECK (quiet_to BETWEEN 0 AND 23),
    active boolean NOT NULL DEFAULT true,
    failures integer NOT NULL DEFAULT 0 CHECK (failures >= 0),
    last_ok_at timestamptz,
    last_error text,
    last_error_at timestamptz,
    created_by bigint REFERENCES admins (id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_by bigint REFERENCES admins (id) ON DELETE SET NULL,
    updated_at timestamptz NOT NULL DEFAULT now(),
    CHECK ((quiet_from IS NULL) = (quiet_to IS NULL))
);

CREATE TABLE alert_channel_queue (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    channel_id bigint NOT NULL REFERENCES alert_channels (id) ON DELETE CASCADE,
    kind text NOT NULL,
    html text NOT NULL,
    path text NOT NULL DEFAULT '',
    held boolean NOT NULL DEFAULT false,
    status text NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'sent', 'failed', 'skipped')),
    attempts integer NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    next_at timestamptz NOT NULL DEFAULT now(),
    error text,
    created_at timestamptz NOT NULL DEFAULT now(),
    sent_at timestamptz
);
CREATE INDEX alert_channel_queue_due_idx ON alert_channel_queue (channel_id, next_at, id) WHERE status = 'pending';
CREATE INDEX alert_channel_queue_done_idx ON alert_channel_queue (created_at) WHERE status <> 'pending';
