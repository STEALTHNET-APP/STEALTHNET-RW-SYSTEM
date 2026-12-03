ALTER TABLE client_sessions ADD COLUMN telegram_id bigint CHECK (telegram_id > 0);
