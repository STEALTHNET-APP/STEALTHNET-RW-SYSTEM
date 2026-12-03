ALTER TABLE admins ADD COLUMN telegram_ids bigint[] NOT NULL DEFAULT '{}';

UPDATE admins SET telegram_ids = ARRAY[telegram_id] WHERE telegram_id IS NOT NULL;
