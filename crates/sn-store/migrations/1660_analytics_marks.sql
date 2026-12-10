CREATE TABLE payment_outages (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    provider text NOT NULL CHECK (provider <> ''),
    sign text NOT NULL CHECK (sign IN ('invoice', 'unpaid')),
    started_at timestamptz NOT NULL,
    alerted_at timestamptz NOT NULL,
    ended_at timestamptz,
    CONSTRAINT payment_outages_time_check CHECK (ended_at IS NULL OR ended_at >= started_at)
);
CREATE UNIQUE INDEX payment_outages_open_idx ON payment_outages (provider) WHERE ended_at IS NULL;
CREATE INDEX payment_outages_started_idx ON payment_outages (started_at);

CREATE TABLE analytics_marks (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    day date NOT NULL,
    text text NOT NULL CHECK (btrim(text) <> '' AND char_length(text) <= 120),
    created_by bigint REFERENCES admins (id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX analytics_marks_day_idx ON analytics_marks (day);
CREATE TRIGGER analytics_marks_touch BEFORE UPDATE ON analytics_marks FOR EACH ROW EXECUTE FUNCTION touch_updated_at();
