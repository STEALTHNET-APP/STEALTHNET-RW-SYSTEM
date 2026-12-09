CREATE TABLE IF NOT EXISTS automation_rules (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name text NOT NULL CHECK (btrim(name) <> ''),
    enabled boolean NOT NULL DEFAULT false,
    trigger jsonb NOT NULL,
    conditions jsonb NOT NULL DEFAULT '{"match": "all", "items": []}'::jsonb,
    steps jsonb NOT NULL DEFAULT '[]'::jsonb,
    cooldown_hours integer NOT NULL DEFAULT 24 CHECK (cooldown_hours BETWEEN 0 AND 720),
    run_limit integer NOT NULL DEFAULT 20 CHECK (run_limit BETWEEN 1 AND 500),
    stop_if_paid boolean NOT NULL DEFAULT true,
    stop_if_support boolean NOT NULL DEFAULT true,
    template text,
    armed_at timestamptz,
    armed_by bigint REFERENCES admins (id) ON DELETE SET NULL,
    paused_at timestamptz,
    paused_reason text,
    created_by bigint REFERENCES admins (id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS automation_rules_enabled_idx ON automation_rules (id) WHERE enabled;
DROP TRIGGER IF EXISTS automation_rules_touch ON automation_rules;
CREATE TRIGGER automation_rules_touch BEFORE UPDATE ON automation_rules FOR EACH ROW EXECUTE FUNCTION touch_updated_at();

CREATE TABLE IF NOT EXISTS automation_fires (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    rule_id bigint REFERENCES automation_rules (id) ON DELETE SET NULL,
    rule_name text NOT NULL,
    client_id bigint NOT NULL REFERENCES clients (id) ON DELETE CASCADE,
    subscription_id bigint REFERENCES subscriptions (id) ON DELETE SET NULL,
    case_key text,
    source text NOT NULL CHECK (source IN ('event', 'scan', 'manual')),
    facts jsonb NOT NULL DEFAULT '{}'::jsonb,
    fired_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT automation_fires_case_key UNIQUE (rule_id, case_key)
);
CREATE INDEX IF NOT EXISTS automation_fires_rule_idx ON automation_fires (rule_id, fired_at DESC);
CREATE INDEX IF NOT EXISTS automation_fires_client_idx ON automation_fires (client_id, rule_id, fired_at DESC);
CREATE INDEX IF NOT EXISTS automation_fires_time_idx ON automation_fires (fired_at DESC, id DESC);
CREATE INDEX IF NOT EXISTS automation_fires_subscription_idx ON automation_fires (subscription_id, rule_id, id DESC);

CREATE TABLE IF NOT EXISTS automation_steps (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    fire_id bigint NOT NULL REFERENCES automation_fires (id) ON DELETE CASCADE,
    position smallint NOT NULL CHECK (position BETWEEN 1 AND 5),
    action jsonb NOT NULL,
    due_at timestamptz NOT NULL,
    next_at timestamptz NOT NULL,
    state text NOT NULL DEFAULT 'waiting' CHECK (state IN ('waiting', 'done', 'skipped', 'canceled', 'failed')),
    attempts smallint NOT NULL DEFAULT 0,
    note text,
    done_at timestamptz,
    CONSTRAINT automation_steps_position_key UNIQUE (fire_id, position)
);
CREATE INDEX IF NOT EXISTS automation_steps_next_idx ON automation_steps (next_at, id) WHERE state = 'waiting';

CREATE TABLE IF NOT EXISTS automation_measures (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    subscription_id bigint NOT NULL REFERENCES subscriptions (id) ON DELETE CASCADE,
    client_id bigint NOT NULL REFERENCES clients (id) ON DELETE CASCADE,
    step_id bigint REFERENCES automation_steps (id) ON DELETE SET NULL,
    rule_id bigint REFERENCES automation_rules (id) ON DELETE SET NULL,
    rule_name text NOT NULL,
    kind text NOT NULL CHECK (kind IN ('disable', 'squad')),
    squad_uuid uuid,
    previous_squads jsonb NOT NULL DEFAULT '[]'::jsonb,
    applied_at timestamptz NOT NULL DEFAULT now(),
    lifted_at timestamptz,
    lift_note text,
    CONSTRAINT automation_measures_squad_check CHECK ((kind = 'squad') = (squad_uuid IS NOT NULL))
);
CREATE UNIQUE INDEX IF NOT EXISTS automation_measures_active_key ON automation_measures (subscription_id, kind) WHERE lifted_at IS NULL;
CREATE INDEX IF NOT EXISTS automation_measures_client_idx ON automation_measures (client_id, applied_at DESC);

CREATE TABLE IF NOT EXISTS automation_notices (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    rule_id bigint REFERENCES automation_rules (id) ON DELETE SET NULL,
    rule_name text NOT NULL,
    client_id bigint REFERENCES clients (id) ON DELETE CASCADE,
    subscription_id bigint REFERENCES subscriptions (id) ON DELETE SET NULL,
    kind text NOT NULL CHECK (kind IN ('step', 'paused', 'limited')),
    note text,
    created_at timestamptz NOT NULL DEFAULT now(),
    sent_at timestamptz
);
CREATE INDEX IF NOT EXISTS automation_notices_pending_idx ON automation_notices (id) WHERE sent_at IS NULL;
CREATE INDEX IF NOT EXISTS automation_notices_rule_idx ON automation_notices (rule_id, kind, created_at DESC);
