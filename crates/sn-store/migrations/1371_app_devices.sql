CREATE TABLE IF NOT EXISTS app_devices (
    device_hash bytea PRIMARY KEY,
    client_id bigint NOT NULL REFERENCES clients (id) ON DELETE CASCADE,
    fingerprint_hash bytea,
    network_hash bytea,
    platform text,
    device_model text,
    os_version text,
    app_version text,
    trial_order_id bigint REFERENCES orders (id) ON DELETE SET NULL,
    trial_started_at timestamptz,
    trial_ends_at timestamptz,
    trial_denied_reason text,
    bound_at timestamptz,
    pending_email text,
    pending_password_hash text,
    created_at timestamptz NOT NULL DEFAULT now(),
    last_seen_at timestamptz NOT NULL DEFAULT now()
);

CREATE UNIQUE INDEX IF NOT EXISTS app_devices_client_key ON app_devices (client_id);

CREATE INDEX IF NOT EXISTS app_devices_fingerprint_idx ON app_devices (fingerprint_hash)
    WHERE fingerprint_hash IS NOT NULL AND trial_started_at IS NOT NULL;

CREATE INDEX IF NOT EXISTS app_devices_network_idx ON app_devices (network_hash, trial_started_at)
    WHERE network_hash IS NOT NULL AND trial_started_at IS NOT NULL;

CREATE INDEX IF NOT EXISTS app_devices_order_idx ON app_devices (trial_order_id)
    WHERE trial_order_id IS NOT NULL;
