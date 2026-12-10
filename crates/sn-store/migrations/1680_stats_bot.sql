CREATE TABLE IF NOT EXISTS stats_bot_people (
    telegram_id bigint PRIMARY KEY CHECK (telegram_id > 0),
    name text NOT NULL,
    username text,
    sources text[] NOT NULL,
    paused boolean NOT NULL DEFAULT false,
    last_at timestamptz,
    last_request text,
    created_by bigint REFERENCES admins (id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS stats_bot_waiting (
    telegram_id bigint PRIMARY KEY CHECK (telegram_id > 0),
    name text NOT NULL,
    username text,
    asked_at timestamptz NOT NULL DEFAULT now()
);

ALTER TABLE admins ADD COLUMN IF NOT EXISTS utm_sources text[];
