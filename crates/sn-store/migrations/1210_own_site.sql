CREATE TABLE IF NOT EXISTS own_site_files (
    path text PRIMARY KEY,
    content_type text NOT NULL,
    bytes bytea NOT NULL,
    sha256 text NOT NULL
);
