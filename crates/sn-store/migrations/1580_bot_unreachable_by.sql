ALTER TABLE clients ADD COLUMN IF NOT EXISTS bot_unreachable_by bigint;

CREATE INDEX IF NOT EXISTS clients_bot_unreachable_by_idx
    ON clients (bot_unreachable_by) WHERE bot_unreachable_by IS NOT NULL;

UPDATE clients c SET bot_unreachable = false
WHERE c.bot_unreachable
  AND 'Чат с клиентом не найден' = (
      SELECT r.error FROM broadcast_recipients r
      WHERE r.client_id = c.id AND r.channel = 'bot' AND r.state IN ('sent', 'blocked')
      ORDER BY r.done_at DESC NULLS LAST, r.broadcast_id DESC
      LIMIT 1
  );
