CREATE TABLE IF NOT EXISTS channel_members (
    telegram_id bigint PRIMARY KEY,
    chat_id bigint NOT NULL,
    member boolean NOT NULL,
    checked_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS channel_reminders (
    telegram_id bigint PRIMARY KEY,
    sent_at timestamptz NOT NULL DEFAULT now()
);
