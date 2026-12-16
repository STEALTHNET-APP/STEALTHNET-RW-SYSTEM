ALTER TABLE broadcast_images DROP CONSTRAINT broadcast_images_kind_check;

ALTER TABLE broadcast_images ADD COLUMN in_telegram boolean NOT NULL DEFAULT false;
ALTER TABLE broadcast_images ADD COLUMN telegram_size bigint;
ALTER TABLE broadcast_images ADD COLUMN poster bytea;

ALTER TABLE broadcast_images ADD CONSTRAINT broadcast_images_kind_check CHECK (
    (kind = 'photo'
        AND NOT in_telegram
        AND content_type IN ('image/png', 'image/jpeg')
        AND octet_length(bytes) BETWEEN 1 AND 10000000
        AND duration IS NULL
        AND NOT streaming)
    OR (kind = 'video'
        AND NOT in_telegram
        AND content_type = 'video/mp4'
        AND octet_length(bytes) BETWEEN 1 AND 50000000
        AND duration IS NOT NULL
        AND duration >= 0)
    OR (kind = 'video'
        AND in_telegram
        AND content_type = 'video/mp4'
        AND octet_length(bytes) = 0
        AND duration IS NOT NULL
        AND duration >= 0)
);

ALTER TABLE broadcast_images ADD CONSTRAINT broadcast_images_telegram_check CHECK (
    CASE WHEN in_telegram
        THEN (telegram_size IS NULL OR telegram_size > 0)
            AND (poster IS NULL OR octet_length(poster) BETWEEN 1 AND 1000000)
        ELSE telegram_size IS NULL AND poster IS NULL
    END
);

CREATE TABLE broadcast_video_files (
    image_id bigint NOT NULL REFERENCES broadcast_images (id) ON DELETE CASCADE,
    bot_id bigint NOT NULL,
    file_id text NOT NULL CHECK (file_id <> ''),
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (image_id, bot_id)
);

CREATE TABLE broadcast_video_requests (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    code_hash text NOT NULL,
    bot_id bigint NOT NULL,
    admin_id bigint NOT NULL REFERENCES admins (id) ON DELETE CASCADE,
    image_id bigint REFERENCES broadcast_images (id) ON DELETE CASCADE,
    user_id bigint,
    note text CHECK (note IN ('file', 'gif', 'other')),
    done boolean NOT NULL DEFAULT false,
    expires_at timestamptz NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT broadcast_video_requests_code_key UNIQUE (code_hash),
    CONSTRAINT broadcast_video_requests_done_check CHECK (NOT done OR image_id IS NOT NULL)
);

CREATE INDEX broadcast_video_requests_open_idx ON broadcast_video_requests (bot_id, user_id) WHERE NOT done;
