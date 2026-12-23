ALTER TABLE provider_subscriptions ADD COLUMN alias text;
ALTER TABLE provider_subscriptions ADD COLUMN activated_at timestamptz;
ALTER TABLE provider_subscriptions ADD COLUMN consent_at timestamptz;
ALTER TABLE provider_subscriptions ADD COLUMN consent_channel text;
ALTER TABLE provider_subscriptions ADD COLUMN consent_text text;

CREATE INDEX provider_subscriptions_alias_idx ON provider_subscriptions (provider, lower(alias)) WHERE alias IS NOT NULL;
