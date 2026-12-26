ALTER TABLE subscription_extra_traffic
    ADD COLUMN known_base bigint CHECK (known_base > 0);

CREATE TABLE extra_traffic_returns (
    subscription_id bigint PRIMARY KEY REFERENCES subscriptions (id) ON DELETE CASCADE,
    bytes bigint NOT NULL CHECK (bytes >= 0),
    limit_from bigint NOT NULL CHECK (limit_from > 0),
    limit_to bigint NOT NULL CHECK (limit_to > limit_from),
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX extra_traffic_orders_pending_idx ON extra_traffic_orders (subscription_id)
    WHERE applied_at IS NULL;

WITH edits AS (
    SELECT a.entity_id AS tariff_id, a.created_at AS at,
           NOT EXISTS (SELECT 1 FROM audit_log u
                       WHERE u.entity_kind = 'tariff' AND u.entity_id = a.entity_id
                         AND u.action = 'tariff.update' AND u.created_at > a.created_at) AS latest
    FROM audit_log a
    WHERE a.action = 'tariff.apply' AND a.entity_kind = 'tariff'
      AND a.details #> '{report,traffic}' = 'true'
), held AS (
    SELECT s.id, s.tariff_id, s.synced_at, s.traffic_limit_bytes AS seen,
           COALESCE(p.traffic_limit_bytes, t.traffic_limit_bytes) AS usual,
           COALESCE(x.bytes, 0) AS extra
    FROM subscriptions s
    JOIN tariffs t ON t.id = s.tariff_id
    LEFT JOIN tariff_periods p ON p.id = s.autorenew_period_id AND p.tariff_id = t.id
    LEFT JOIN subscription_extra_traffic x ON x.subscription_id = s.id
    WHERE s.ended_at IS NULL AND s.kind <> 'trial' AND NOT s.own_traffic
      AND s.remna_user_id IS NOT NULL AND s.remna_missing_at IS NULL
      AND s.id IN (SELECT e.subscription_id FROM extra_traffic_orders e WHERE e.applied_at IS NOT NULL)
), subs AS (
    SELECT h.id, h.tariff_id, h.usual, h.extra,
           CASE WHEN EXISTS (SELECT 1 FROM edits e WHERE e.tariff_id = h.tariff_id AND e.at > h.synced_at)
               THEN h.usual ELSE h.seen END AS volume
    FROM held h
    WHERE h.usual > 0 AND h.seen > 0
), journal AS (
    SELECT s.id, a.created_at AS at, a.action = 'subscription.change_limits' AS manual,
           CASE WHEN jsonb_typeof(a.details -> 'traffic_limit_before') = 'number'
               THEN (a.details ->> 'traffic_limit_before')::numeric END AS before,
           CASE WHEN jsonb_typeof(a.details -> 'traffic_limit') = 'number'
               THEN (a.details ->> 'traffic_limit')::numeric END AS after
    FROM audit_log a
    JOIN subs s ON s.id = a.entity_id
    WHERE a.entity_kind = 'subscription'
      AND a.action IN ('subscription.extra_traffic_settled', 'subscription.change_limits')
), steps AS (
    SELECT s.id, COALESCE(o.plan_applied_at, o.fulfilled_at) AS at, true AS fresh, false AS refunded,
           NULL::numeric AS before,
           CASE WHEN o.plan_applied_at IS NOT NULL
                 AND jsonb_typeof(o.plan #> '{target,traffic_limit_bytes}') = 'number'
               THEN (o.plan #>> '{target,traffic_limit_bytes}')::numeric END AS after
    FROM orders o
    JOIN subs s ON s.id = o.subscription_id
    WHERE o.kind NOT IN ('topup', 'module') AND COALESCE(o.plan_applied_at, o.fulfilled_at) IS NOT NULL
    UNION ALL
    SELECT s.id, e.applied_at, false, o.status = 'refunded', e.limit_target - e.bytes, e.limit_target
    FROM extra_traffic_orders e
    JOIN subs s ON s.id = e.subscription_id
    JOIN orders o ON o.id = e.order_id
    WHERE e.applied_at IS NOT NULL
    UNION ALL
    SELECT j.id, j.at, j.manual AND j.before <> j.after, false,
           CASE WHEN NOT j.manual OR j.before = j.after THEN j.before END, j.after
    FROM journal j
    UNION ALL
    SELECT s.id, 'infinity', false, false, s.volume, NULL
    FROM subs s
), marked AS (
    SELECT st.*, max(st.at) FILTER (WHERE st.fresh) OVER (PARTITION BY st.id) AS renewed
    FROM steps st
), chain AS (
    SELECT m.id, m.at, m.before, lag(m.at) OVER w AS since, lag(m.after) OVER w AS known,
           bool_or(m.refunded) OVER (PARTITION BY m.id) AS refunded
    FROM marked m
    WHERE m.renewed IS NULL OR m.at >= m.renewed
    WINDOW w AS (PARTITION BY m.id ORDER BY m.at, m.fresh DESC)
), points AS (
    SELECT c.id, c.at, c.before, c.refunded, c.known IS NOT NULL AS clear,
           c.before IS DISTINCT FROM c.known AS moved,
           EXISTS (SELECT 1 FROM edits e
                   WHERE e.tariff_id = s.tariff_id AND e.at > c.since AND e.at < c.at) AS edited,
           c.before <> s.usual
               AND EXISTS (SELECT 1 FROM edits e
                           WHERE e.tariff_id = s.tariff_id AND e.at > c.since AND e.at < c.at
                             AND e.latest) AS foreign_limit
    FROM chain c
    JOIN subs s ON s.id = c.id
    WHERE c.since IS NOT NULL AND c.before > 0
), bases AS (
    SELECT DISTINCT ON (s.id) s.id, s.usual, s.extra, s.volume, p.before AS base,
           p.clear AND NOT p.refunded AND NOT p.foreign_limit
               AND CASE WHEN p.moved THEN p.edited OR p.before = s.usual ELSE p.edited END AS sure
    FROM points p
    JOIN subs s ON s.id = p.id
    WHERE p.moved OR (p.before = s.usual AND (p.edited OR p.at = 'infinity'))
    ORDER BY s.id, p.moved OR p.edited DESC, p.at DESC
), returned AS (
    INSERT INTO extra_traffic_returns (subscription_id, bytes, limit_from, limit_to)
    SELECT b.id, b.extra, b.volume, b.base + b.extra
    FROM bases b
    WHERE b.sure AND b.base + b.extra > b.volume AND (b.extra > 0 OR b.base = b.usual)
)
UPDATE subscription_extra_traffic x SET known_base = b.base
FROM bases b
WHERE x.subscription_id = b.id AND NOT b.sure AND b.volume < b.base + b.extra;
