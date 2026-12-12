ALTER TABLE client_identities DROP CONSTRAINT client_identities_kind_check;
ALTER TABLE client_identities ADD CONSTRAINT client_identities_kind_check
    CHECK (kind IN ('telegram', 'email', 'google', 'apple', 'yandex', 'clerk'));

ALTER TABLE trial_claims DROP CONSTRAINT trial_claims_kind_check;
ALTER TABLE trial_claims ADD CONSTRAINT trial_claims_kind_check
    CHECK (kind IN ('telegram', 'email', 'google', 'apple', 'yandex', 'clerk'));

ALTER TABLE site_signups DROP CONSTRAINT site_signups_via_check;
ALTER TABLE site_signups ADD CONSTRAINT site_signups_via_check
    CHECK (via IN ('password', 'code', 'google', 'apple', 'telegram', 'yandex', 'clerk'));

DROP INDEX client_identities_one_oauth_idx;
CREATE UNIQUE INDEX client_identities_one_oauth_idx ON client_identities (client_id, kind)
    WHERE kind IN ('google', 'apple', 'yandex', 'clerk');
