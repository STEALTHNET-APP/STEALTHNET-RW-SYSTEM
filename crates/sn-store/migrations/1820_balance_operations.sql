CREATE TABLE balance_operations (
    id uuid PRIMARY KEY,
    admin_id bigint REFERENCES admins (id) ON DELETE SET NULL,
    currency text NOT NULL,
    delta_minor bigint NOT NULL CHECK (delta_minor <> 0),
    reason text NOT NULL,
    notify boolean NOT NULL DEFAULT false,
    requested integer NOT NULL CHECK (requested > 0),
    created_at timestamptz NOT NULL DEFAULT now(),
    undone_at timestamptz,
    undone_by bigint REFERENCES admins (id) ON DELETE SET NULL
);
CREATE INDEX balance_operations_created_idx ON balance_operations (created_at DESC);

CREATE TABLE balance_operation_items (
    operation_id uuid NOT NULL REFERENCES balance_operations (id) ON DELETE CASCADE,
    client_id bigint NOT NULL REFERENCES clients (id) ON DELETE CASCADE,
    status text NOT NULL DEFAULT 'waiting'
        CHECK (status IN ('waiting', 'done', 'skipped', 'cancelled', 'undone', 'stuck')),
    problem text CHECK (problem IN ('not_enough', 'gone', 'failed')),
    balance_minor bigint,
    updated_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (operation_id, client_id)
);
CREATE INDEX balance_operation_items_status_idx ON balance_operation_items (operation_id, status, client_id);
CREATE INDEX balance_operation_items_client_idx ON balance_operation_items (client_id);
