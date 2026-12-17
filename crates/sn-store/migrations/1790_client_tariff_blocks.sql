CREATE TABLE client_tariff_blocks (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    client_id bigint NOT NULL REFERENCES clients (id) ON DELETE CASCADE,
    tariff_id bigint NOT NULL REFERENCES tariffs (id) ON DELETE CASCADE,
    reason text CHECK (char_length(reason) BETWEEN 1 AND 300 AND reason !~ '[<>]'),
    created_by bigint REFERENCES admins (id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT client_tariff_blocks_client_tariff_key UNIQUE (client_id, tariff_id)
);
