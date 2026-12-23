ALTER TABLE referral_codes
    ADD COLUMN invited_view text CONSTRAINT referral_codes_invited_view_check
        CHECK (invited_view IN ('none', 'summary', 'list'));

CREATE TABLE referral_aliases (
    client_id bigint NOT NULL REFERENCES clients (id) ON DELETE CASCADE,
    referrer_id bigint NOT NULL REFERENCES clients (id) ON DELETE CASCADE,
    alias integer NOT NULL CHECK (alias >= 1000),
    shown_name text CHECK (char_length(shown_name) BETWEEN 1 AND 40),
    PRIMARY KEY (client_id, referrer_id),
    CONSTRAINT referral_aliases_alias_key UNIQUE (referrer_id, alias)
);
