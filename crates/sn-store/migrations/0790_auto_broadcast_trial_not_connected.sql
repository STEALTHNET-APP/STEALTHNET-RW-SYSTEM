ALTER TABLE auto_broadcasts DROP CONSTRAINT auto_broadcasts_trigger_check;
ALTER TABLE auto_broadcasts ADD CONSTRAINT auto_broadcasts_trigger_check CHECK (
    trigger IN ('expiring', 'expired', 'trial_ended', 'no_purchase', 'not_connected', 'no_subscription',
                'trial_expiring', 'traffic_low', 'unpaid_order', 'first_purchase', 'idle', 'devices_full',
                'trial_not_connected')
);
