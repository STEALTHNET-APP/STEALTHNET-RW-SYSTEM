CREATE TABLE leaving_switch (
    one boolean PRIMARY KEY DEFAULT true CHECK (one),
    enabled boolean NOT NULL,
    since timestamptz NOT NULL
);
INSERT INTO leaving_switch (enabled, since)
SELECT COALESCE(bool_or(enabled), false), COALESCE(max(updated_at), now())
FROM module_states WHERE module = 'leaving';

CREATE TABLE surveys (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    title text NOT NULL,
    occasion text NOT NULL
        CHECK (occasion IN ('manual', 'renewal_off', 'ticket_closed', 'first_purchase', 'leaving')),
    days integer NOT NULL DEFAULT 30 CHECK (days BETWEEN 1 AND 365),
    enabled boolean NOT NULL DEFAULT false,
    enabled_at timestamptz,
    version integer NOT NULL DEFAULT 1 CHECK (version > 0),
    created_at timestamptz NOT NULL DEFAULT now(),
    CHECK (NOT enabled OR enabled_at IS NOT NULL)
);
CREATE UNIQUE INDEX surveys_occasion_key ON surveys (occasion)
    WHERE enabled AND occasion IN ('renewal_off', 'ticket_closed', 'leaving');

CREATE TABLE survey_versions (
    survey_id bigint NOT NULL REFERENCES surveys (id) ON DELETE CASCADE,
    version integer NOT NULL CHECK (version > 0),
    body jsonb NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (survey_id, version)
);

CREATE TABLE survey_batches (
    broadcast_id bigint PRIMARY KEY REFERENCES broadcasts (id) ON DELETE CASCADE,
    survey_id bigint NOT NULL REFERENCES surveys (id) ON DELETE CASCADE,
    version integer NOT NULL,
    day date NOT NULL,
    locale text NOT NULL CHECK (locale IN ('ru', 'en')),
    since timestamptz NOT NULL,
    CONSTRAINT survey_batches_key UNIQUE (survey_id, version, day, locale, since),
    FOREIGN KEY (survey_id, version) REFERENCES survey_versions (survey_id, version) ON DELETE CASCADE
);

CREATE TABLE survey_invites (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    survey_id bigint NOT NULL REFERENCES surveys (id) ON DELETE CASCADE,
    version integer NOT NULL,
    client_id bigint NOT NULL REFERENCES clients (id) ON DELETE CASCADE,
    case_key text NOT NULL,
    state text NOT NULL
        CHECK (state IN ('waiting', 'skipped', 'open', 'done', 'declined', 'expired')),
    created_at timestamptz NOT NULL DEFAULT now(),
    due_at timestamptz NOT NULL,
    opened_at timestamptz,
    expires_at timestamptz,
    shown_at timestamptz,
    finished_at timestamptz,
    broadcast_id bigint REFERENCES broadcasts (id) ON DELETE SET NULL,
    draft text[] NOT NULL DEFAULT '{}',
    CONSTRAINT survey_invites_case_key UNIQUE (survey_id, client_id, case_key),
    FOREIGN KEY (survey_id, version) REFERENCES survey_versions (survey_id, version) ON DELETE CASCADE,
    CHECK ((state IN ('waiting', 'skipped')) = (opened_at IS NULL)),
    CHECK ((opened_at IS NULL) = (expires_at IS NULL)),
    CHECK ((state = 'done') = (finished_at IS NOT NULL))
);
CREATE INDEX survey_invites_client_idx ON survey_invites (client_id, opened_at);
CREATE INDEX survey_invites_survey_idx ON survey_invites (survey_id, opened_at);
CREATE INDEX survey_invites_waiting_idx ON survey_invites (due_at) WHERE state = 'waiting';
CREATE INDEX survey_invites_open_idx ON survey_invites (expires_at) WHERE state = 'open';
CREATE INDEX survey_invites_broadcast_idx ON survey_invites (broadcast_id) WHERE broadcast_id IS NOT NULL;

CREATE TABLE survey_answers (
    invite_id bigint NOT NULL REFERENCES survey_invites (id) ON DELETE CASCADE,
    question text NOT NULL,
    options text[] NOT NULL DEFAULT '{}',
    words text,
    answered_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (invite_id, question),
    CHECK (words IS NULL OR cardinality(options) = 0)
);

CREATE TABLE survey_optouts (
    client_id bigint PRIMARY KEY REFERENCES clients (id) ON DELETE CASCADE,
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE VIEW question_batches AS
SELECT l.broadcast_id,
    EXISTS (SELECT 1 FROM module_states m CROSS JOIN leaving_switch w
        WHERE m.module = 'leaving' AND m.enabled AND w.enabled
          AND GREATEST(m.updated_at, w.since) = l.since) AS open
FROM leaving_batches l
UNION ALL
SELECT b.broadcast_id,
    EXISTS (SELECT 1 FROM module_states m CROSS JOIN surveys s
        WHERE m.module = 'leaving' AND m.enabled AND s.id = b.survey_id AND s.enabled
          AND GREATEST(m.updated_at, s.enabled_at) = b.since) AS open
FROM survey_batches b;
