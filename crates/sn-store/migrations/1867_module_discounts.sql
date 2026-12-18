ALTER TABLE client_discounts DROP CONSTRAINT client_discounts_source_check;
ALTER TABLE client_discounts
    ADD CONSTRAINT client_discounts_source_check CHECK (source IN ('admin', 'auto', 'import', 'module'));
