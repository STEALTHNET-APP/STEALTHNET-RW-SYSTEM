CREATE TABLE broadcast_lists (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    total integer NOT NULL CHECK (total > 0),
    created_by bigint REFERENCES admins (id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE broadcast_list_clients (
    list_id bigint NOT NULL REFERENCES broadcast_lists (id) ON DELETE CASCADE,
    client_id bigint NOT NULL REFERENCES clients (id) ON DELETE CASCADE,
    PRIMARY KEY (list_id, client_id)
);
CREATE INDEX broadcast_list_clients_client_idx ON broadcast_list_clients (client_id);
