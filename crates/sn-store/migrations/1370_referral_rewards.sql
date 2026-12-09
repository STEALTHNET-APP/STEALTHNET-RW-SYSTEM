CREATE TABLE referral_terms (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    model text NOT NULL CHECK (model IN ('percent', 'gift')),
    gift jsonb NOT NULL,
    skip_promo boolean NOT NULL DEFAULT true,
    admin_id bigint REFERENCES admins (id) ON DELETE SET NULL,
    since timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX referral_terms_since_idx ON referral_terms (since DESC, id DESC);

CREATE TABLE referral_rewards (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    referral_id bigint NOT NULL REFERENCES clients (id),
    referrer_id bigint NOT NULL REFERENCES clients (id),
    payment_id bigint NOT NULL REFERENCES payments (id),
    gift jsonb NOT NULL,
    days integer NOT NULL CHECK (days > 0),
    status text NOT NULL CHECK (status IN ('waiting', 'issuing', 'issued', 'canceled', 'failed')),
    reason text,
    error text,
    subscription_id bigint REFERENCES subscriptions (id) ON DELETE SET NULL,
    order_id bigint REFERENCES orders (id) ON DELETE SET NULL,
    told boolean NOT NULL DEFAULT false,
    try_at timestamptz NOT NULL DEFAULT now(),
    issued_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT referral_rewards_referral_key UNIQUE (referral_id),
    CONSTRAINT referral_rewards_self_check CHECK (referral_id <> referrer_id)
);
CREATE INDEX referral_rewards_referrer_idx ON referral_rewards (referrer_id, id DESC);
CREATE INDEX referral_rewards_payment_idx ON referral_rewards (payment_id);
CREATE INDEX referral_rewards_open_idx ON referral_rewards (try_at, id) WHERE status IN ('waiting', 'issuing');
CREATE TRIGGER referral_rewards_touch BEFORE UPDATE ON referral_rewards FOR EACH ROW EXECUTE FUNCTION touch_updated_at();
