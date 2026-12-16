ALTER TABLE admins ADD COLUMN IF NOT EXISTS module_pages jsonb NOT NULL DEFAULT '{}'::jsonb
    CONSTRAINT admins_module_pages_check CHECK (jsonb_typeof(module_pages) = 'object');
