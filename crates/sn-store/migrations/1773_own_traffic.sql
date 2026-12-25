ALTER TABLE subscriptions ADD COLUMN own_traffic boolean NOT NULL DEFAULT false;

WITH held AS (
    SELECT s.id,
           s.traffic_limit_bytes - COALESCE(x.bytes, 0) AS volume,
           COALESCE(p.traffic_limit_bytes, t.traffic_limit_bytes, 0) AS usual,
           GREATEST(t.updated_at, (SELECT max(e.updated_at) FROM tariff_periods e WHERE e.tariff_id = t.id)) AS edited_at
    FROM subscriptions s
    JOIN tariffs t ON t.id = s.tariff_id
    LEFT JOIN tariff_periods p ON p.id = s.autorenew_period_id AND p.tariff_id = t.id
    LEFT JOIN subscription_extra_traffic x ON x.subscription_id = s.id
    WHERE s.ended_at IS NULL AND s.kind <> 'trial' AND s.traffic_limit_bytes IS NOT NULL
), delivered AS (
    SELECT DISTINCT ON (o.subscription_id)
           o.subscription_id, o.created_at, o.fulfilled_at,
           o.kind = 'admin_grant' AND o.intent ->> 'period_id' IS NULL AS free_term,
           CASE jsonb_typeof(o.snapshot #> '{traffic,limit_bytes}')
               WHEN 'number' THEN (o.snapshot #>> '{traffic,limit_bytes}')::numeric ELSE 0 END AS granted,
           CASE jsonb_typeof(o.plan #> '{target,traffic_limit_bytes}')
               WHEN 'number' THEN (o.plan #>> '{target,traffic_limit_bytes}')::numeric END
           - CASE jsonb_typeof(o.plan -> 'extra_traffic_bytes')
               WHEN 'number' THEN (o.plan ->> 'extra_traffic_bytes')::numeric ELSE 0 END AS volume
    FROM orders o
    JOIN held h ON h.id = o.subscription_id
    WHERE o.fulfilled_at IS NOT NULL AND o.kind NOT IN ('topup', 'module')
    ORDER BY o.subscription_id, o.fulfilled_at DESC, o.id DESC
), changed AS (
    SELECT DISTINCT ON (a.entity_id)
           a.entity_id AS subscription_id, a.created_at,
           CASE jsonb_typeof(a.details -> 'traffic_limit')
               WHEN 'number' THEN (a.details ->> 'traffic_limit')::numeric END AS volume
    FROM audit_log a
    WHERE a.entity_kind = 'subscription' AND a.action = 'subscription.change_limits'
      AND a.details -> 'traffic_limit' IS DISTINCT FROM a.details -> 'traffic_limit_before'
    ORDER BY a.entity_id, a.id DESC
)
UPDATE subscriptions s SET own_traffic = true
FROM held h
LEFT JOIN delivered d ON d.subscription_id = h.id
LEFT JOIN changed c ON c.subscription_id = h.id AND c.created_at > COALESCE(d.fulfilled_at, '-infinity')
WHERE s.id = h.id AND CASE
    WHEN c.volume <> COALESCE(d.volume, -1) THEN c.volume = h.volume AND c.volume <> h.usual
    ELSE d.free_term AND d.granted <> h.usual AND d.volume = h.volume AND h.edited_at <= d.created_at
END;
