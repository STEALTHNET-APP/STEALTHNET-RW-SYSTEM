ALTER TABLE contests DROP CONSTRAINT contests_description_check;
ALTER TABLE contests ADD CONSTRAINT contests_description_check
    CHECK (description IS NULL OR char_length(description) <= 8000);
