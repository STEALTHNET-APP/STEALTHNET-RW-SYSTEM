CREATE TABLE IF NOT EXISTS admin_bot_accounts (
    admin_id bigint PRIMARY KEY REFERENCES admins(id) ON DELETE CASCADE,
    telegram_id bigint NOT NULL CONSTRAINT admin_bot_accounts_id_check CHECK (telegram_id > 0),
    name text NOT NULL DEFAULT '',
    username text,
    linked_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT admin_bot_accounts_telegram_key UNIQUE (telegram_id)
);

CREATE TABLE IF NOT EXISTS admin_bot_links (
    admin_id bigint PRIMARY KEY REFERENCES admins(id) ON DELETE CASCADE,
    session_id bigint NOT NULL REFERENCES admin_sessions(id) ON DELETE CASCADE,
    code_hash bytea NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    expires_at timestamptz NOT NULL,
    CONSTRAINT admin_bot_links_code_key UNIQUE (code_hash)
);

CREATE INDEX IF NOT EXISTS admin_bot_links_session_idx ON admin_bot_links (session_id);
