ALTER TABLE promo_codes DROP CONSTRAINT promo_codes_code_check;
ALTER TABLE promo_codes ADD CONSTRAINT promo_codes_code_check CHECK (code ~ '^[A-Z0-9А-ЯЁ_-]{3,32}$');
