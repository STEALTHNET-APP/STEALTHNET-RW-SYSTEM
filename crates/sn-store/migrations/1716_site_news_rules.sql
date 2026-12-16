ALTER TABLE auto_broadcasts ADD COLUMN on_site boolean NOT NULL DEFAULT true;
ALTER TABLE auto_broadcasts ADD COLUMN site_card boolean NOT NULL DEFAULT false;
ALTER TABLE auto_broadcasts ADD COLUMN site_card_days smallint NOT NULL DEFAULT 3 CHECK (site_card_days BETWEEN 1 AND 90);
