UPDATE api_keys
SET permissions = permissions || ARRAY['clients_delete']
WHERE revoked_at IS NULL
  AND permissions @> ARRAY['clients_write', 'money']
  AND NOT permissions @> ARRAY['clients_delete'];

WITH hidden AS (
    SELECT id, role, permissions,
        CASE
            WHEN role = 'support' OR permissions <@ ARRAY['clients_read'] THEN ARRAY[]::text[]
            ELSE ARRAY(
                SELECT DISTINCT kept
                FROM unnest(
                    permissions || ARRAY['clients_read'] || CASE
                        WHEN 'marketing' = ANY (permissions)
                            THEN ARRAY['broadcast', 'promo', 'promolinks', 'gifts', 'contests', 'roulette', 'utm']
                        ELSE ARRAY[]::text[]
                    END
                ) AS kept
                WHERE kept NOT IN ('marketing', 'admins')
                ORDER BY kept
            )
        END AS shown
    FROM admins
    WHERE role IN ('support', 'readonly') AND permissions <> '{}'
), fixed AS (
    UPDATE admins
    SET role = CASE WHEN hidden.shown = '{}' THEN hidden.role ELSE 'custom' END,
        permissions = hidden.shown
    FROM hidden
    WHERE admins.id = hidden.id
    RETURNING admins.id, admins.role, admins.permissions
)
INSERT INTO audit_log (actor_kind, action, entity_kind, entity_id, details)
SELECT 'system', 'admin.access_changed', 'admin', hidden.id,
    jsonb_build_object(
        'from', jsonb_build_object('role', hidden.role, 'permissions', hidden.permissions, 'utm_links', NULL),
        'to', jsonb_build_object('role', fixed.role, 'permissions', fixed.permissions, 'utm_links', NULL)
    )
FROM hidden
JOIN fixed ON fixed.id = hidden.id;
