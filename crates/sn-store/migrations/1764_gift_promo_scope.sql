ALTER TABLE promo_codes
    ADD COLUMN scope TEXT NOT NULL DEFAULT 'own' CHECK (scope IN ('own', 'gift', 'all')),
    ADD COLUMN others_only BOOLEAN NOT NULL DEFAULT false;

ALTER TABLE promo_codes
    ADD CONSTRAINT promo_codes_gift_scope CHECK (scope = 'own' OR kind <> 'days'),
    ADD CONSTRAINT promo_codes_others_only CHECK (NOT others_only OR scope <> 'own');

ALTER TABLE gifts
    ADD COLUMN others_only BOOLEAN NOT NULL DEFAULT false;
