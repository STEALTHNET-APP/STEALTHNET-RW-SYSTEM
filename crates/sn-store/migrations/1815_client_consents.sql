CREATE TABLE IF NOT EXISTS client_consents (
    client_id bigint NOT NULL REFERENCES clients (id) ON DELETE CASCADE,
    version text NOT NULL CHECK (btrim(version) <> ''),
    documents jsonb NOT NULL DEFAULT '[]'::jsonb,
    channel text NOT NULL CHECK (channel IN ('site', 'miniapp')),
    ip text,
    user_agent text,
    accepted_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (client_id, version)
);

ALTER TABLE email_signups ADD COLUMN IF NOT EXISTS consent text;
