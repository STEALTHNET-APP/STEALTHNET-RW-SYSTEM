CREATE TABLE IF NOT EXISTS agent_ports (
    server_id bigint PRIMARY KEY REFERENCES agent_servers (id) ON DELETE CASCADE,
    own_ports integer[] NOT NULL DEFAULT '{}',
    node_ports integer[] NOT NULL DEFAULT '{}',
    seen_at timestamptz,
    failed boolean NOT NULL DEFAULT false
);

CREATE TABLE IF NOT EXISTS agent_networks (
    asn bigint PRIMARY KEY,
    name text,
    kind text NOT NULL
);

CREATE TABLE IF NOT EXISTS agent_quality (
    server_id bigint NOT NULL REFERENCES agent_servers (id) ON DELETE CASCADE,
    at timestamptz NOT NULL,
    asn bigint NOT NULL,
    people bigint NOT NULL,
    active bigint NOT NULL,
    sent bigint NOT NULL,
    lost bigint NOT NULL,
    speeds bigint NOT NULL,
    speed bigint NOT NULL,
    delays bigint NOT NULL,
    delay bigint NOT NULL,
    passed bigint NOT NULL,
    stuck bigint NOT NULL,
    PRIMARY KEY (server_id, at, asn)
);

CREATE INDEX IF NOT EXISTS agent_quality_at ON agent_quality (at);
