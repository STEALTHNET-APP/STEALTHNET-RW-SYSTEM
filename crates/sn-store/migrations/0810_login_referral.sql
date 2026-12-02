ALTER TABLE client_login_requests ADD COLUMN referral text CHECK (referral ~ '^[A-Z0-9]{4,32}$');
