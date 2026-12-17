CREATE TABLE trial_variant_claims (
    kind text NOT NULL,
    value text NOT NULL,
    variant integer NOT NULL CHECK (variant >= 0),
    client_id bigint REFERENCES clients (id) ON DELETE SET NULL,
    claimed_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT trial_variant_claims_pkey PRIMARY KEY (kind, value, variant)
);

CREATE INDEX trial_variant_claims_client_idx ON trial_variant_claims (client_id) WHERE client_id IS NOT NULL;

ALTER TABLE app_devices ADD COLUMN trial_variant integer;
