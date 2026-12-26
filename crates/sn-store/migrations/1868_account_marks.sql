CREATE TABLE account_marks (
    kind text NOT NULL CHECK (kind IN ('trial', 'channel_bonus', 'telegram_bonus')),
    hash bytea NOT NULL,
    variant integer NOT NULL DEFAULT -1 CHECK (variant >= -1),
    left_at timestamptz NOT NULL,
    CONSTRAINT account_marks_pkey PRIMARY KEY (kind, hash, variant)
);

CREATE TABLE app_device_marks (
    device_hash bytea PRIMARY KEY,
    fingerprint_hash bytea,
    network_hash bytea,
    trial_at timestamptz,
    free_started_at timestamptz,
    free_refresh_at timestamptz,
    free_used_bytes bigint NOT NULL DEFAULT 0 CHECK (free_used_bytes >= 0),
    left_at timestamptz NOT NULL,
    CONSTRAINT app_device_marks_free_check CHECK ((free_started_at IS NULL) = (free_refresh_at IS NULL))
);

CREATE INDEX app_device_marks_fingerprint_idx ON app_device_marks (fingerprint_hash)
    WHERE fingerprint_hash IS NOT NULL;
CREATE INDEX app_device_marks_network_idx ON app_device_marks (network_hash)
    WHERE network_hash IS NOT NULL;

ALTER TABLE app_free_access
    ADD COLUMN spent_bytes bigint NOT NULL DEFAULT 0 CHECK (spent_bytes >= 0);

UPDATE payments p SET provider_payload = p.provider_payload #- '{recurring,email}'
FROM provider_subscriptions s JOIN clients c ON c.id = s.client_id AND c.purged_at IS NOT NULL
WHERE p.id = s.first_payment_id AND p.provider_payload #> '{recurring,email}' IS NOT NULL;

UPDATE provider_subscriptions s SET email = ''
FROM clients c
WHERE c.id = s.client_id AND c.purged_at IS NOT NULL
    AND s.status IN ('cancelled', 'failed') AND s.email <> '';

UPDATE provider_subscriptions s SET check_at = now() + interval '30 days'
FROM clients c
WHERE c.id = s.client_id AND c.purged_at IS NOT NULL
    AND s.status = 'pending' AND s.check_at IS NULL;
