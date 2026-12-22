CREATE TABLE IF NOT EXISTS theme_files (
    theme text NOT NULL,
    path text NOT NULL,
    content_type text NOT NULL,
    bytes bytea NOT NULL,
    sha256 text NOT NULL,
    PRIMARY KEY (theme, path)
);
