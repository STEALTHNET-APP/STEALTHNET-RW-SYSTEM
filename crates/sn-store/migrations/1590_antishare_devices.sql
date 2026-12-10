ALTER TABLE antishare_devices ADD COLUMN IF NOT EXISTS hwid text;

DELETE FROM antishare_devices;
DELETE FROM antishare_episodes WHERE kind = 'device';
UPDATE antishare_state SET devices_at = NULL WHERE id = 1;

UPDATE antishare_cases c SET score = kept.score, reasons = kept.reasons
FROM (
    SELECT d.subscription_id,
           CASE WHEN bool_or(r.kind <> 'hosting')
               THEN round(round(100 - 100 * exp(sum(ln(1 - LEAST(r.points, 99) / 100))), 6))::integer
               ELSE 0 END AS score,
           CASE WHEN bool_or(r.kind <> 'hosting')
               THEN jsonb_agg(r.reason ORDER BY r.place)
               ELSE '[]'::jsonb END AS reasons
    FROM antishare_cases d
    LEFT JOIN LATERAL (
        SELECT x.reason, x.place, x.reason ->> 'kind' AS kind, (x.reason ->> 'points')::numeric AS points
        FROM jsonb_array_elements(d.reasons) WITH ORDINALITY AS x (reason, place)
        WHERE x.reason ->> 'kind' <> 'device'
    ) r ON true
    WHERE d.decision IS NULL AND d.reasons @> '[{"kind": "device"}]'
    GROUP BY d.subscription_id
) kept
WHERE c.subscription_id = kept.subscription_id;

DELETE FROM antishare_cases c
WHERE c.decision IS NULL AND c.score = 0
  AND c.warned_at IS NULL AND c.dropped_at IS NULL AND c.counted_from IS NULL
  AND NOT EXISTS (SELECT 1 FROM antishare_episodes e WHERE e.subscription_id = c.subscription_id);
