ALTER TABLE alert_channels DROP CONSTRAINT alert_channels_kind_check;
ALTER TABLE alert_channels ADD CONSTRAINT alert_channels_kind_check
    CHECK (kind IN ('discord', 'slack', 'email', 'webhook', 'telegram'));

ALTER TABLE alert_channels
    ADD COLUMN bot_username text,
    ADD COLUMN chat_id bigint,
    ADD COLUMN chat_title text,
    ADD COLUMN forum boolean NOT NULL DEFAULT false,
    ADD COLUMN by_topic boolean NOT NULL DEFAULT true,
    ADD COLUMN topics jsonb NOT NULL DEFAULT '{}'::jsonb,
    ADD COLUMN topics_problem text,
    ADD COLUMN topics_retry_at timestamptz,
    ADD COLUMN link_hash text,
    ADD COLUMN link_until timestamptz;

CREATE INDEX alert_channel_queue_sent_idx ON alert_channel_queue (channel_id, sent_at) WHERE status = 'sent';

CREATE TABLE ext_module_alerts (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    module_id text NOT NULL,
    reference text NOT NULL,
    event text NOT NULL CHECK (event IN ('won', 'contacts')),
    client_id bigint NOT NULL,
    title text NOT NULL,
    source text,
    note text,
    happened_at timestamptz NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    sent_at timestamptz,
    CONSTRAINT ext_module_alerts_reference_key UNIQUE (module_id, reference, event)
);
CREATE INDEX ext_module_alerts_due_idx ON ext_module_alerts (id) WHERE sent_at IS NULL;
CREATE INDEX ext_module_alerts_client_idx ON ext_module_alerts (client_id);
