CREATE TABLE IF NOT EXISTS ip_blocks (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    address text NOT NULL,
    reason text NOT NULL DEFAULT '',
    admin_id bigint REFERENCES admins (id) ON DELETE SET NULL,
    nodes uuid[],
    created_at timestamptz NOT NULL DEFAULT now(),
    until timestamptz,
    lifted_at timestamptz,
    lift_reason text,
    CONSTRAINT ip_blocks_nodes_check CHECK (nodes IS NULL OR cardinality(nodes) > 0)
);
CREATE UNIQUE INDEX IF NOT EXISTS ip_blocks_live_key ON ip_blocks (address) WHERE lifted_at IS NULL;
CREATE INDEX IF NOT EXISTS ip_blocks_lifted_idx ON ip_blocks (lifted_at) WHERE lifted_at IS NOT NULL;

CREATE TABLE IF NOT EXISTS ip_block_nodes (
    node_uuid uuid PRIMARY KEY,
    epoch text NOT NULL,
    synced_at timestamptz NOT NULL
);

CREATE TABLE IF NOT EXISTS device_bans (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    hwid text NOT NULL,
    title text NOT NULL DEFAULT '',
    action text NOT NULL CHECK (action IN ('notify', 'unlink', 'disable')),
    reason text NOT NULL DEFAULT '',
    admin_id bigint REFERENCES admins (id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    checked_at timestamptz,
    removed_at timestamptz
);
CREATE UNIQUE INDEX IF NOT EXISTS device_bans_hwid_key ON device_bans (hwid) WHERE removed_at IS NULL;

CREATE TABLE IF NOT EXISTS device_hits (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    ban_id bigint NOT NULL REFERENCES device_bans (id) ON DELETE CASCADE,
    client_id bigint NOT NULL REFERENCES clients (id) ON DELETE CASCADE,
    subscription_id bigint NOT NULL REFERENCES subscriptions (id) ON DELETE CASCADE,
    device_at timestamptz NOT NULL,
    first_at timestamptz NOT NULL,
    last_at timestamptz NOT NULL,
    times integer NOT NULL DEFAULT 1,
    present boolean NOT NULL DEFAULT true,
    state text NOT NULL DEFAULT 'new' CHECK (state IN ('new', 'done', 'off', 'lifted', 'failed')),
    tries integer NOT NULL DEFAULT 0,
    note text,
    alerted_at timestamptz,
    CONSTRAINT device_hits_key UNIQUE (ban_id, subscription_id)
);
CREATE INDEX IF NOT EXISTS device_hits_open_idx ON device_hits (state) WHERE state IN ('new', 'off');
CREATE INDEX IF NOT EXISTS device_hits_client_idx ON device_hits (client_id);
CREATE INDEX IF NOT EXISTS device_hits_subscription_idx ON device_hits (subscription_id);
