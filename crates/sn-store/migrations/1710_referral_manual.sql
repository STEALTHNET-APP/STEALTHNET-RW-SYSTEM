CREATE INDEX balance_entries_referral_manual_idx ON balance_entries (currency) INCLUDE (delta_minor)
    WHERE wallet = 'referral' AND kind = 'admin_adjust';
