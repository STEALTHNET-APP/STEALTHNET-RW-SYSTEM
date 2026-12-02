ALTER TABLE provider_subscriptions ADD COLUMN past_due_at timestamptz;

ALTER TABLE provider_subscriptions DROP CONSTRAINT provider_subscriptions_cancel_source_check;
ALTER TABLE provider_subscriptions ADD CONSTRAINT provider_subscriptions_cancel_source_check
    CHECK (cancel_source IN ('client', 'operator', 'provider', 'refund', 'tariff', 'block', 'chargeback', 'gone', 'past_due'));

CREATE INDEX provider_subscriptions_pending_check_idx ON provider_subscriptions (check_at)
    WHERE status = 'pending' AND check_at IS NOT NULL;

ALTER TABLE provider_subscription_charges ADD COLUMN next_charge_at timestamptz;
ALTER TABLE provider_subscription_charges ADD COLUMN found boolean NOT NULL DEFAULT false;
