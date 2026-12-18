ALTER TABLE broadcasts ADD COLUMN site_video boolean NOT NULL DEFAULT false;
ALTER TABLE auto_broadcasts ADD COLUMN site_video boolean NOT NULL DEFAULT false;

ALTER TABLE broadcast_images ADD COLUMN poster_key uuid;
UPDATE broadcast_images SET poster_key = gen_random_uuid() WHERE poster IS NOT NULL;
ALTER TABLE broadcast_images ADD CONSTRAINT broadcast_images_poster_key_check CHECK ((poster IS NULL) = (poster_key IS NULL));
CREATE UNIQUE INDEX broadcast_images_poster_key_idx ON broadcast_images (poster_key) WHERE poster_key IS NOT NULL;

CREATE TABLE broadcast_posters (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    key uuid NOT NULL DEFAULT gen_random_uuid(),
    image_id bigint NOT NULL REFERENCES broadcast_images (id) ON DELETE CASCADE,
    content_type text NOT NULL CHECK (content_type IN ('image/png', 'image/jpeg')),
    bytes bytea NOT NULL CHECK (octet_length(bytes) BETWEEN 1 AND 1000000),
    at integer CHECK (at IS NULL OR at >= 0),
    created_by bigint REFERENCES admins (id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX broadcast_posters_key_idx ON broadcast_posters (key);
CREATE INDEX broadcast_posters_image_idx ON broadcast_posters (image_id);

ALTER TABLE broadcasts ADD COLUMN poster_id bigint REFERENCES broadcast_posters (id) ON DELETE SET NULL;
ALTER TABLE auto_broadcasts ADD COLUMN poster_id bigint REFERENCES broadcast_posters (id) ON DELETE SET NULL;
CREATE INDEX broadcasts_poster_idx ON broadcasts (poster_id) WHERE poster_id IS NOT NULL;
CREATE INDEX auto_broadcasts_poster_idx ON auto_broadcasts (poster_id) WHERE poster_id IS NOT NULL;
