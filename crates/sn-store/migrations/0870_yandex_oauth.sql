ALTER TABLE oauth_requests DROP CONSTRAINT oauth_requests_provider_check;
ALTER TABLE oauth_requests ADD CONSTRAINT oauth_requests_provider_check
    CHECK (provider IN ('google', 'apple', 'yandex'));

ALTER TABLE client_identities DROP CONSTRAINT client_identities_kind_check;
ALTER TABLE client_identities ADD CONSTRAINT client_identities_kind_check
    CHECK (kind IN ('telegram', 'email', 'google', 'apple', 'yandex'));

ALTER TABLE trial_claims DROP CONSTRAINT trial_claims_kind_check;
ALTER TABLE trial_claims ADD CONSTRAINT trial_claims_kind_check
    CHECK (kind IN ('telegram', 'email', 'google', 'apple', 'yandex'));

ALTER TABLE site_signups DROP CONSTRAINT site_signups_via_check;
ALTER TABLE site_signups ADD CONSTRAINT site_signups_via_check
    CHECK (via IN ('password', 'code', 'google', 'apple', 'telegram', 'yandex'));

DROP INDEX client_identities_one_oauth_idx;
CREATE UNIQUE INDEX client_identities_one_oauth_idx ON client_identities (client_id, kind)
    WHERE kind IN ('google', 'apple', 'yandex');
