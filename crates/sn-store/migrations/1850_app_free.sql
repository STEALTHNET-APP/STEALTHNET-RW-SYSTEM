CREATE TABLE app_free_access (
    client_id bigint PRIMARY KEY REFERENCES clients (id) ON DELETE CASCADE,
    entered_at timestamptz NOT NULL,
    seen_at timestamptz NOT NULL,
    status text NOT NULL DEFAULT 'idle',
    remna_user_id bigint,
    remna_username text,
    short_uuid text,
    squad uuid,
    device_limit integer CHECK (device_limit >= 0),
    traffic_limit_bytes bigint CHECK (traffic_limit_bytes >= 0),
    traffic_used_bytes bigint NOT NULL DEFAULT 0 CHECK (traffic_used_bytes >= 0),
    period_started_at timestamptz,
    refresh_at timestamptz,
    bound_at timestamptz,
    synced_at timestamptz,
    retry_at timestamptz,
    CONSTRAINT app_free_access_status_check CHECK (status IN ('idle', 'active', 'stopping', 'paused')),
    CONSTRAINT app_free_access_issued_check CHECK (status = 'idle' OR (
        remna_user_id IS NOT NULL AND squad IS NOT NULL AND traffic_limit_bytes IS NOT NULL
        AND period_started_at IS NOT NULL AND refresh_at IS NOT NULL))
);

CREATE INDEX app_free_access_refresh_idx ON app_free_access (refresh_at) WHERE status = 'active';
CREATE INDEX app_free_access_stopping_idx ON app_free_access (client_id) WHERE status = 'stopping';

CREATE TABLE app_key_sessions (
    session_id bigint PRIMARY KEY REFERENCES client_sessions (id) ON DELETE CASCADE,
    subscription_id bigint NOT NULL REFERENCES subscriptions (id) ON DELETE CASCADE,
    short_uuid text NOT NULL,
    order_id bigint REFERENCES orders (id) ON DELETE SET NULL
);

CREATE INDEX app_key_sessions_subscription_idx ON app_key_sessions (subscription_id);
CREATE INDEX app_key_sessions_order_idx ON app_key_sessions (order_id) WHERE order_id IS NOT NULL;

ALTER TABLE client_sessions DROP CONSTRAINT client_sessions_scope_check;
ALTER TABLE client_sessions ADD CONSTRAINT client_sessions_scope_check
    CHECK (scope IN ('full', 'subscription_view', 'password_change', 'link_login', 'app_key'));
