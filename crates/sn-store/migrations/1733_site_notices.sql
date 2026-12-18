CREATE TABLE client_site_notices (
    id bigserial PRIMARY KEY,
    client_id bigint NOT NULL REFERENCES clients (id) ON DELETE CASCADE,
    kind text NOT NULL,
    origin text NOT NULL,
    text text NOT NULL,
    button_text text,
    button_path text,
    card boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT now(),
    seen_at timestamptz,
    closed_at timestamptz,
    clicked_at timestamptz,
    CONSTRAINT client_site_notices_origin_key UNIQUE (client_id, origin)
);
CREATE INDEX client_site_notices_feed_idx ON client_site_notices (client_id, created_at DESC, id DESC);
CREATE INDEX client_site_notices_created_idx ON client_site_notices (created_at);
