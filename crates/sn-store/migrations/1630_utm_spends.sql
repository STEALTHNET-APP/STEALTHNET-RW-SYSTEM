CREATE TABLE utm_spends (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    link_id bigint NOT NULL REFERENCES utm_links (id) ON DELETE CASCADE,
    spent_on date NOT NULL,
    amount_minor bigint NOT NULL CHECK (amount_minor > 0 AND amount_minor <= 100000000000),
    currency text NOT NULL CHECK (currency ~ '^[A-Z]{3}$'),
    note text CHECK (char_length(note) BETWEEN 1 AND 200),
    created_by bigint REFERENCES admins (id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX utm_spends_link_idx ON utm_spends (link_id, spent_on DESC, id DESC);
CREATE INDEX utm_spends_day_idx ON utm_spends (spent_on);
CREATE TRIGGER utm_spends_touch BEFORE UPDATE ON utm_spends FOR EACH ROW EXECUTE FUNCTION touch_updated_at();
