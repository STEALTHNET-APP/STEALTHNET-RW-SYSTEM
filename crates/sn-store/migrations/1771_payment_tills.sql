ALTER TABLE payments ADD COLUMN till integer NOT NULL DEFAULT 1 CHECK (till > 0);
ALTER TABLE payments DROP CONSTRAINT payments_provider_txid_key;
ALTER TABLE payments ADD CONSTRAINT payments_provider_txid_key UNIQUE (provider, provider_txid, till);

ALTER TABLE saved_payment_methods ADD COLUMN till integer NOT NULL DEFAULT 1 CHECK (till > 0);

ALTER TABLE provider_subscriptions ADD COLUMN till integer NOT NULL DEFAULT 1 CHECK (till > 0);

ALTER TABLE webhook_inbox ADD COLUMN till integer NOT NULL DEFAULT 1 CHECK (till > 0);
