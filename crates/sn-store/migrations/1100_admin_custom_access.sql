ALTER TABLE admins DROP CONSTRAINT admins_role_check;
ALTER TABLE admins ADD CONSTRAINT admins_role_check CHECK (role IN ('owner', 'admin', 'support', 'readonly', 'custom'));
ALTER TABLE admins ADD COLUMN utm_links bigint[];
