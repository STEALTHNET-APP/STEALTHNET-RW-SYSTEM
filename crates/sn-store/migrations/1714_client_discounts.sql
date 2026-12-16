CREATE TABLE client_discounts (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    client_id bigint NOT NULL REFERENCES clients (id) ON DELETE CASCADE,
    percent smallint NOT NULL CHECK (percent BETWEEN 1 AND 90),
    once boolean NOT NULL DEFAULT false,
    tariff_ids bigint[] NOT NULL DEFAULT '{}' CHECK (cardinality(tariff_ids) <= 200),
    ends_at timestamptz,
    source text NOT NULL DEFAULT 'admin' CHECK (source IN ('admin', 'auto', 'import')),
    reason text,
    request_id text,
    created_by bigint REFERENCES admins (id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    revoked_at timestamptz,
    revoked_by bigint REFERENCES admins (id) ON DELETE SET NULL,
    CONSTRAINT client_discounts_request_key UNIQUE (request_id)
);
CREATE INDEX client_discounts_client_idx ON client_discounts (client_id, id DESC);
CREATE INDEX client_discounts_live_idx ON client_discounts (client_id) WHERE revoked_at IS NULL;

CREATE TABLE client_discount_uses (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    discount_id bigint NOT NULL REFERENCES client_discounts (id) ON DELETE CASCADE,
    order_id bigint NOT NULL REFERENCES orders (id) ON DELETE CASCADE,
    status text NOT NULL CHECK (status IN ('reserved', 'used', 'released')),
    reserved_until timestamptz,
    created_at timestamptz NOT NULL DEFAULT now(),
    used_at timestamptz,
    released_at timestamptz,
    CONSTRAINT client_discount_uses_order_key UNIQUE (order_id)
);
CREATE INDEX client_discount_uses_discount_idx ON client_discount_uses (discount_id, status);

ALTER TABLE auto_broadcast_promos DROP CONSTRAINT auto_broadcast_promos_days_check;
ALTER TABLE auto_broadcast_promos
    ADD COLUMN personal boolean NOT NULL DEFAULT false,
    ADD COLUMN once boolean NOT NULL DEFAULT true,
    ADD CONSTRAINT auto_broadcast_promos_days_check
        CHECK (days BETWEEN 1 AND 90 OR (personal AND days = 0)),
    ADD CONSTRAINT auto_broadcast_promos_personal_check CHECK (NOT personal OR amount_minor IS NULL);

ALTER TABLE auto_broadcast_codes DROP CONSTRAINT auto_broadcast_codes_days_check;
ALTER TABLE auto_broadcast_codes
    ADD COLUMN personal boolean NOT NULL DEFAULT false,
    ADD COLUMN once boolean NOT NULL DEFAULT true,
    ADD COLUMN discount_id bigint REFERENCES client_discounts (id) ON DELETE SET NULL,
    ADD CONSTRAINT auto_broadcast_codes_days_check
        CHECK (days BETWEEN 1 AND 90 OR (personal AND days = 0)),
    ADD CONSTRAINT auto_broadcast_codes_personal_check CHECK (NOT personal OR amount_minor IS NULL);
CREATE UNIQUE INDEX auto_broadcast_codes_discount_key ON auto_broadcast_codes (discount_id)
    WHERE discount_id IS NOT NULL;
