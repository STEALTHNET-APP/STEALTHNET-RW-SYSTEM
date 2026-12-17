ALTER TABLE promo_codes
    ADD COLUMN first_tariff_id bigint REFERENCES tariffs (id),
    ADD CONSTRAINT promo_codes_first_tariff_check CHECK (first_tariff_id IS NULL OR kind = 'days');
