ALTER TABLE broadcast_images ADD COLUMN disk_name text;
ALTER TABLE broadcast_images ADD COLUMN disk_size bigint;
ALTER TABLE broadcast_images ADD COLUMN disk_sha256 bytea;

ALTER TABLE broadcast_images DROP CONSTRAINT broadcast_images_kind_check;
ALTER TABLE broadcast_images ADD CONSTRAINT broadcast_images_kind_check CHECK (
    (kind = 'photo'
        AND NOT in_telegram
        AND disk_name IS NULL
        AND content_type IN ('image/png', 'image/jpeg')
        AND octet_length(bytes) BETWEEN 1 AND 10000000
        AND duration IS NULL
        AND NOT streaming)
    OR (kind = 'video'
        AND NOT in_telegram
        AND disk_name IS NULL
        AND content_type = 'video/mp4'
        AND octet_length(bytes) BETWEEN 1 AND 50000000
        AND duration IS NOT NULL
        AND duration >= 0)
    OR (kind = 'video'
        AND NOT in_telegram
        AND disk_name IS NOT NULL
        AND content_type = 'video/mp4'
        AND octet_length(bytes) = 0
        AND duration IS NOT NULL
        AND duration >= 0)
    OR (kind = 'video'
        AND in_telegram
        AND disk_name IS NULL
        AND content_type = 'video/mp4'
        AND octet_length(bytes) = 0
        AND duration IS NOT NULL
        AND duration >= 0)
);

ALTER TABLE broadcast_images ADD CONSTRAINT broadcast_images_disk_check CHECK (
    CASE WHEN disk_name IS NULL
        THEN disk_size IS NULL AND disk_sha256 IS NULL
        ELSE disk_name ~ '^[0-9a-f]{32}\.mp4$'
            AND disk_size BETWEEN 1 AND 2147483648
            AND octet_length(disk_sha256) = 32
    END
);
CREATE UNIQUE INDEX broadcast_images_disk_name_idx ON broadcast_images (disk_name) WHERE disk_name IS NOT NULL;

CREATE TABLE broadcast_uploads (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    key uuid NOT NULL DEFAULT gen_random_uuid(),
    admin_id bigint REFERENCES admins (id) ON DELETE CASCADE,
    name text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 255),
    modified bigint NOT NULL DEFAULT 0,
    size bigint NOT NULL CHECK (size BETWEEN 1 AND 2147483648),
    received bigint NOT NULL DEFAULT 0 CHECK (received BETWEEN 0 AND size),
    created_at timestamptz NOT NULL DEFAULT now(),
    touched_at timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX broadcast_uploads_key_idx ON broadcast_uploads (key);
CREATE INDEX broadcast_uploads_touched_idx ON broadcast_uploads (touched_at);
