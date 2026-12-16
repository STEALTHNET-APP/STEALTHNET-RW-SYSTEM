ALTER TABLE broadcasts DROP CONSTRAINT broadcasts_channel_check;
ALTER TABLE broadcasts ADD CONSTRAINT broadcasts_channel_check CHECK (channel IN ('bot', 'email', 'both', 'site'));

ALTER TABLE broadcasts ADD COLUMN on_site boolean;
ALTER TABLE broadcasts ADD COLUMN site_card boolean NOT NULL DEFAULT false;
ALTER TABLE broadcasts ADD COLUMN site_until timestamptz;
ALTER TABLE broadcasts ADD COLUMN site_everyone boolean NOT NULL DEFAULT false;
ALTER TABLE broadcasts ADD COLUMN site_total integer NOT NULL DEFAULT 0 CHECK (site_total >= 0);
ALTER TABLE broadcasts ADD CONSTRAINT broadcasts_site_check CHECK (channel <> 'site' OR COALESCE(on_site, false));

CREATE INDEX broadcasts_site_idx ON broadcasts (started_at DESC, id DESC) WHERE on_site AND site_everyone;

CREATE TABLE broadcast_site_clients (
    client_id bigint NOT NULL REFERENCES clients (id) ON DELETE CASCADE,
    broadcast_id bigint NOT NULL REFERENCES broadcasts (id) ON DELETE CASCADE,
    added_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (client_id, broadcast_id)
);
CREATE INDEX broadcast_site_clients_broadcast_idx ON broadcast_site_clients (broadcast_id);

CREATE TABLE broadcast_site_marks (
    client_id bigint NOT NULL REFERENCES clients (id) ON DELETE CASCADE,
    broadcast_id bigint NOT NULL REFERENCES broadcasts (id) ON DELETE CASCADE,
    seen_at timestamptz NOT NULL DEFAULT now(),
    closed_at timestamptz,
    clicked_at timestamptz,
    PRIMARY KEY (client_id, broadcast_id)
);
CREATE INDEX broadcast_site_marks_broadcast_idx ON broadcast_site_marks (broadcast_id);

CREATE TABLE client_news_reads (
    client_id bigint PRIMARY KEY REFERENCES clients (id) ON DELETE CASCADE,
    read_until timestamptz NOT NULL
);
