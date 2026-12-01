ALTER TABLE utm_links
    ADD COLUMN budget_minor bigint CHECK (budget_minor > 0 AND budget_minor <= 100000000000),
    ADD COLUMN budget_currency text CHECK (budget_currency ~ '^[A-Z]{3}$'),
    ADD CONSTRAINT utm_links_budget_pair CHECK ((budget_minor IS NULL) = (budget_currency IS NULL));
