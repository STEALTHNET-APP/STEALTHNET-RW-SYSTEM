CREATE TABLE carryover_requests (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    client_id bigint NOT NULL REFERENCES clients (id) ON DELETE CASCADE,
    service text NOT NULL CHECK (char_length(btrim(service)) BETWEEN 1 AND 100),
    ends_on date NOT NULL,
    message text CHECK (message IS NULL OR char_length(message) BETWEEN 1 AND 1000),
    status text NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'approved', 'rejected', 'cancelled')),
    created_at timestamptz NOT NULL DEFAULT now(),
    decided_at timestamptz,
    decided_by bigint REFERENCES admins (id) ON DELETE SET NULL,
    days integer CHECK (days IS NULL OR days BETWEEN 1 AND 3650),
    tariff_name text,
    order_id bigint REFERENCES orders (id) ON DELETE SET NULL,
    answer text CHECK (answer IS NULL OR char_length(answer) BETWEEN 1 AND 500),
    CHECK ((status = 'open') = (decided_at IS NULL)),
    CHECK (status <> 'approved' OR days IS NOT NULL)
);

CREATE UNIQUE INDEX carryover_requests_open_key ON carryover_requests (client_id) WHERE status = 'open';
CREATE UNIQUE INDEX carryover_requests_approved_key ON carryover_requests (client_id) WHERE status = 'approved';
CREATE INDEX carryover_requests_list_idx ON carryover_requests (status, created_at DESC);

CREATE TABLE carryover_files (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    client_id bigint NOT NULL REFERENCES clients (id) ON DELETE CASCADE,
    request_id bigint REFERENCES carryover_requests (id) ON DELETE CASCADE,
    mime text NOT NULL CHECK (mime IN ('image/jpeg', 'image/png', 'image/webp')),
    size integer NOT NULL CHECK (size > 0),
    width integer CHECK (width > 0),
    height integer CHECK (height > 0),
    data bytea NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX carryover_files_request_idx ON carryover_files (request_id) WHERE request_id IS NOT NULL;
CREATE INDEX carryover_files_pending_idx ON carryover_files (client_id, created_at) WHERE request_id IS NULL;
