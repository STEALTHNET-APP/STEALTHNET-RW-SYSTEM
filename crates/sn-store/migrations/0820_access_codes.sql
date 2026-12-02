CREATE TABLE client_access_codes (
    code_hash bytea PRIMARY KEY CHECK (octet_length(code_hash) = 32),
    client_id bigint NOT NULL REFERENCES clients (id) ON DELETE CASCADE,
    source text NOT NULL,
    run_id bigint REFERENCES import_runs (id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    used_at timestamptz
);
CREATE INDEX client_access_codes_open_idx ON client_access_codes (client_id) WHERE used_at IS NULL;

ALTER TABLE client_sessions DROP CONSTRAINT client_sessions_scope_check;
ALTER TABLE client_sessions ADD CONSTRAINT client_sessions_scope_check
    CHECK (scope IN ('full', 'subscription_view', 'password_change', 'link_login'));

ALTER TABLE client_login_requests ADD COLUMN link_login boolean NOT NULL DEFAULT false;
