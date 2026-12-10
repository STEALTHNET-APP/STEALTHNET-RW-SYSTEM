CREATE TABLE IF NOT EXISTS client_ips (
    subscription_id bigint NOT NULL REFERENCES subscriptions (id) ON DELETE CASCADE,
    ip inet NOT NULL,
    nodes uuid[] NOT NULL DEFAULT '{}',
    first_seen_at timestamptz NOT NULL,
    last_seen_at timestamptz NOT NULL,
    PRIMARY KEY (subscription_id, ip),
    CONSTRAINT client_ips_seen_check CHECK (last_seen_at >= first_seen_at)
) WITH (fillfactor = 85);
CREATE INDEX IF NOT EXISTS client_ips_ip_idx ON client_ips (ip);

CREATE TABLE IF NOT EXISTS ip_book (
    id smallint PRIMARY KEY DEFAULT 1 CHECK (id = 1),
    data bytea,
    source text,
    etag text,
    published_at timestamptz,
    loaded_at timestamptz,
    ranges integer NOT NULL DEFAULT 0 CHECK (ranges >= 0),
    networks integer NOT NULL DEFAULT 0 CHECK (networks >= 0),
    next_check_at timestamptz,
    problem text
);
ALTER TABLE ip_book ALTER COLUMN data SET STORAGE EXTERNAL;
