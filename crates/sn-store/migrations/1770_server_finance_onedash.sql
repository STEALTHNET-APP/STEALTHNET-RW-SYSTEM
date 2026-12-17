ALTER TABLE server_finance_accounts DROP CONSTRAINT IF EXISTS server_finance_accounts_hoster_check;
ALTER TABLE server_finance_accounts ADD CONSTRAINT server_finance_accounts_hoster_check
    CHECK (hoster IN ('aeza', 'aeza_ru', 'timeweb', 'fourvps', 'vultr', 'onedash'));
