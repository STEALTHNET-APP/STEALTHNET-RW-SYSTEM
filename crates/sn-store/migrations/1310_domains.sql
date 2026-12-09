CREATE TABLE IF NOT EXISTS domain_targets (
    name text NOT NULL,
    address text NOT NULL DEFAULT '',
    port integer NOT NULL CHECK (port BETWEEN 1 AND 65535),
    manual boolean NOT NULL DEFAULT false,
    tls boolean NOT NULL DEFAULT true,
    sources jsonb NOT NULL DEFAULT '[]'::jsonb,
    seen_at timestamptz,
    added_at timestamptz NOT NULL DEFAULT now(),
    checked_at timestamptz,
    state text NOT NULL DEFAULT 'new',
    not_before timestamptz,
    not_after timestamptz,
    issuer text,
    names jsonb NOT NULL DEFAULT '[]'::jsonb,
    problem text,
    alerted smallint NOT NULL DEFAULT 0 CHECK (alerted BETWEEN 0 AND 3),
    notice text CHECK (notice IS NULL OR notice IN ('worse', 'fixed')),
    notice_at timestamptz,
    PRIMARY KEY (name, address, port)
);

CREATE TABLE IF NOT EXISTS domain_registrations (
    domain text PRIMARY KEY,
    checked_at timestamptz,
    state text NOT NULL DEFAULT 'new',
    expires_at timestamptz,
    registrar text,
    source text,
    problem text,
    alerted smallint NOT NULL DEFAULT 0 CHECK (alerted BETWEEN 0 AND 3),
    notice text CHECK (notice IS NULL OR notice IN ('worse', 'fixed')),
    notice_at timestamptz
);

CREATE TABLE IF NOT EXISTS domain_hidden (
    name text PRIMARY KEY,
    hidden_at timestamptz NOT NULL DEFAULT now(),
    hidden_by bigint
);

CREATE TABLE IF NOT EXISTS domain_round (
    id smallint PRIMARY KEY DEFAULT 1 CHECK (id = 1),
    started_at timestamptz,
    checked_at timestamptz,
    requested_at timestamptz,
    problem text
);

INSERT INTO domain_round (id) VALUES (1) ON CONFLICT (id) DO NOTHING;
