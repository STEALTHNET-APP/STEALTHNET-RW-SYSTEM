ALTER TABLE auto_broadcasts DROP CONSTRAINT auto_broadcasts_unit_check;
ALTER TABLE auto_broadcasts ADD CONSTRAINT auto_broadcasts_unit_check CHECK (unit IN ('minutes', 'hours', 'days'));
ALTER TABLE auto_broadcasts DROP CONSTRAINT auto_broadcasts_amount_check;
ALTER TABLE auto_broadcasts ADD CONSTRAINT auto_broadcasts_amount_check CHECK (
    amount >= 0
    AND amount <= CASE WHEN unit = 'minutes' THEN 10080 WHEN unit = 'hours' THEN 168 WHEN trigger = 'lapsed' THEN 365 ELSE 90 END
    AND (unit <> 'minutes' OR (trigger = 'expiring' AND amount >= 10))
);

ALTER TABLE broadcast_recipients ADD COLUMN not_after timestamptz;
CREATE INDEX broadcast_recipients_urgent_idx ON broadcast_recipients (channel, broadcast_id)
    WHERE state = 'pending' AND not_after IS NOT NULL;
